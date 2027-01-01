// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:math' as math;

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart' show TextEditingValue, TextSelection;
import 'package:material_ui/material_ui.dart' show ThemeMode;

import 'agents.dart';
import 'assistant.dart';
import 'watch.dart';
import 'core.dart';
import 'map.dart' show MapPlan;
import 'result_chart.dart' show ChartPlan;
import 'editor.dart';
import 'events.dart';
import 'extension.dart';
import 'cells.dart';
import 'edits.dart';
import 'ollama.dart';
import 'simulate.dart';
import 'status_bar.dart' show count;
import 'timed.dart';
import 'updates.dart';
import 'tour.dart';
import 'words.dart';

part 'pages.dart';
part 'place.dart';

/// Memory a result may take before its rows go to a file.
final int resultMemory = (Platform.isAndroid || Platform.isIOS) ? 24 << 20 : 96 << 20;

/// Vendors' drivers run in Java, which phones have not.
final bool hasDrivers = !(Platform.isAndroid || Platform.isIOS);

/// Phones get new versions from their stores.
final bool hasUpdates = hasDrivers;

bool isVector(String type) => RegExp(r'^(vector|halfvec)\b', caseSensitive: false).hasMatch(type);

class DbTable {
  DbTable(Map<String, dynamic> j)
    : schema = j['schema'] as String,
      name = j['name'] as String,
      sql = j['sql'] as String,
      kind = j['kind'] as String? ?? 'table',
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

  /// `table`, `view`, or `materialized`: a view that keeps its rows.
  final String kind;
  bool get isView => kind != 'table';

  /// Tells it from one of the same name in another schema.
  String get path => pathOf(schema, name);
  static String pathOf(String schema, String name) => schema.isEmpty ? name : '$schema.$name';

  /// As nucleus wants a name written.
  static String quoted(String s) => RegExp(r'^[a-z_][a-z0-9_]*$').hasMatch(s) ? s : '"${s.replaceAll('"', '""')}"';
}

/// What the user noted of a table, or of a column of it.
class Note {
  Note({this.schema = '', required this.table, this.column = '', this.text = '', this.private});
  Note.of(Map<String, dynamic> j)
    : schema = j['schema'] as String,
      table = j['table'] as String,
      column = j['column'] as String,
      text = j['text'] as String,
      private = j['private'] as bool?;
  final String schema;
  final String table;

  /// Empty: the table itself.
  final String column;
  final String text;

  /// Null: as its name says.
  final bool? private;

  Map<String, Object?> get json => {
    'schema': schema,
    'table': table,
    'column': column,
    'text': text,
    'private': private,
  };

  bool of(DbTable t, String column, String current) =>
      table.toLowerCase() == t.name.toLowerCase() &&
      this.column.toLowerCase() == column.toLowerCase() &&
      (schema.isEmpty || schema.toLowerCase() == (t.schema.isEmpty ? current : t.schema).toLowerCase());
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

/// A path's last part; Windows takes either slash.
String fileName(String path) => path.split(Platform.isWindows ? RegExp(r'[\\/]') : '/').last;

/// The file a page's text is from.
class SqlFile {
  SqlFile(this.path, this.text, {this.crlf = false});
  final String path;

  /// As it is there.
  final String text;
  final bool crlf;
  String get name => fileName(path);
}

/// A value a statement asks for: `:name`.
class QueryParam {
  QueryParam(Map<String, dynamic> j)
    : name = j['name'] as String,
      type = j['type'] as String,
      many = j['many'] as bool,
      isNull = j['null'] as bool,
      value = j['value'] as String?;
  final String name;

  /// text, number, date, timestamp, boolean.
  String type;
  bool many;
  bool isNull;
  String? value;

  /// Its type was said, not guessed from how it is used.
  bool said = false;

  /// Why it could not be used, when it was last tried.
  String? wrong;

  Map<String, Object?> get json => {'name': name, 'type': type, 'many': many, 'null': isNull, 'value': value};
}

/// A query the user keeps.
class SavedQuery {
  SavedQuery({
    this.id = '',
    required this.name,
    this.tags = const [],
    this.connection = '',
    required this.sql,
    this.params = const [],
  });
  SavedQuery.of(Map<String, dynamic> j)
    : id = j['id'] as String,
      name = j['name'] as String,
      tags = (j['tags'] as List).cast<String>(),
      connection = j['connection'] as String,
      sql = j['sql'] as String,
      params = [for (final p in j['params'] as List) (p as Map).cast<String, Object?>()];
  final String id;
  final String name;
  final List<String> tags;

  /// The saved connection it is for; empty: any.
  final String connection;
  final String sql;
  final List<Map<String, Object?>> params;

  Map<String, Object?> get json => {
    'id': id,
    'name': name,
    'tags': tags,
    'connection': connection,
    'sql': sql,
    'params': params,
  };

  bool matches(String search) =>
      search.toLowerCase().split(RegExp(r'\s+')).every('$name ${tags.join(' ')} $sql'.toLowerCase().contains);
}

/// A statement run again and again with other values, as a query.
class Offer {
  Offer(Map<String, dynamic> j)
    : sql = j['sql'] as String,
      params = [for (final p in j['params'] as List) (p as Map).cast<String, Object?>()],
      times = j['times'] as int,
      shape = j['shape'] as String;
  final String sql;
  final List<Map<String, Object?>> params;
  final int times;
  final String shape;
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
/// A page that is connected, or why there is none.
typedef Reached = ({Workspace? page, Map<String, dynamic>? error});

class AppState extends ChangeNotifier {
  AppState({this.extensions = const []});

  /// What an app built on this one adds.
  final List<Extension> extensions;

  /// Tells the extensions, each apart from the others.
  void happened(Event event) {
    for (final x in extensions) {
      unawaited(
        Future.sync(() => x.happened(this, event)).catchError((Object e) {
          if (_disposed) return;
          final message = '${event.name}: $e';
          record(LogEntry(at: DateTime.now(), connection: event.connection, outcome: 'failed', message: message));
          fail?.call(message);
        }),
      );
    }
  }

  final List<Workspace> open = [];

  /// The one shown; null: the list of connections.
  Workspace? active;
  List<SavedConnection> saved = [];

  List<SavedQuery> queries = [];

  /// Whether statements that come back with other values are offered to be
  /// kept; and those of which the user wants to hear no more.
  bool offers = true;

  /// The AI that can be asked, if the user wants one.
  Assistant assistant = const Assistant();

  /// A model on its way through Ollama.
  final pull = Pull();

  /// The network to try things on, if there is one.
  final simulation = Simulation();

  Future<void> setAssistant(Assistant a) async {
    assistant = a;
    notifyListeners();
    await Core.slow({'op': 'set_setting', 'name': 'assistant', 'value': a.json});
  }

  List<String> _declined = [];

  Future<void> readQueries() async {
    _queriesRead++;
    final q = await Core.slow({'op': 'queries'}) as List;
    if (_disposed) return;
    queries = [for (final j in q) SavedQuery.of(j as Map<String, dynamic>)];
    notifyListeners();
  }

  /// Keeps a query, new or changed; as it is kept then.
  Future<SavedQuery> saveQuery(SavedQuery q) async {
    final id = await Core.slow({'op': 'save_query', 'query': q.json}) as String;
    await readQueries();
    return queries.firstWhere((q) => q.id == id);
  }

  Future<void> forgetQuery(SavedQuery q) async {
    await Core.slow({'op': 'unsave_query', 'id': q.id});
    for (final w in open) {
      if (w.query?.id == q.id) w.setQuery(null);
    }
    await readQueries();
  }

  /// With nothing selected Run runs all statements, not the one at the caret.
  bool runsAll = false;

  Future<void> setRunsAll(bool on) async {
    runsAll = on;
    notifyListeners();
    await Core.slow({'op': 'set_setting', 'name': 'runs_all', 'value': on});
  }

  Future<void> setOffers(bool on) async {
    offers = on;
    notifyListeners();
    await Core.slow({'op': 'set_setting', 'name': 'offers', 'value': on});
  }

  Future<void> decline(String shape) async {
    _declined = [shape, ..._declined.take(199)];
    await Core.slow({'op': 'set_setting', 'name': 'declined', 'value': _declined});
  }

  /// Whether what is about people is hidden on the screen, in copies and in
  /// quick exports: for showing it to others.
  bool veil = false;

  Future<void> setVeil(bool on) async {
    veil = on;
    for (final w in open) {
      w.veilResults();
    }
    notifyListeners();
    await Core.slow({'op': 'set_setting', 'name': 'veil', 'value': on});
  }

  /// How results are exported unless said otherwise.
  ExportOptions export = const ExportOptions({});

  /// The pages open are written down, for the next start.
  bool keeps = true;

  /// Those of the last time whose password is not known, as they were kept:
  /// they come back when their address is connected again.
  List<Map<String, Object?>> held = [];
  bool _restored = false;
  Timer? _keeping;
  String? _keptAs;
  Future<bool> _writing = Future.value(true);

  /// Alerts and scheduled jobs: read, and as they were last written.
  bool _tasksRead = false;
  String? _tasksAs;
  Future<void> _tasksWriting = Future.value();

  /// The app is asked to end: what was written down stays as it was then.
  bool _leaving = false;
  set leaving(bool on) {
    _leaving = on;
    if (!on) touch();
  }

  /// Asked before the app ends, the last first; false: it stays.
  final guards = <Future<bool> Function()>[];

  void changed() {
    if (!_disposed) notifyListeners();
  }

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

  /// Asks the user something, with the button that goes on, and whether that
  /// loses anything; tells them something, or what went wrong. By the window
  /// that shows this.
  Future<bool> Function(String title, String text, String go, bool loses)? ask;
  void Function(String)? tell, fail;

  /// Shows how the tables of `to` differ from those of `like`.
  void Function(Workspace to, Workspace like)? compare;

  /// The gate for AI agents.
  late final agents = Agents(this);
  late final watches = Watches(this);
  late final timed = Timetable(this);
  late final updates = Updates(this);

  /// Asks what is to be asked before the app ends, and closes the sessions;
  /// false: it stays.
  Future<bool> Function()? leave;

  /// Statements that touch every row, or drop something, are asked about.
  bool asks = true;

  Future<void> setAsks(bool on) async {
    asks = on;
    notifyListeners();
    await Core.slow({'op': 'set_setting', 'name': 'asks', 'value': on});
  }

  /// Grows as the lists are read anew: what [load] began to read earlier is
  /// then out of date.
  int _connectionsRead = 0, _queriesRead = 0;

  /// Set while [load] was reading: what it read is older.
  final _newer = <String>{};

  Future<void> load() async {
    _newer.clear();
    final (connections, kept) = (_connectionsRead, _queriesRead);
    try {
      final c = await Core.slow({'op': 'saved'}) as List;
      final l = await Core.slow({'op': 'entries', 'search': '', 'most': 1000}) as List;
      final e = await Core.slow({'op': 'setting', 'name': 'export'});
      final m = await Core.slow({'op': 'setting', 'name': 'theme'});
      final g = await Core.slow({'op': 'setting', 'name': 'language'});
      final q = await Core.slow({'op': 'queries'}) as List;
      final o = await Core.slow({'op': 'setting', 'name': 'offers'});
      final d = await Core.slow({'op': 'setting', 'name': 'declined'});
      final r = await Core.slow({'op': 'setting', 'name': 'runs_all'});
      veil = await Core.slow({'op': 'setting', 'name': 'veil'}) == true;
      final a = await Core.slow({'op': 'setting', 'name': 'assistant'});
      final k = await Core.slow({'op': 'setting', 'name': 'asks'});
      final p = await Core.slow({'op': 'setting', 'name': 'keeps_pages'});
      if (_disposed) return;
      if (!_newer.contains('theme')) themeMode.value = ThemeMode.values.asNameMap()[m] ?? ThemeMode.system;
      if (g is String && g != language.value && !_newer.contains('language')) await speak(g);
      if (_disposed) return;
      if (e is Map && !_newer.contains('export')) export = ExportOptions(e.cast());
      if (kept == _queriesRead) queries = [for (final j in q) SavedQuery.of(j as Map<String, dynamic>)];
      if (a is Map) assistant = Assistant.of(a.cast());
      offers = o != false;
      runsAll = r == true;
      asks = k != false;
      keeps = p != false;
      if (d is List) _declined = d.cast();
      if (connections == _connectionsRead) {
        saved = [for (final j in c) SavedConnection(j as Map<String, dynamic>)];
      }
      log = [...log, for (final j in l) LogEntry.of(j as Map<String, dynamic>)];
      trouble = null;
    } on CoreError catch (e) {
      trouble = e.message;
    }
    if (!_disposed) notifyListeners();
    if (trouble == null && !_disposed) await agents.start();
  }

  Future<void> _reload() async {
    _connectionsRead++;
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
    watches.renew(id);
    return (id: a['id'] as String, warning: a['warning'] as String?);
  }

  Future<void> favourite(SavedConnection c, bool yes) async {
    await Core.slow({'op': 'favourite', 'id': c.id, 'yes': yes});
    await _reload();
  }

  Future<void> forget(SavedConnection c) async {
    await Core.slow({'op': 'unsave', 'id': c.id});
    watches.forgotten(c.id);
    timed.forgotten(c.id);
    await _reload();
  }

  Future<void> setExport(ExportOptions o) async {
    _newer.add('export');
    export = o;
    notifyListeners();
    await Core.slow({'op': 'set_setting', 'name': 'export', 'value': o.values});
  }

  Future<void> setTheme(ThemeMode m) async {
    _newer.add('theme');
    themeMode.value = m;
    notifyListeners();
    await Core.slow({'op': 'set_setting', 'name': 'theme', 'value': m.name});
  }

  Future<void> setLanguage(String l) async {
    _newer.add('language');
    await speak(l);
    notifyListeners();
    await Core.slow({'op': 'set_setting', 'name': 'language', 'value': l});
  }

  /// A database in memory, there while a page of it is open.
  Workspace scratch(String name) =>
      connect(name, target: {'driver': 'local', 'path': ':memory:${DateTime.now().microsecondsSinceEpoch}'});

  Future<void> clearLog() async {
    await Core.slow({'op': 'clear_log'});
    log = [];
    if (!_disposed) notifyListeners();
  }

  /// What the core has written down itself.
  void recorded(List<LogEntry> all) {
    log = [...all, ...log.take(1999)];
    notifyListeners();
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
    return connect(w._name, target: w._target, saved: w._saved, branch: b, database: w._openedDatabase);
  }

  /// As [reach], in another [database] of [w]'s server, with the same login.
  Future<Reached> reachBeside(Workspace w, String database) =>
      reach(w._name, target: w._target, saved: w._saved, database: database);

  /// A new page beside [of] with [text] in its editor, in the same [schema];
  /// nothing is run.
  Workspace page(Workspace of, String text, {String? schema}) {
    final w = another(of), wanted = schema ?? of.schema, there = of.schemas;
    w.sql.text = text;
    w.whenReady(() {
      // Its own list may not be read yet; it is the same server's. What is run
      // after this is run in that schema: they are done one after another.
      if (w.schema != wanted && (schema != null || there.contains(wanted))) w.chooseSchema(wanted);
    });
    return w;
  }

  /// What to call a connection that was given no name: as the saved one to
  /// the same place is called, else its address.
  String nameOf(Map<String, Object?> target) {
    final address = SavedConnection.addressOf(target);
    return saved.where((c) => c.address == address && c.target['database'] == target['database']).firstOrNull?.name ??
        address;
  }

  /// Asked for, and not connected yet: no pages so far.
  final coming = <Workspace, Completer<Reached>>{};

  /// As [connect], but there is a page only once it is connected. Neither a
  /// page nor an error: it was given up.
  Future<Reached> reach(
    String name, {
    Map<String, Object?>? target,
    String? saved,
    String? database,
    void Function(Workspace)? started,
  }) {
    final w = _make(name, target: target, saved: saved, database: database);
    final done = coming[w] = Completer();
    late final VoidCallback look;
    look = () {
      if (const {'connecting', 'none'}.contains(w.linkState)) return;
      w.removeListener(look);
      if (coming.remove(w) == null) return;
      if (w.linkState == 'lost') {
        final error = (w.link!['error'] as Map?)?.cast<String, dynamic>();
        done.complete((page: null, error: error ?? {'message': tr('The connection is closed')}));
        scheduleMicrotask(w.dispose);
      } else {
        open.add(w);
        _give(w);
        active = w;
        done.complete((page: w, error: null));
        touch();
      }
      notifyListeners();
    };
    w.addListener(look);
    started?.call(w);
    notifyListeners();
    return done.future;
  }

  /// Waits for it no longer.
  void giveUp(Workspace w) {
    final done = coming.remove(w);
    if (done == null) return;
    done.complete((page: null, error: null));
    scheduleMicrotask(w.dispose);
    if (!_disposed) notifyListeners();
  }

  Workspace connect(String name, {Map<String, Object?>? target, String? saved, String? branch, String? database}) {
    final w = _add(name, target: target, saved: saved, branch: branch, database: database);
    _give(w);
    active = w;
    notifyListeners();
    touch();
    return w;
  }

  Workspace _add(
    String name, {
    Map<String, Object?>? target,
    String? saved,
    String? branch,
    String? database,
    bool asleep = false,
  }) {
    final w = _make(name, target: target, saved: saved, branch: branch, database: database, asleep: asleep);
    open.add(w);
    return w;
  }

  Workspace _make(
    String name, {
    Map<String, Object?>? target,
    String? saved,
    String? branch,
    String? database,
    bool asleep = false,

    /// Its title, where it is no page's.
    String? apart,
  }) {
    final base = apart ?? [name, ?database, ?branch].join(' · ');
    var title = base;
    for (var n = 2; apart == null && open.followedBy(coming.keys).any((w) => w.title == title); n++) {
      title = '$base ($n)';
    }
    return Workspace(
      this,
      name,
      title,
      target: target,
      saved: saved,
      branch: branch,
      database: database,
      asleep: asleep,
      apart: apart != null,
    );
  }

  void show(Workspace? w) {
    active = w?..wake();
    notifyListeners();
    touch();
  }

  void close(Workspace w) {
    final i = open.indexOf(w);
    if (i < 0) return;
    open.removeAt(i);
    if (active == w) active = open.isEmpty ? null : open[i.clamp(0, open.length - 1)];
    active?.wake();
    notifyListeners();
    touch();
    watches.closed(w);
    timed.closed(w);
    // After the frame that stops showing it.
    scheduleMicrotask(w.dispose);
  }

  @override
  void dispose() {
    _disposed = true;
    _keeping?.cancel();
    agents.dispose();
    watches.dispose();
    timed.dispose();
    updates.dispose();
    simulation.dispose();
    for (final w in [...open, ...coming.keys]) {
      w.dispose();
    }
    super.dispose();
  }
}

/// One connection, its editor and its latest statement, as the UI shows
/// them. The core is asked for news while there may be some: ten times a
/// second at work, once a second at rest.
class Workspace extends ChangeNotifier {
  Workspace(
    this._app,
    this._name,
    this.title, {
    this._target,
    this._saved,
    String? branch,
    String? database,
    bool asleep = false,
    this.apart = false,
  }) : _openedBranch = branch,
       _openedDatabase = database,
       readOnly = _setting(_app, _target, _saved, 'read_only') == true,
       mark = _setting(_app, _target, _saved, 'mark') as String?,
       conn = Core.connect(
         target: _target,
         saved: _saved,
         branch: branch,
         database: database,
         later: asleep,
         readOnly: _setting(_app, _target, _saved, 'read_only') == true,
         temp: Directory.systemTemp.path,
         memory: resultMemory,
       ) {
    sql.addListener(_typed);
    poll();
  }

  final AppState _app;
  final String _name;
  final Map<String, Object?>? _target;
  final String? _saved;
  final String? _openedBranch;

  /// No page's: an alert's or a scheduled job's. Its coming and going is not
  /// in the log.
  final bool apart;

  /// Another database of the server than the connection's own.
  final String? _openedDatabase;
  String? get openedDatabase => _openedDatabase;
  final String title;
  final int conn;

  /// As they were when it was connected: a change of what is saved is for
  /// the next page.
  final bool readOnly;

  /// `production`, `test`, `development`, or null.
  final String? mark;

  /// A nucleus in this computer's memory, gone with its page.
  bool get inMemory => _target?['driver'] == 'local' && '${_target!['path']}'.startsWith(':memory:');

  static Object? _setting(AppState app, Map<String, Object?>? target, String? saved, String name) =>
      (target ?? app.saved.where((c) => c.id == saved).firstOrNull?.target)?[name];

  /// Being shown nucleus.
  Tour? tour;

  SqlFile? file;

  /// The kept query it shows; never beside a [file].
  SavedQuery? query;

  /// What its file or query has, if it is of one.
  String? get _original => file?.text ?? query?.sql;

  /// Its file's or query's text was changed here.
  bool get edited => _original != null && sql.text != _original;

  /// What it is called on its tab.
  String get label => switch (file?.name ?? query?.name) {
    final of? => '$title · $of${edited ? ' •' : ''}',
    null => title,
  };

  void setFile(SqlFile? f) {
    file = f;
    query = null;
    if (f != null && sql.text != f.text) sql.text = f.text;
    _app.touch();
    notifyListeners();
  }

  /// Shows [q], with the values it starts with; with [fresh] false it is
  /// what the page has already, just kept.
  void setQuery(SavedQuery? q, {bool fresh = true}) {
    query = q;
    if (q != null) {
      file = null;
      if (fresh) {
        offer = null;
        for (final p in q.params) {
          final n = QueryParam({'many': false, 'null': false, 'type': 'text', 'value': null, ...p})..said = true;
          _given[n.name] = n;
        }
        sql.text = q.sql;
        _readParams();
      }
    }
    _app.touch();
    notifyListeners();
  }

  /// The saved connection this is, or empty.
  String get savedId => _saved ?? '';

  /// What the editor's text asks for, in its order.
  List<QueryParam> params = [];

  /// Every value given on this page: a name typed again finds its own.
  final _given = <String, QueryParam>{};
  String _read = '';

  void _typed() {
    if (sql.text == _read) return;
    _app.touch();
    final had = params.map((p) => p.name).join(' ');
    _readParams();
    if (had != params.map((p) => p.name).join(' ')) notifyListeners();
  }

  void _readParams() {
    final text = _read = sql.text;
    if (!text.contains(':') || text.length > 200000) {
      params = [];
      return;
    }
    params = [
      for (final j in Core.params(conn, text))
        switch (_given[j['name']]) {
          null => _given[j['name'] as String] = QueryParam(j),
          final p =>
            p.said
                ? p
                : (p
                    ..type = j['type'] as String
                    ..many = j['many'] as bool),
        },
    ];
  }

  /// A value or a type was changed.
  void gave(QueryParam p) {
    p.wrong = null;
    _app.touch();
    notifyListeners();
  }

  /// Counts the times a run was refused for want of a value: the view then
  /// shows where.
  int refused = 0;

  /// [text] with the values in their places; null, and each [params] told
  /// why, where one is missing.
  String? _fill(String text) {
    _asked = false;
    if (!text.contains(':')) return text;
    if (linkState == 'connecting' && params.isNotEmpty) {
      // How values are quoted is known only once its database is.
      for (final p in params) {
        p.wrong = tr('still connecting');
      }
      refused++;
      notifyListeners();
      return null;
    }
    final a = Core.fill(conn, text, [for (final p in _given.values) p.json]);
    if (a['sql'] case final String s) {
      _asked = s != text;
      for (final p in _given.values) {
        p.wrong = null;
      }
      return s;
    }
    final wrong = a['wrong'] as Map<String, dynamic>;
    for (final p in _given.values) {
      p.wrong = wrong[p.name] as String?;
    }
    refused++;
    notifyListeners();
    return null;
  }

  /// Runs all, once it is connected.
  void runWhenReady() {
    if (linkState != 'connecting') return executeAll();
    late final VoidCallback look;
    look = () {
      if (linkState == 'connecting') return;
      removeListener(look);
      // Not in the middle of telling the others.
      scheduleMicrotask(() {
        if (!_disposed && linkState != 'lost') executeAll();
      });
    };
    addListener(look);
  }

  /// What runs had values put into it.
  bool _asked = false;

  /// To keep what runs again and again as a query with parameters.
  Offer? offer;

  Future<void> _look(String of) async {
    try {
      final j = await Core.slow({'op': 'offer', 'conn': conn, 'sql': of}) as Map<String, dynamic>?;
      if (_disposed || j == null || _sql != of) return;
      final o = Offer(j);
      if (_app._declined.contains(o.shape) || _app.queries.any((q) => q.sql.trim() == o.sql.trim())) return;
      offer = o;
      notifyListeners();
    } on CoreError {
      // Only an offer: it can wait for another run.
    }
  }

  void decline() {
    if (offer case final o?) unawaited(_app.decline(o.shape));
    offer = null;
    notifyListeners();
  }

  void takeOffer() {
    offer = null;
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
      _saved == o._saved &&
      mapEquals(_target, o._target) &&
      _openedDatabase == o._openedDatabase &&
      branch == o.branch &&
      schema == o.schema;
  late final sql = SqlController(conn);
  Map<String, dynamic>? link;
  List<DbTable> tables = [];

  /// [from] and [to] as [DbTable.path] has them.
  List<({String table, String from, List<String> columns, String references, String to, List<String> toColumns})>
  foreignKeys = [];
  List<String> schemas = [];
  String schema = '';
  List<String> branches = [];
  String branch = '';
  int? run;

  /// The runs of the statements last started together, [run] among them.
  List<({int run, String sql})> results = [];

  String? statementOf(int? r) => results.where((x) => x.run == r).firstOrNull?.sql;

  /// Of them, those to come.
  List<String> _queue = [];
  final _orders = <int, (int, bool)>{};

  /// The column the result is shown ordered by, and whether downwards.
  (int, bool)? get order => _orders[run];

  /// Changes when the rows shown do.
  int get revision => revisionOf(run);
  int revisionOf(int? r) => _revisions[r] ?? 0;
  final _revisions = <int?, int>{};
  void _changedRows(int? r) => _revisions[r] = revisionOf(r) + 1;

  /// Those kept when others are run.
  final pinned = <int>{};

  /// The other of two results in view; [run] is the one that is worked with.
  int? beside;
  bool _besideFirst = false;

  /// The runs in view, in their order.
  List<int> get panes => [if (_besideFirst) ?beside, ?run, if (!_besideFirst) ?beside];

  /// What is known of those that are over.
  final _over = <int, Map<String, dynamic>>{};
  final _columns = <int, List<ResultColumn>>{};
  Map<String, dynamic>? statusOf(int? r) => r == run ? status : _over[r];
  int receivedOf(int? r) => ((statusOf(r)?['usage'] as Map?)?['rows'] as int?) ?? 0;

  /// Those shown: all received, or the ones that fit the filter.
  int rowsOf(int? r) => _shown[r] ?? receivedOf(r);
  final _shown = <int, int>{};
  final _filters = <int, List<Map<String, Object?>>>{};
  List<Map<String, Object?>> filterOf(int r) => _filters[r] ?? const [];

  /// The results over which the filter's bar is.
  final filtering = <int>{};

  /// How the results are drawn that are looked at as a chart; null: there is
  /// nothing in one that could be.
  final _charts = <int, ChartPlan?>{};
  bool isChart(int? r) => _charts.containsKey(r);
  ChartPlan? chartOf(int r) => _charts[r];

  void toggleChart(int r) {
    if (isChart(r)) {
      _charts.remove(r);
    } else {
      _maps.remove(r);
      _charts[r] = ChartPlan.guess(columnsOf(r));
    }
    notifyListeners();
  }

  /// The results that are looked at on a map.
  final _maps = <int, MapPlan>{};
  bool isMap(int? r) => _maps.containsKey(r);
  MapPlan? mapOf(int r) => _maps[r];

  void toggleMap(int r) {
    if (_maps.remove(r) == null) {
      _charts.remove(r);
      _maps[r] = MapPlan();
    }
    notifyListeners();
  }

  void toggleFilter(int r) {
    if (!filtering.remove(r)) {
      filtering.add(r);
    } else if (filterOf(r).isNotEmpty) {
      unawaited(filter(r, const []));
    }
    notifyListeners();
  }

  List<ResultColumn> columnsOf(int? r) => r == run ? columns : _columns[r] ?? const [];
  (int, bool)? orderOf(int? r) => _orders[r];
  bool get _free => !running && job == null;

  /// Works with the other of the two in view: each stays where it is.
  void focus(int r) {
    if (r != beside || !_free) return;
    beside = run;
    _besideFirst = !_besideFirst;
    _turnTo(r);
  }

  void _turnTo(int r) {
    run = r;
    columns = _columns[r] ?? [];
    poll();
  }

  /// Shows [r] beside another: before it, or after.
  void place(int r, {required bool first}) {
    if (!_free || results.length < 2) return;
    if (r == beside) {
      _besideFirst = first;
      return notifyListeners();
    }
    if (r == run) {
      if (beside == null) {
        final at = results.indexWhere((x) => x.run == r);
        beside = results[at == 0 ? 1 : at - 1].run;
      }
      _besideFirst = !first;
      return notifyListeners();
    }
    beside = r;
    _besideFirst = first;
    notifyListeners();
  }

  /// Leaves the one beside [r] alone in view.
  void leave(int r) {
    if (!_free || beside == null) return;
    final stays = r == run ? beside! : run!;
    beside = null;
    stays == run ? notifyListeners() : _turnTo(stays);
  }

  void pin(int r) {
    if (!pinned.remove(r)) pinned.add(r);
    notifyListeners();
  }

  /// Closes one of [results].
  void discard(int r) {
    if (!_free || results.length < 2) return;
    final at = results.indexWhere((x) => x.run == r);
    if (at < 0) return;
    if (r == run || r == beside) leave(r);
    if (r == run) _turnTo(results[at == 0 ? 1 : at - 1].run);
    results = [...results]..removeAt(at);
    _forget(r);
    notifyListeners();
  }

  void _forget(int r) {
    Core.forget(r);
    Core.veiled.remove(r);
    pinned.remove(r);
    ended.remove(r);
    _orders.remove(r);
    _revisions.remove(r);
    _over.remove(r);
    _columns.remove(r);
    _shown.remove(r);
    _filters.remove(r);
    filtering.remove(r);
    _charts.remove(r);
    _maps.remove(r);
    _edits.remove(r);
  }

  /// What the user noted of its tables and columns.
  List<Note> notes = [];

  /// The columns about people, by the table as it is written.
  Map<String, Set<String>> private = {};

  String? noteOf(DbTable t, [String column = '']) {
    final n = notes.where((n) => n.of(t, column, schema)).firstOrNull?.text ?? '';
    return n.isEmpty ? null : n;
  }

  Future<void> readNotes() async {
    try {
      final of = tables;
      final n = await Core.slow({'op': 'notes', 'target': target ?? const {}}) as List;
      final p = await Core.slow({'op': 'private', 'conn': conn, 'target': target ?? const {}}) as List;
      if (_disposed || !identical(of, tables) || p.length != of.length) return;
      notes = [for (final j in n) Note.of(j as Map<String, dynamic>)];
      private = {for (final (i, t) in of.indexed) t.sql: (p[i] as List).cast<String>().toSet()};
      veilResults();
      notifyListeners();
    } on CoreError catch (e) {
      _app.fail?.call(e.message);
    }
  }

  Future<void> note(Note n) async {
    await Core.slow({'op': 'note', 'target': target ?? const {}, 'note': n.json});
    await readNotes();
  }

  /// Which columns of a result are about people.
  Future<Set<int>> hiddenOf(int r) async {
    final c = columnsOf(r);
    final h = await Core.slow({
      'op': 'hidden',
      'conn': conn,
      'target': target ?? const {},
      'sql': r == run ? _sql : results.where((x) => x.run == r).firstOrNull?.sql ?? _sql,
      'columns': [
        for (final x in c) [x.name, x.numeric],
      ],
    }) as List;
    return {
      for (final (i, x) in h.indexed)
        if (x == true) i,
    };
  }

  Future<void> _veil(int r) async {
    if (!_app.veil) return;
    // Until it is known, nothing is shown.
    Core.veiled.putIfAbsent(r, () => null);
    try {
      final h = await hiddenOf(r);
      if (_disposed || !_app.veil || !Core.veiled.containsKey(r)) return;
      Core.veiled[r] = h;
      _changedRows(r);
      notifyListeners();
    } on CoreError catch (e) {
      _app.fail?.call(e.message);
    }
  }

  void veilResults() {
    for (final r in {?run, ...results.map((x) => x.run)}) {
      if (_app.veil) {
        unawaited(_veil(r));
      } else {
        Core.veiled.remove(r);
        _changedRows(r);
      }
    }
    notifyListeners();
  }

  final _edits = <int, Edits>{};
  Edits? editsOf(int? r) => _edits[r];

  /// In how many rows of [of] something is not saved.
  int unsavedIn(Iterable<int> of) => of.fold(0, (n, r) => n + (_edits[r]?.count ?? 0));
  int get unsaved => unsavedIn(_edits.keys);

  Edits _editing(int r) => _edits[r] ??= () {
    final s = Core.source(r, results.firstWhere((x) => x.run == r).sql);
    return Edits(s['table'] as String, (s['columns'] as List).cast(), rowsOf(r));
  }();

  /// Why a cell of the column cannot be changed; null: it can. Without a
  /// column, whether rows can be added.
  String? cannotEdit(int r, [int? column]) {
    if (!_free) return tr('something is still at work.');
    if (Core.veiled.containsKey(r)) return tr('what is about people is hidden now.');
    try {
      final e = _editing(r);
      if (e.isEmpty) _edits.remove(r);
      if (column != null && !e.canChange(column)) return tr('the column is computed.');
      return null;
    } on CoreError catch (e) {
      return e.message;
    }
  }

  bool nullable(int r, int column) =>
      Core.source(r, results.firstWhere((x) => x.run == r).sql)['columns'][column]?['nullable'] == true;

  void _edit(int r, void Function(Edits) f) {
    final e = _editing(r);
    f(e);
    if (e.isEmpty) {
      _edits.remove(r);
      _changedRows(r);
    }
    notifyListeners();
  }

  void setCell(int r, int row, int column, String? value) => _edit(r, (e) => e.set(row, column, value));

  /// Whether a column can have an empty text, which is not `NULL`.
  bool textual(int r, int column) {
    if (columnsOf(r)[column].numeric) return false;
    final type = _editing(r).source[column]?['type_name'] as String? ?? '';
    return RegExp(r'char|text|clob|string', caseSensitive: false).hasMatch(type);
  }

  /// Sets each cell of [at] that can be to `NULL`, to an empty text, or back
  /// to what it was (in a new row: to its default). What is to be said of
  /// it, if so.
  String? setCells(int r, CellRange at, Emptied to) {
    final why = cannotEdit(r);
    if (why != null) return tr('It cannot be changed here: {0}', [why]);
    if (at.rows > mostRows) return tr('At most {0} rows are changed at once.', [count(mostRows)]);
    final names = <String>[];
    _edit(r, (e) {
      e.step(() {
        for (var c = at.left; c <= at.right; c++) {
          final can = switch (to) {
            _ when !e.canChange(c) => false,
            Emptied.nothing => e.source[c]!['nullable'] == true,
            Emptied.text => textual(r, c),
            Emptied.asWas => true,
          };
          if (!can) {
            names.add(columnsOf(r)[c].name);
            continue;
          }
          for (var row = at.top; row <= at.bottom; row++) {
            if (e.isDeleted(row)) continue;
            if (to == Emptied.asWas) {
              e.unset(row, c);
            } else {
              e.set(row, c, to == Emptied.nothing ? null : '');
            }
          }
        }
      });
    });
    if (names.isEmpty) return null;
    return switch (to) {
      Emptied.nothing => tr('It cannot be NULL: {0}', [names.join(', ')]),
      Emptied.text => tr('It holds no text: {0}', [names.join(', ')]),
      Emptied.asWas => null,
    };
  }

  void toggleDeleted(int r, int row) => _edit(r, (e) => e.toggleDeleted(row));

  /// All of [rows] deleted, or, when they are already, none.
  void toggleDeletedRows(int r, CellRange rows) => _edit(r, (e) {
    e.step(() {
      final all = [for (var i = rows.top; i <= rows.bottom; i++) i];
      final gone = all.every(e.isDeleted);
      // From the last: those added move up.
      for (final i in all.reversed) {
        if (gone || !e.isDeleted(i)) e.toggleDeleted(i);
      }
    });
  });

  void undoEdit(int r) {
    if (editsOf(r)?.canUndo ?? false) _edit(r, (e) => e.undo());
  }

  /// As many rows are changed by one step at most: each is a statement.
  static const mostRows = 5000;

  /// The whole values of cells, as they are seen now.
  Future<List<List<String?>>> cellsOf(int r, CellRange at) async {
    final columns = [for (var c = at.left; c <= at.right; c++) c];
    final out = <List<String?>>[];
    while (out.length < at.rows) {
      final first = at.top + out.length;
      final e = editsOf(r);
      if (e != null && e.isAdded(first)) {
        out.add([for (final c in columns) e.value(first, c)]);
        continue;
      }
      final n = math.min(math.min(200, at.bottom - first + 1), rowsOf(r) - first);
      final w = n < 1 ? null : Core.window(r, first, n, columns);
      if (w == null || w.rows == 0) throw CoreError(tr('The rows are not there any more.'));
      for (var i = 0; i < w.rows; i++) {
        final row = <String?>[];
        for (final (k, c) in columns.indexed) {
          if (e != null && e.has(first + i, c)) {
            row.add(e.value(first + i, c));
          } else if (w.isMissing(i, k) || w.isCut(i, k)) {
            row.add(await Core.value(r, first + i, c));
          } else {
            row.add(w.isNull(i, k) ? null : w.text(i, k));
          }
        }
        out.add(row);
      }
      await Future<void>.delayed(Duration.zero); // the window goes on
    }
    return out;
  }

  /// Puts the clipboard's cells into [at] and on from its first cell; one
  /// value into all of it. Rows past the end are new ones. Gives what was
  /// filled, or why nothing was, and what is to be said about it.
  ({CellRange? filled, String? say}) paste(int r, CellRange at, String text) {
    ({CellRange? filled, String? say}) no(String why) => (filled: null, say: why);
    final why = cannotEdit(r);
    if (why != null) return no(tr('Nothing can be pasted here: {0}', [why]));
    if (text.isEmpty) return no(tr('There is no text on the clipboard.'));
    var cells = parseCells(text);
    // The same again and again, where the place is so many times as large.
    final high = cells.length, wide = cells.first.length;
    if (!at.single && at.rows % high == 0 && at.columns % wide == 0) {
      if (at.rows > mostRows) return no(tr('At most {0} rows are changed at once.', [count(mostRows)]));
      cells = [
        for (var i = 0; i < at.rows; i++) [for (var k = 0; k < at.columns; k++) cells[i % high][k % wide]],
      ];
    }
    if (cells.length > mostRows) {
      return no(tr('At most {0} rows are pasted at once. For more there is the import of a file.', [count(mostRows)]));
    }
    final room = columnsOf(r).length - at.left;
    if (cells.first.length > room) {
      return no(
        tr('{0} columns are on the clipboard, and from here on there are only {1}.', [cells.first.length, room]),
      );
    }
    return _fillIn(r, at.top, at.left, cells);
  }

  /// Draws [from] on into the rest of [to].
  ({CellRange? filled, String? say}) drawOn(int r, CellRange from, CellRange to, List<List<String?>> had) {
    ({CellRange? filled, String? say}) no(String why) => (filled: null, say: why);
    final why = cannotEdit(r);
    if (why != null) return no(tr('It cannot be changed here: {0}', [why]));
    if (to.rows > mostRows) return no(tr('At most {0} rows are changed at once.', [count(mostRows)]));
    final columns = columnsOf(r);
    bool steps(int c) => columns[c].numeric || columns[c].type.toLowerCase() == 'date';
    late final List<List<String?>> cells;
    late final int top, left;
    if (to.rows > from.rows) {
      final up = to.top < from.top, n = to.rows - from.rows;
      final drawn = [
        for (var k = 0; k < from.columns; k++)
          drawnOn([for (final row in had) row[k]], n, back: up, steps: steps(from.left + k)),
      ];
      cells = [
        for (var i = 0; i < n; i++) [for (final d in drawn) d[up ? n - 1 - i : i]],
      ];
      (top, left) = (up ? to.top : from.bottom + 1, from.left);
    } else if (to.columns > from.columns) {
      final back = to.left < from.left, n = to.columns - from.columns;
      cells = [
        for (final row in had)
          () {
            final all = [for (var c = to.left; c <= to.right; c++) c];
            final d = drawnOn(row, n, back: back, steps: all.every(steps));
            return back ? d.reversed.toList() : d;
          }(),
      ];
      (top, left) = (from.top, back ? to.left : from.right + 1);
    } else {
      return (filled: null, say: null);
    }
    final done = _fillIn(r, top, left, cells, exact: true);
    return (filled: done.filled == null ? null : to, say: done.say);
  }

  /// [exact]: null is NULL. Otherwise an empty cell is one where that can
  /// be, and in a new row its default.
  ({CellRange? filled, String? say}) _fillIn(
    int r,
    int top,
    int left,
    List<List<String?>> cells, {
    bool exact = false,
  }) {
    final columns = columnsOf(r);
    final wide = cells.first.length;
    var computed = 0;
    _edit(r, (e) {
      e.step(() {
        while (e.rows + e.added < top + cells.length) {
          e.add();
        }
        for (var k = 0; k < wide; k++) {
          final c = left + k;
          if (!e.canChange(c)) {
            computed++;
            continue;
          }
          final nullable = e.source[c]!['nullable'] == true;
          var all = [for (final row in cells) row[k]];
          if (!exact && columns[c].numeric) all = plainNumbers(all);
          for (final (i, v) in all.indexed) {
            final row = top + i;
            if (e.isDeleted(row)) continue;
            if (v == null && !exact && e.isAdded(row)) {
              e.unset(row, c);
            } else {
              e.set(row, c, v ?? (exact || nullable || columns[c].numeric ? null : ''));
            }
          }
        }
      });
    });
    return (
      filled: CellRange((top, left), (top + cells.length - 1, left + wide - 1)),
      say: computed == 0
          ? null
          : computed == 1
          ? tr('One column is computed, and was left as it is.')
          : tr('{0} columns are computed, and were left as they are.', [computed]),
    );
  }

  /// What a cell leads to by the tables' relations.
  List<({String label, String sql})> related(int r, int row, int column) {
    if (editsOf(r)?.isAdded(row) ?? false) return const [];
    try {
      return Core.related(r, results.firstWhere((x) => x.run == r).sql, row, column);
    } on CoreError {
      return const [];
    }
  }

  /// Shows them, and keeps the result they were reached from.
  void go(int from, String sql) {
    if (running) return;
    if (!pinned.contains(from)) pin(from);
    execute(sql);
  }

  /// The new row's number.
  int addRow(int r) {
    late int at;
    final given = Core.given(r, results.firstWhere((x) => x.run == r).sql);
    _edit(r, (e) => at = e.add(given));
    return at;
  }

  void discardEdits(int r) {
    _edits.remove(r);
    _changedRows(r);
    notifyListeners();
  }

  Map<String, Object?> _editRequest(String op, int r) => {
    'op': op,
    'run': r,
    'sql': results.firstWhere((x) => x.run == r).sql,
    'changes': _edits[r]!.json,
  };

  Future<List<String>> editScript(int r) async =>
      (await Core.slow(_editRequest('edit_script', r)) as List).cast<String>();

  /// Changes the rows, all or none, and reads them again; why not, if so.
  Future<String?> saveEdits(int r) async {
    if (r != run) focus(r);
    if (r != run) return tr('Something is still at work.');
    final from = DateTime.now();
    List<String>? done;
    final why = await _work(tr('Saving'), (_) async {
      done = (await Core.slow(_editRequest('edit_apply', r)) as List).cast<String>();
    });
    if (done != null || why != null) {
      _app.record(
        LogEntry(
          at: from,
          connection: title,
          outcome: why == null ? 'done' : 'failed',
          sql: done?.join(';\n') ?? '',
          message: why ?? '',
          rows: done?.length ?? 0,
          ms: DateTime.now().difference(from).inMilliseconds,
        ),
      );
    }
    if (done == null || _disposed || run != r) return why;
    _again(r);
    return null;
  }

  /// Runs the shown result's statement again, in its place and order.
  void _again(int r) {
    final at = results.indexWhere((x) => x.run == r);
    final (sql, order, filter, bar, pin) = (
      results[at].sql,
      _orders[r],
      _filters[r],
      filtering.contains(r),
      pinned.contains(r),
    );
    final before = results.sublist(0, at), after = results.sublist(at + 1);
    _forget(r);
    results = before;
    if (!_start(sql)) return;
    final now = run!;
    results = [...results, ...after];
    if (pin) pinned.add(now);
    if (bar) {
      filtering.add(now);
      if (filter != null) _filters[now] = filter;
    }
    if (order == null && filter == null) return;
    late final VoidCallback look;
    look = () {
      if (run == now && running) return;
      removeListener(look);
      scheduleMicrotask(() {
        if (!_disposed && run == now) unawaited(_arrange(now, tr('Sorting'), order, filter ?? const []));
      });
    };
    addListener(look);
  }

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

  /// Once it is connected; never if it cannot be. In the order asked.
  void whenReady(VoidCallback f) {
    late final VoidCallback look;
    look = () {
      if (linkState == 'connecting') return;
      removeListener(look);
      // It may be reading its tables already: `busy` is connected too.
      if (linkState == 'lost') return;
      scheduleMicrotask(() {
        if (!_disposed) f();
      });
    };
    addListener(look);
  }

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
    return _arrange(run, tr('Sorting'), next, filterOf(run ?? -1));
  }

  /// Shows only the rows that fit all [conditions], without asking the
  /// server again.
  Future<String?> filter(int r, List<Map<String, Object?>> conditions) async {
    if (r != run) focus(r);
    if (r != run) return tr('Something is still at work.');
    return _arrange(r, tr('Filtering'), order, conditions);
  }

  Future<String?> _arrange(int? of, String what, (int, bool)? next, List<Map<String, Object?>> conditions) async {
    if (_edits.containsKey(of)) return tr('Save or discard the changed rows first.');
    return _work(what, (job) async {
      final rows = await Core.slow({
        'op': 'sort',
        'job': job,
        'run': of,
        'column': next?.$1,
        'descending': next?.$2,
        'filter': conditions,
        'memory': resultMemory,
        'temp': Directory.systemTemp.path,
      }) as int;
      if (run != of) return;
      next == null ? _orders.remove(of) : _orders[of!] = next;
      if (conditions.isEmpty) {
        _filters.remove(of);
        _shown.remove(of);
      } else {
        _filters[of!] = conditions;
        _shown[of] = rows;
      }
      _changedRows(of);
    });
  }

  /// Writes the result, in the order shown.
  /// [only]: these columns, in this order; else all.
  Future<String?> exportTo(
    String path,
    ExportOptions o,
    void Function(Map<String, dynamic>) done, {
    List<int>? only,
    bool? hide,
  }) => _work(tr('Exporting'), (job) async {
    final hidden = hide ?? _app.veil ? await hiddenOf(run!) : const <int>{};
    final options = {
      ...o.core,
      'columns': only,
      'hide': [...hidden],
    };
    if (options['dialect'] == '') options['dialect'] = design?['kind'] ?? 'postgres';
    if ((options['table'] as String).trim().isEmpty) options['table'] = resultTable ?? 'result';
    final r = await Core.slow({'op': 'export', 'job': job, 'run': run, 'options': options, 'path': path});
    done(r as Map<String, dynamic>);
  });

  Future<String> copyText({required bool header}) async {
    final r = run!, hidden = _app.veil ? await hiddenOf(r) : const <int>{};
    return await Core.slow({
      'op': 'copy',
      'run': r,
      'header': header,
      'hide': [...hidden],
    }) as String;
  }

  /// One at a time; why it could not be done, if so.
  Future<String?> _work(String what, Future<void> Function(int job) f) async {
    if (!hasResult) return running ? tr('The result is still arriving.') : tr('There is no result.');
    if (job != null) return tr('{0} is not over yet.', [job!.what]);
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

  /// Its server has databases beside this one, each entered by itself.
  bool get hasDatabases {
    if (!canAdmin) return false;
    try {
      return (Core.ask({'op': 'database_rules', 'conn': conn}) as Map?)?['apart'] == true;
    } on CoreError {
      return false; // lost meanwhile
    }
  }

  /// Its server can be looked after: users, sessions, load.
  bool get canAdmin => _caps['admin'] == true;
  bool get canExplain => _caps['explain'] != null;
  bool get canMeasure => _caps['measure'] != null;
  bool get canCheck => _caps['check'] != null;
  bool get hasVectors => _caps['vectors'] == true && tables.any((t) => t.columns.any((c) => isVector(c.type)));
  String? get modelsBy => _caps['models'] as String?;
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
    final ready = _fill(sql);
    if (ready == null) return;
    _gate(ready, () {
      _queue = [];
      _clear();
      _start(ready);
    });
  }

  /// Goes on at once, or once the user agreed: to what is hard to undo, to
  /// any change of what is in production, to losing what is not saved.
  void _gate(String sql, VoidCallback go, {bool planned = false}) {
    final a = planned ? const {'writes': false, 'dangers': <Object?>[]} : Core.check(conn, sql);
    final writes = a['writes'] == true;
    if (writes && readOnly) {
      return _app.fail?.call(tr('This connection only reads: that is set where it is saved.'));
    }
    // The tour's database is its own, and gone after.
    final dangers = mark == 'production' || _app.asks && tour == null ? (a['dangers']! as List) : const [];
    String short(String s) => s.length > 400 ? '${s.substring(0, 400)}…' : s;
    final n = unsavedIn([
      for (final r in results)
        if (!pinned.contains(r.run)) r.run,
    ]);
    final text = [
      if (n > 0)
        n == 1
            ? tr('One changed row is not saved: running this loses the change.')
            : tr('{0} changed rows are not saved: running this loses the changes.', [n]),
      for (final d in dangers.take(5)) '${(d as Map)['why']}\n\n${short(d['sql'] as String)}',
      if (dangers.length > 5) tr('And {0} more like these.', [dangers.length - 5]),
      if (dangers.isEmpty && writes && mark == 'production') tr('It changes production:\n\n{0}', [short(sql.trim())]),
    ];
    if (text.isEmpty || _app.ask == null) return go();
    unawaited(
      _app
          .ask!(
            mark == 'production' && writes ? tr('Run this in production?') : tr('Run this?'),
            text.join('\n\n'),
            tr('Run it'),
            n > 0 || dangers.isNotEmpty,
          )
          .then((yes) {
            if (yes && !_disposed && !running) go();
          }),
    );
  }

  void _clear() {
    if (job case final j?) Core.stopJob(j.id);
    // One kept that was in view stays so, beside what comes.
    if (beside case final b? when !pinned.contains(b)) beside = null;
    if (beside == null && pinned.contains(run)) {
      beside = run;
      _besideFirst = true;
    }
    for (final r in results) {
      if (!pinned.contains(r.run)) _forget(r.run);
    }
    results = [
      for (final r in results)
        if (pinned.contains(r.run)) r,
    ];
  }

  bool _start(String sql, {bool live = false}) {
    offer = null;
    _change = 0;
    columns = [];
    _sql = sql;
    _logged = false;
    final int r;
    try {
      r = run = Core.run(conn, sql, live: live);
    } on CoreError catch (e) {
      run = null;
      status = null;
      _logged = true;
      _queue = [];
      _app.fail?.call(e.message);
      poll();
      return false;
    }
    results = [...results, (run: r, sql: sql)];
    poll();
    return true;
  }

  /// Runs all of the editor's statements in turn, to the first that fails:
  /// each has a result of its own.
  void executeAll() => _runEach(sql.text);

  void _runEach(String text) {
    if (running) return;
    final ready = _fill(text);
    if (ready == null) return;
    final all = Core.statements(conn, ready);
    if (all.isEmpty) return;
    _gate(ready, () {
      _clear();
      _queue = all.sublist(1);
      _start(all.first);
    });
  }

  /// Shows one of [results].
  void choose(int r) {
    if (!_free || r == run) return;
    r == beside ? focus(r) : _turnTo(r);
  }

  /// Runs a query and keeps its result up to date; why not, if so.
  String? follow([String? query]) {
    final s = (query ?? chosen())?.trim();
    if (running) return tr('The statement before it is still running.');
    if (s == null || !RegExp(r'^(select|with)\b', caseSensitive: false).hasMatch(s)) {
      return tr('Put the cursor in a SELECT: its result can be kept up to date.');
    }
    final ready = _fill(s);
    if (ready == null) return tr('Give the values it asks for first.');
    _gate(ready, () {
      _queue = [];
      _clear();
      _start(ready, live: true);
    });
    return null;
  }

  void createBranch(String name) {
    final from = branch == 'main' ? '' : ' FROM ${DbTable.quoted(branch)}';
    execute('CREATE BRANCH ${DbTable.quoted(name)}$from');
  }

  /// Something is selected, and only that is run.
  bool get selected => sql.selection.isValid && !sql.selection.isCollapsed;

  /// Runs what is selected, statement by statement; with nothing selected
  /// the one at the caret, or all, as the settings say.
  void executeEditor() {
    if (selected) return _runEach(sql.selection.textInside(sql.text));
    if (_app.runsAll) return executeAll();
    if (chosen() case final s?) execute(s);
  }

  /// How those of [results] that are over ended, and with how many rows.
  final ended = <int, ({String phase, int rows})>{};

  /// Adds a statement under those in the editor.
  void addStatement(String add) {
    final old = sql.text.trimRight();
    final text = old.isEmpty ? add : '$old${old.endsWith(';') ? '' : ';'}\n\n$add';
    sql.value = TextEditingValue(
      text: text,
      selection: TextSelection.collapsed(offset: text.length),
    );
  }

  /// What is about people is not shown now.
  bool get hides => _app.veil;

  /// Its database, as it calls itself.
  String get serverName => link?['server'] as String? ?? '';

  /// The statement at the cursor with its parameters' values in it; null:
  /// there is none, or some are not given.
  String? chosenFilled() => switch (chosen()) {
    final s? => _fill(s),
    null => null,
  };

  String? chosen() {
    final s = sql.selection;
    if (s.isValid && !s.isCollapsed) return s.textInside(sql.text);
    final at = Core.statementAt(conn, sql.text, s.isValid ? s.extentOffset : sql.text.length);
    return at == null ? null : sql.text.substring(at.start, at.end);
  }

  /// Shows how the statement would run; with [measure] it is run too, so
  /// only one that reads is.
  String? explain({required bool measure}) {
    final s = chosen()?.trim();
    if (s == null || s.isEmpty) return tr('There is no statement at the cursor.');
    if (measure && !RegExp(r'^select\b', caseSensitive: false).hasMatch(s)) {
      return tr('Measuring runs the statement, so only a SELECT can be measured.');
    }
    execute('${_caps[measure ? 'measure' : 'explain']} $s');
    return null;
  }

  /// Has the server look for what would make the query better.
  String? examine() {
    final s = chosen()?.trim();
    if (s == null || !RegExp(r'^(select|with)\b', caseSensitive: false).hasMatch(s)) {
      return tr('Put the cursor in a SELECT to have it examined.');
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

  /// The schema the user chose, if one.
  String? _chosenSchema;

  void chooseSchema(String name) {
    _chosenSchema = name;
    _app.touch();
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
        columns = _columns[r] = [for (final j in status!['columns'] as List) ResultColumn(j as Map<String, dynamic>)];
        unawaited(_veil(r));
      }
      final change = (status!['changes'] as List)[0] as int;
      if (change != _change) {
        _change = change;
        _changedRows(r);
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
            from: DbTable.pathOf(k['schema'] as String, k['table'] as String),
            columns: (k['columns'] as List).cast<String>(),
            references: k['references'] as String,
            to: DbTable.pathOf(k['references_schema'] as String, k['references'] as String),
            toColumns: (k['referenced_columns'] as List).cast<String>(),
          ),
      ];
      _readParams(); // their types are known by the columns
      unawaited(readNotes());
      schemas = (c['schemas'] as List).cast<String>();
      schema = c['schema'] as String;
      branches = (c['branches'] as List).cast<String>();
      branch = c['branch'] as String;
      sql.learned();
    }
    _record();
    if (_queue.isNotEmpty && !running) {
      if (phase == 'done') {
        _start(_queue.removeAt(0));
        return;
      }
      _queue = [];
    }
    notifyListeners();
    final busy = running || job != null || linkState == 'connecting' || linkState == 'busy';
    _timer = Timer(Duration(milliseconds: busy ? 100 : 1000), poll);
  }

  void _record() {
    final now = DateTime.now();
    final state = linkState == 'busy' ? 'ready' : linkState;
    if (!apart && state != _linked && state != 'connecting' && state != 'asleep') {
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
      _over[run!] = status!;
      ended[run!] = (phase: phase, rows: status!['count'] as int);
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
      if (phase == 'done' && !_asked && _app.offers && results.length == pinned.length + 1 && _sql.length < 20000) {
        unawaited(_look(_sql));
      }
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
