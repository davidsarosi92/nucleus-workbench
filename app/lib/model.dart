// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

import 'dart:async';
import 'dart:io';

import 'package:flutter/foundation.dart';
import 'package:material_ui/material_ui.dart' show ThemeMode;

import 'core.dart';
import 'editor.dart';
import 'tour.dart';

/// Memory a result may take before its rows go to a file.
final int resultMemory = (Platform.isAndroid || Platform.isIOS) ? 24 << 20 : 96 << 20;

/// Vendors' drivers run in Java, which phones have not.
final bool hasDrivers = !(Platform.isAndroid || Platform.isIOS);

class DbTable {
  DbTable(Map<String, dynamic> j)
    : schema = j['schema'] as String,
      name = j['name'] as String,
      sql = j['sql'] as String,
      columns = [
        for (final c in j['columns'] as List)
          (name: (c as Map)['name'] as String, type: c['type_name'] as String, key: c['primary_key'] as bool),
      ];

  /// Empty for the schema names are looked up in.
  final String schema;
  final String name;
  final List<({String name, String type, bool key})> columns;

  /// Its name as this database wants it written.
  final String sql;

  /// As nucleus wants a name written.
  static String quoted(String s) => RegExp(r'^[a-z_][a-z0-9_]*$').hasMatch(s) ? s : '"${s.replaceAll('"', '""')}"';
}

/// A connection the user keeps.
class SavedConnection {
  SavedConnection(Map<String, dynamic> j)
    : id = j['id'] as String,
      name = j['name'] as String,
      favourite = j['favourite'] as bool,
      target = (j['target'] as Map).cast<String, Object?>();
  final String id;
  final String name;
  final bool favourite;
  final Map<String, Object?> target;

  String get address => addressOf(target);

  static String addressOf(Map<String, Object?> target) => switch (target['driver']) {
    'jdbc' => (target['url'] as String).split(RegExp('[?;]')).first,
    'local' => target['path'] as String,
    _ => '${target['user']}@${target['host']}:${target['port']}',
  };
}

/// The core's export options, and the folder quick exports go to.
class ExportOptions {
  const ExportOptions(this.values);
  final Map<String, Object?> values;

  static const _defaults = <String, Object?>{
    'kind': 'csv',
    'header': true,
    'encoding': 'utf-8',
    'crlf': false,
    'separator': ',',
    'quote': '"',
    'quote_all': false,
    'null': '',
    'decimal_comma': false,
    'json_lines': false,
    // Empty: as the result's own database, and the table it is from.
    'dialect': '',
    'table': '',
    'create': true,
    'folder': null,
  };

  T get<T>(String name) => (values[name] ?? _defaults[name]) as T;
  ExportOptions having(String name, Object? value) => ExportOptions({...values, name: value});

  /// What the core takes: all but the folder.
  Map<String, Object?> get core => {..._defaults, ...values}..remove('folder');

  String get kind => get('kind');
  String get folder {
    if (get<String?>('folder') case final f?) return f;
    final home = Platform.environment[Platform.isWindows ? 'USERPROFILE' : 'HOME'] ?? '.';
    final downloads = '$home${Platform.pathSeparator}Downloads';
    return Directory(downloads).existsSync() ? downloads : home;
  }
}

/// The file a page's text is from.
class SqlFile {
  SqlFile(this.path, this.text, {this.crlf = false});
  final String path;

  /// As it is there.
  final String text;
  final bool crlf;
  String get name => path.split(Platform.pathSeparator).last;
}

/// Work on a result beside its connection: sorting it, exporting it.
class Job {
  Job(this.what);
  static int _next = 1;
  final int id = _next++;
  final String what;
  bool stopping = false;
}

class LogEntry {
  LogEntry({
    required this.at,
    required this.connection,
    required this.outcome,
    this.sql = '',
    this.message = '',
    this.rows = 0,
    this.ms = 0,
  });
  LogEntry.of(Map<String, dynamic> j)
    : at = DateTime.tryParse(j['at'] as String)?.toLocal() ?? DateTime(0),
      connection = j['connection'] as String,
      outcome = j['outcome'] as String,
      sql = j['sql'] as String,
      message = j['message'] as String,
      rows = j['rows'] as int,
      ms = j['ms'] as int;
  final DateTime at;
  final String connection;
  final String outcome;
  final String sql;
  final String message;
  final int rows;
  final int ms;

  bool matches(String search) => '$sql $connection $message'.toLowerCase().contains(search.toLowerCase());
}

/// Light, dark, or as the system is.
final themeMode = ValueNotifier(ThemeMode.system);

/// Everything open: the connections at work, those saved, the log.
class AppState extends ChangeNotifier {
  final List<Workspace> open = [];

  /// The one shown; null: the list of connections.
  Workspace? active;
  List<SavedConnection> saved = [];

  /// How results are exported unless said otherwise.
  ExportOptions export = const ExportOptions({});

  /// Why nothing can be remembered, if so.
  String? trouble;

  /// Longer work beside the pages: tables copied, backups, files run.
  final List<Job> copies = [];

  void copying(Job j, bool on) {
    on ? copies.add(j) : copies.remove(j);
    if (!_disposed) notifyListeners();
  }

  /// Newest first: what the store had, then what happened since.
  List<LogEntry> log = [];
  bool _disposed = false;

  Future<void> load() async {
    try {
      final c = await Core.slow({'op': 'saved'}) as List;
      final l = await Core.slow({'op': 'entries', 'search': '', 'most': 1000}) as List;
      final e = await Core.slow({'op': 'setting', 'name': 'export'});
      final m = await Core.slow({'op': 'setting', 'name': 'theme'});
      if (_disposed) return;
      themeMode.value = ThemeMode.values.asNameMap()[m] ?? ThemeMode.system;
      if (e is Map) export = ExportOptions(e.cast());
      saved = [for (final j in c) SavedConnection(j as Map<String, dynamic>)];
      log = [...log, for (final j in l) LogEntry.of(j as Map<String, dynamic>)];
      trouble = null;
    } on CoreError catch (e) {
      trouble = e.message;
    }
    if (!_disposed) notifyListeners();
  }

  Future<void> _reload() async {
    final c = await Core.slow({'op': 'saved'}) as List;
    if (_disposed) return;
    saved = [for (final j in c) SavedConnection(j as Map<String, dynamic>)];
    notifyListeners();
  }

  /// Keeps a connection; its id, and why its password could not be kept.
  Future<({String id, String? warning})> save({
    String id = '',
    required String name,
    required bool favourite,
    required Map<String, Object?> target,
    String? password,
  }) async {
    final a = await Core.slow({
      'op': 'save',
      'connection': {'id': id, 'name': name, 'favourite': favourite, 'target': target},
      'password': password,
    }) as Map<String, dynamic>;
    await _reload();
    return (id: a['id'] as String, warning: a['warning'] as String?);
  }

  Future<void> favourite(SavedConnection c, bool yes) async {
    await Core.slow({'op': 'favourite', 'id': c.id, 'yes': yes});
    await _reload();
  }

  Future<void> forget(SavedConnection c) async {
    await Core.slow({'op': 'unsave', 'id': c.id});
    await _reload();
  }

  Future<void> setExport(ExportOptions o) async {
    export = o;
    notifyListeners();
    await Core.slow({'op': 'set_setting', 'name': 'export', 'value': o.values});
  }

  Future<void> setTheme(ThemeMode m) async {
    themeMode.value = m;
    notifyListeners();
    await Core.slow({'op': 'set_setting', 'name': 'theme', 'value': m.name});
  }

  /// A database in memory, there while a page of it is open.
  Workspace scratch(String name) =>
      connect(name, target: {'driver': 'local', 'path': ':memory:${DateTime.now().microsecondsSinceEpoch}'});

  Future<void> clearLog() async {
    await Core.slow({'op': 'clear_log'});
    log = [];
    if (!_disposed) notifyListeners();
  }

  void record(LogEntry e) {
    final sql = Core.log({
      'connection': e.connection,
      'outcome': e.outcome,
      'sql': e.sql,
      'message': e.message,
      'rows': e.rows,
      'ms': e.ms,
    });
    log = [
      LogEntry(
        at: e.at,
        connection: e.connection,
        outcome: e.outcome,
        sql: sql,
        message: e.message,
        rows: e.rows,
        ms: e.ms,
      ),
      ...log.take(1999),
    ];
    notifyListeners();
  }

  /// Another page on the same connection, or on a [branch] of it: with a
  /// session of its own, so neither waits for the other.
  Workspace another(Workspace w, {String? branch}) {
    final b = branch ?? w._openedBranch;
    return connect(w._name, target: w._target, saved: w._saved, branch: b);
  }

  /// What to call a connection that was given no name: as the saved one to
  /// the same place is called, else its address.
  String nameOf(Map<String, Object?> target) {
    final address = SavedConnection.addressOf(target);
    return saved.where((c) => c.address == address && c.target['database'] == target['database']).firstOrNull?.name ??
        address;
  }

  Workspace connect(String name, {Map<String, Object?>? target, String? saved, String? branch}) {
    final base = branch == null ? name : '$name · $branch';
    var title = base;
    for (var n = 2; open.any((w) => w.title == title); n++) {
      title = '$base ($n)';
    }
    final w = Workspace(this, name, title, target: target, saved: saved, branch: branch);
    open.add(w);
    active = w;
    notifyListeners();
    return w;
  }

  void show(Workspace? w) {
    active = w;
    notifyListeners();
  }

  void close(Workspace w) {
    final i = open.indexOf(w);
    if (i < 0) return;
    open.removeAt(i);
    if (active == w) active = open.isEmpty ? null : open[i.clamp(0, open.length - 1)];
    notifyListeners();
    // After the frame that stops showing it.
    scheduleMicrotask(w.dispose);
  }

  @override
  void dispose() {
    _disposed = true;
    for (final w in open) {
      w.dispose();
    }
    super.dispose();
  }
}

/// One connection, its editor and its latest statement, as the UI shows
/// them. The core is asked for news while there may be some: ten times a
/// second at work, once a second at rest.
class Workspace extends ChangeNotifier {
  Workspace(this._app, this._name, this.title, {this._target, this._saved, String? branch})
    : _openedBranch = branch,
      conn = Core.connect(
        target: _target,
        saved: _saved,
        branch: branch,
        temp: Directory.systemTemp.path,
        memory: resultMemory,
      ) {
    poll();
  }

  final AppState _app;
  final String _name;
  final Map<String, Object?>? _target;
  final String? _saved;
  final String? _openedBranch;
  final String title;
  final int conn;

  /// Being shown nucleus.
  Tour? tour;

  SqlFile? file;

  /// Its file's text was changed here.
  bool get edited => file != null && sql.text != file!.text;

  /// What it is called on its tab.
  String get label => file == null ? title : '$title · ${file!.name}${edited ? ' •' : ''}';

  void setFile(SqlFile? f) {
    file = f;
    if (f != null && sql.text != f.text) sql.text = f.text;
    notifyListeners();
  }

  /// The table the shown result is from, as far as its words tell.
  String? get resultTable {
    final s = results.where((r) => r.run == run).firstOrNull?.sql ?? '';
    const one = r'(?:[\w$]+|"[^"]+"|`[^`]+`|\[[^\]]+\])';
    final m = RegExp('\\bfrom\\s+(?:$one\\s*\\.\\s*)*($one)', caseSensitive: false, unicode: true).firstMatch(s);
    return m?.group(1)?.replaceAll(RegExp(r'^["`\[]|["`\]]$'), '');
  }

  /// What it is connected to.
  Map<String, Object?>? get target => _target ?? _app.saved.where((c) => c.id == _saved).firstOrNull?.target;

  bool sameDatabase(Workspace o) =>
      _saved == o._saved && mapEquals(_target, o._target) && branch == o.branch && schema == o.schema;
  late final sql = SqlController(conn);
  Map<String, dynamic>? link;
  List<DbTable> tables = [];
  List<({String table, List<String> columns, String references, List<String> toColumns})> foreignKeys = [];
  List<String> schemas = [];
  String schema = '';
  List<String> branches = [];
  String branch = '';
  int? run;

  /// The runs of the statements last started together, [run] among them.
  List<({int run, String sql})> results = [];

  /// Of them, those to come.
  List<String> _queue = [];
  final _orders = <int, (int, bool)>{};

  /// The column the result is shown ordered by, and whether downwards.
  (int, bool)? get order => _orders[run];

  /// Changes when the rows shown do.
  int revision = 0;
  Job? job;
  Map<String, dynamic>? status;
  List<ResultColumn> columns = [];
  Timer? _timer;
  int _catalog = 0;
  int _change = 0;
  String _linked = '';
  String _sql = '';
  bool _logged = true;
  bool _disposed = false;

  int get rows => ((status?['usage'] as Map?)?['rows'] as int?) ?? 0;
  String get linkState => (link?['link'] as String?) ?? 'none';
  String get phase => (status?['phase'] as String?) ?? 'none';
  bool get running => const {'queued', 'waiting', 'receiving', 'live'}.contains(phase);
  bool get live => phase == 'live';
  Map<String, dynamic> get _caps => (link?['caps'] as Map<String, dynamic>?) ?? const {};
  bool get hasResult => run != null && columns.isNotEmpty && !running;

  /// By a head tapped: upwards, downwards, as it came. What was received is
  /// sorted here; the server is not asked again.
  Future<String?> sort(int column) {
    final next = switch (order) {
      (final c, false) when c == column => (column, true),
      (final c, true) when c == column => null,
      _ => (column, false),
    };
    return _work('Sorting', (job) async {
      final of = run;
      await Core.slow({
        'op': 'sort',
        'job': job,
        'run': of,
        'column': next?.$1,
        'descending': next?.$2,
        'memory': resultMemory,
        'temp': Directory.systemTemp.path,
      });
      if (run != of) return;
      next == null ? _orders.remove(of) : _orders[of!] = next;
      revision++;
    });
  }

  /// Writes the result, in the order shown.
  Future<String?> exportTo(String path, ExportOptions o, void Function(Map<String, dynamic>) done) =>
      _work('Exporting', (job) async {
        final options = o.core;
        if (options['dialect'] == '') options['dialect'] = design?['kind'] ?? 'postgres';
        if ((options['table'] as String).trim().isEmpty) options['table'] = resultTable ?? 'result';
        final r = await Core.slow({'op': 'export', 'job': job, 'run': run, 'options': options, 'path': path});
        done(r as Map<String, dynamic>);
      });

  Future<String> copyText({required bool header}) async =>
      await Core.slow({'op': 'copy', 'run': run, 'header': header}) as String;

  /// One at a time; why it could not be done, if so.
  Future<String?> _work(String what, Future<void> Function(int job) f) async {
    if (!hasResult) return running ? 'The result is still arriving.' : 'There is no result.';
    if (job != null) return '${job!.what} is not over yet.';
    final j = job = Job(what);
    poll();
    try {
      await f(j.id);
      return null;
    } on CoreError catch (e) {
      return j.stopping ? null : e.message;
    } finally {
      job = null;
      if (!_disposed) poll();
    }
  }

  /// `open` or `failed`: in a transaction of the user's.
  String? get txn => link?['txn'] as String?;

  /// What runs, or ran last; then those that wait for it.
  String get statement => _sql;
  List<String> get waiting => List.unmodifiable(_queue);

  /// Leaves out one of [waiting].
  void leaveOut(int i) {
    if (i < _queue.length) _queue = [..._queue]..removeAt(i);
    poll();
  }

  /// By what rules its tables can be designed; null: they cannot be.
  Map<String, dynamic>? get design => _caps['design'] as Map<String, dynamic>?;

  /// Where it leads to, with the database's name.
  String get address {
    final t = target;
    return t == null ? _name : '${SavedConnection.addressOf(t)}/${t['database'] ?? ''}';
  }

  bool get canExplain => _caps['explain'] != null;
  bool get canMeasure => _caps['measure'] != null;
  bool get canCheck => _caps['check'] != null;
  bool get canLive => _caps['live'] == true;
  bool get canPast => _caps['as_of'] == true;
  bool get canReceive => _caps['receives'] == true;
  bool get canBranch => _caps['branches'] == true;

  /// Queries about the database itself.
  List<({String name, String sql})> get views => [
    for (final v in (_caps['views'] as List?) ?? const [])
      (name: (v as Map)['name'] as String, sql: v['sql'] as String),
  ];

  /// At work for long enough to show it.
  bool get working =>
      job != null ||
      (running && !live && (status!['elapsed_ms'] as int) > 150) ||
      (!live && const {'connecting', 'busy'}.contains(linkState) && (link!['for_ms'] as int) > 150);

  bool get stalled => link?['stalled'] == true || status?['stalled'] == true;
  Map<String, dynamic>? get error => status?['error'] as Map<String, dynamic>?;

  void execute(String sql) {
    if (running || sql.trim().isEmpty) return;
    _queue = [];
    _clear();
    _start(sql);
  }

  void _clear() {
    if (job case final j?) Core.stopJob(j.id);
    for (final r in results) {
      Core.forget(r.run);
    }
    results = [];
    _orders.clear();
  }

  void _start(String sql, {bool live = false}) {
    revision++;
    _change = 0;
    columns = [];
    _sql = sql;
    _logged = false;
    final r = run = Core.run(conn, sql, live: live);
    results = [...results, (run: r, sql: sql)];
    poll();
  }

  /// Runs all of the editor's statements in turn, to the first that fails.
  void executeAll() {
    if (running) return;
    final all = Core.statements(conn, sql.text);
    if (all.isEmpty) return;
    _clear();
    _queue = all.sublist(1);
    _start(all.first);
  }

  /// Shows one of [results].
  void choose(int r) {
    if (running || job != null || r == run) return;
    run = r;
    revision++;
    columns = [];
    poll();
  }

  /// Runs a query and keeps its result up to date; why not, if so.
  String? follow([String? query]) {
    final s = (query ?? _chosen())?.trim();
    if (running) return 'The statement before it is still running.';
    if (s == null || !RegExp(r'^(select|with)\b', caseSensitive: false).hasMatch(s)) {
      return 'Put the cursor in a SELECT: its result can be kept up to date.';
    }
    _queue = [];
    _clear();
    _start(s, live: true);
    return null;
  }

  void createBranch(String name) {
    final from = branch == 'main' ? '' : ' FROM ${DbTable.quoted(branch)}';
    execute('CREATE BRANCH ${DbTable.quoted(name)}$from');
  }

  /// Runs the selection, else the statement at the caret.
  void executeEditor() {
    if (_chosen() case final s?) execute(s);
  }

  String? _chosen() {
    final s = sql.selection;
    if (s.isValid && !s.isCollapsed) return s.textInside(sql.text);
    final at = Core.statementAt(conn, sql.text, s.isValid ? s.extentOffset : sql.text.length);
    return at == null ? null : sql.text.substring(at.start, at.end);
  }

  /// Shows how the statement would run; with [measure] it is run too, so
  /// only one that reads is.
  String? explain({required bool measure}) {
    final s = _chosen()?.trim();
    if (s == null || s.isEmpty) return 'There is no statement at the cursor.';
    if (measure && !RegExp(r'^select\b', caseSensitive: false).hasMatch(s)) {
      return 'Measuring runs the statement, so only a SELECT can be measured.';
    }
    execute('${_caps[measure ? 'measure' : 'explain']} $s');
    return null;
  }

  /// Has the server look for what would make the query better.
  String? examine() {
    final s = _chosen()?.trim();
    if (s == null || !RegExp(r'^(select|with)\b', caseSensitive: false).hasMatch(s)) {
      return 'Put the cursor in a SELECT to have it examined.';
    }
    execute('${_caps['check']} $s');
    return null;
  }

  void stop() {
    _queue = [];
    if (job case final j?) {
      j.stopping = true;
      Core.stopJob(j.id);
    }
    if (run case final r? when running) Core.cancel(r);
    poll();
  }

  void reconnect() {
    Core.refresh(conn);
    _timer?.cancel();
    _timer = Timer(const Duration(milliseconds: 50), poll);
  }

  void chooseSchema(String name) {
    Core.chooseSchema(conn, name);
    poll();
  }

  void poll() {
    _timer?.cancel();
    if (_disposed) return;
    link = Core.connection(conn);
    if (run case final r?) {
      status = Core.status(r);
      if (columns.isEmpty && status!['columns'] is List) {
        columns = [for (final j in status!['columns'] as List) ResultColumn(j as Map<String, dynamic>)];
      }
      final change = (status!['changes'] as List)[0] as int;
      if (change != _change) {
        _change = change;
        revision++;
      }
    }
    final version = link!['catalog_version'] as int;
    if (version != _catalog) {
      _catalog = version;
      final c = Core.catalog(conn);
      tables = [for (final t in c['tables'] as List) DbTable(t as Map<String, dynamic>)];
      foreignKeys = [
        for (final k in c['foreign_keys'] as List)
          (
            table: (k as Map)['table'] as String,
            columns: (k['columns'] as List).cast<String>(),
            references: k['references'] as String,
            toColumns: (k['referenced_columns'] as List).cast<String>(),
          ),
      ];
      schemas = (c['schemas'] as List).cast<String>();
      schema = c['schema'] as String;
      branches = (c['branches'] as List).cast<String>();
      branch = c['branch'] as String;
    }
    _record();
    if (_queue.isNotEmpty && !running) {
      if (phase == 'done') return _start(_queue.removeAt(0));
      _queue = [];
    }
    notifyListeners();
    final busy = running || job != null || linkState == 'connecting' || linkState == 'busy';
    _timer = Timer(Duration(milliseconds: busy ? 100 : 1000), poll);
  }

  void _record() {
    final now = DateTime.now();
    final state = linkState == 'busy' ? 'ready' : linkState;
    if (state != _linked && state != 'connecting') {
      _linked = state;
      final e = (link!['error'] as Map?)?['message'] as String?;
      _app.record(
        LogEntry(
          at: now,
          connection: title,
          outcome: state == 'ready' ? 'connected' : 'lost',
          message: state == 'ready' ? link!['server'] as String : e ?? '',
        ),
      );
    }
    if (!_logged && !running) {
      _logged = true;
      _app.record(
        LogEntry(
          at: now,
          connection: title,
          outcome: phase,
          sql: _sql,
          message: error?['message'] as String? ?? '',
          rows: status!['count'] as int,
          ms: status!['elapsed_ms'] as int,
        ),
      );
    }
  }

  @override
  void dispose() {
    if (_disposed) return;
    _disposed = true;
    _timer?.cancel();
    if (job case final j?) Core.stopJob(j.id);
    for (final r in results) {
      Core.forget(r.run);
    }
    Core.disconnect(conn);
    sql.dispose();
    super.dispose();
  }
}
