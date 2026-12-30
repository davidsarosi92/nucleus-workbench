// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

/// Backups, exports and reports made by themselves, at a time of day or every hour,
/// while the workbench runs. What was due while it did not is made up for
/// once, at the next start.
library;

import 'dart:async';
import 'dart:io';

import 'package:file_selector/file_selector.dart';
import 'package:material_ui/material_ui.dart';

import 'core.dart';
import 'events.dart';
import 'files.dart';
import 'model.dart';
import 'report.dart';
import 'status_bar.dart';
import 'ui.dart';
import 'words.dart';

enum Every {
  hour,
  day,
  week;

  String get label => switch (this) {
    hour => tr('Every hour'),
    day => tr('Every day'),
    week => tr('Every week'),
  };
}

class Timed {
  Timed({
    required Workspace w,
    required this.name,
    required this.folder,
    this.sql,
    this.report,
    this.statements = false,
    this.letter = false,
    this.kind = 'csv',
    this.what = 'all',
    this.packed = true,
    this.every = Every.day,
    this.hour = 2,
    this.minute = 0,
    this.weekday = DateTime.monday,
    this.keep = 0,
    DateTime? last,
  }) : place = w.asPlace,
       last = last ?? DateTime.now();

  Timed.from(this.place, Map<String, Object?> j)
    : name = j['name']! as String,
      folder = j['folder']! as String,
      sql = j['sql'] as String?,
      report = j['report'] as String?,
      statements = j['statements'] == true,
      letter = j['letter'] == true,
      kind = j['kind'] as String? ?? 'csv',
      what = j['what'] as String? ?? 'all',
      packed = j['packed'] != false,
      every = Every.values.firstWhere((e) => e.name == j['every'], orElse: () => Every.day),
      hour = j['hour'] as int? ?? 2,
      minute = j['minute'] as int? ?? 0,
      weekday = j['weekday'] as int? ?? DateTime.monday,
      keep = j['keep'] as int? ?? 0,
      last = DateTime.tryParse(j['last'] as String? ?? '') ?? DateTime.now(),
      files = [...(j['files'] as List? ?? const []).cast<String>()],
      error = j['error'] as String?;

  final Place place;
  final String name, folder;

  /// What is exported.
  final String? sql;

  /// A PDF of this notebook's file, or, empty, of the dashboard; and whether
  /// it has the statements, and is on Letter's paper.
  final String? report;
  final bool statements, letter;

  /// Neither: it is a backup of the schema.
  bool get backup => sql == null && report == null;

  /// Of the file an export makes.
  final String kind;

  /// Of a backup: `all`, `structure` or `rows`; and whether it is packed.
  final String what;
  final bool packed;

  final Every every;
  final int hour, minute, weekday;

  /// So many files are kept, the older ones deleted; 0: all.
  final int keep;

  /// When it was last done or tried, or set.
  DateTime last;

  /// Those it made, the newest last. Nothing else is ever deleted.
  List<String> files = [];
  String? error;
  bool busy = false;

  Map<String, Object?> get json => {
    'name': name,
    'folder': folder,
    'sql': ?sql,
    'report': ?report,
    'statements': statements,
    'letter': letter,
    'kind': kind,
    'what': what,
    'packed': packed,
    'every': every.name,
    'hour': hour,
    'minute': minute,
    'weekday': weekday,
    'keep': keep,
    'last': last.toIso8601String(),
    'files': files,
    'error': ?error,
  };

  /// The first time it is due after [from], by the clock on the wall: also
  /// where a day has 23 hours.
  DateTime next([DateTime? from]) {
    final f = from ?? last;
    DateTime at(int days, int hours) => DateTime(f.year, f.month, f.day + days, hours, minute);
    switch (every) {
      case Every.hour:
        for (var h = f.hour; ; h++) {
          if (at(0, h) case final t when t.isAfter(f)) return t;
        }
      case Every.day:
        return at(0, hour).isAfter(f) ? at(0, hour) : at(1, hour);
      case Every.week:
        final days = (weekday - f.weekday) % 7;
        return at(days, hour).isAfter(f) ? at(days, hour) : at(days + 7, hour);
    }
  }

  String get when => switch (every) {
    Every.hour => every.label,
    Every.day => '${every.label}, $_time',
    Every.week => '${every.label}, ${weekdays[weekday - 1]} $_time',
  };
  String get _time => '${'$hour'.padLeft(2, '0')}:${'$minute'.padLeft(2, '0')}';

  static List<String> get weekdays => [
    tr('Monday'),
    tr('Tuesday'),
    tr('Wednesday'),
    tr('Thursday'),
    tr('Friday'),
    tr('Saturday'),
    tr('Sunday'),
  ];

  String fileAt(DateTime t) {
    String two(int n) => '$n'.padLeft(2, '0');
    final plain = plainName(name);
    final end = report != null ? 'pdf' : (sql != null ? kind : (packed ? 'sql.gz' : 'sql'));
    return '$folder${Platform.pathSeparator}$plain ${t.year}-${two(t.month)}-${two(t.day)} '
        '${two(t.hour)}${two(t.minute)}${two(t.second)}.$end';
  }
}

class Timetable extends ChangeNotifier {
  Timetable(this._app);
  final AppState _app;
  List<Timed> all = [];
  Timer? _timer;
  bool _gone = false;

  Iterable<Timed> of(Workspace w) => all.where((x) => x.place.page == w);

  void add(Timed x) {
    all = [...all, x];
    _timer ??= Timer.periodic(const Duration(seconds: 15), (_) => look());
    _app.touch();
    notifyListeners();
  }

  void remove(Timed x) {
    all = [...all]..remove(x);
    _app.touch();
    notifyListeners();
  }

  void closed(Workspace w) {
    if (of(w).isEmpty) return;
    all = [
      for (final x in all)
        if (x.place.page != w) x,
    ];
    notifyListeners();
  }

  void forgotten(String id) => [...all.where((x) => x.place.isOf(id))].forEach(remove);

  /// Some that waited for a password have it now: what is due is made.
  void goOn() {
    notifyListeners();
    look();
  }

  /// Does what is due.
  void look([DateTime? now]) {
    for (final x in all) {
      // Without its password it is made up for once that is known.
      if (!x.busy && !x.place.locked && !x.next().isAfter(now ?? DateTime.now())) unawaited(run(x));
    }
  }

  Future<void> run(Timed x) async {
    if (x.busy) return;
    x.busy = true;
    notifyListeners();
    final now = DateTime.now(), path = x.fileAt(now);
    final job = Job(tr('Making {0}', [x.name]));
    _app.copying(job, true);
    String? error;
    var said = '';
    Workspace? own;
    try {
      final w = own = await x.place.connect(stopping: () => _gone || job.stopping);
      await Directory(x.folder).create(recursive: true);
      final schema = w.schemas.isEmpty ? '' : w.schema;
      if (x.report case final from?) {
        await writeReport(
          _app,
          w,
          x.name,
          path,
          notebook: from.isEmpty ? null : from,
          statements: x.statements,
          letter: x.letter,
          stopping: () => job.stopping,
        );
      }
      final r = x.report != null
          ? const <String, dynamic>{}
          : await Core.slow(
              x.sql == null
                  ? {
                      'op': 'backup',
                      'job': job.id,
                      'conn': w.conn,
                      'schema': schema,
                      'path': path,
                      'choice': BackupChoice(what: x.what, packed: x.packed).json,
                      'of':
                          '${w.address}${schema.isEmpty ? '' : ', $schema'}, ${now.toIso8601String().substring(0, 19)}',
                    }
                  : {
                      'op': 'export_sql',
                      'job': job.id,
                      'conn': w.conn,
                      'schema': schema,
                      'path': path,
                      'sql': x.sql,
                      'temp': Directory.systemTemp.path,
                      'target': w.target,
                      // As it is shown: a file nobody looks at is easily lost.
                      'hide': _app.veil,
                      'options': {
                        ..._app.export.having('kind', x.kind).core,
                        'dialect': w.design?['kind'] ?? 'postgres',
                        'table': 'result',
                      },
                    },
            ) as Map<String, dynamic>;
      said = x.report != null ? path : '$path, ${tr('{0} rows', [count(r['rows'] as int? ?? 0)])}';
      x.files.add(path);
      await _tidy(x);
    } on CoreError catch (e) {
      error = e.message;
    } on FileSystemException catch (e) {
      error = e.osError?.message ?? e.message;
    } on Object catch (e) {
      // Whatever it is: else it would be at work for ever.
      error = '$e';
    } finally {
      if (own != null) x.place.release(own);
      _app.copying(job, false);
    }
    if (_gone) return;
    x
      ..busy = false
      ..last = now
      ..error = error;
    _app
      ..record(
        LogEntry(
          at: now,
          connection: x.place.title,
          outcome: error == null ? 'done' : 'failed',
          message: '${x.name}: ${error ?? said}',
        ),
      )
      ..touch();
    _app.happened(
      Made(
        at: now,
        name: x.name,
        connection: x.place.title,
        text: error ?? said,
        failed: error != null,
        file: error == null ? path : null,
      ),
    );
    if (error != null) _app.fail?.call('${x.name}: $error');
    notifyListeners();
  }

  /// Deletes the oldest of its own files past what is kept.
  Future<void> _tidy(Timed x) async {
    while (x.keep > 0 && x.files.length > x.keep) {
      final f = File(x.files.first);
      if (await f.exists()) await f.delete();
      x.files.removeAt(0);
    }
  }

  @override
  void dispose() {
    _gone = true;
    _timer?.cancel();
    super.dispose();
  }
}

class TimedPage extends StatelessWidget {
  const TimedPage(this.app, {super.key});
  final AppState app;

  static Future<void> show(BuildContext context, AppState app) =>
      Navigator.of(context).push(MaterialPageRoute<void>(builder: (_) => TimedPage(app)));

  Future<void> _new(BuildContext context, {required bool backup}) async {
    final w = app.active!, sql = backup ? null : w.chosenFilled()?.trim();
    if (!backup && (sql == null || sql.isEmpty)) {
      return say(context, tr('There is no statement at the cursor.'));
    }
    final x = await showDialog<Timed>(
      context: context,
      builder: (_) => TimedForm(app, w, sql: sql),
    );
    if (x != null) app.timed.add(x);
  }

  @override
  Widget build(BuildContext context) => Scaffold(
    appBar: AppBar(title: Text(tr('Scheduled backups, exports and reports'))),
    bottomNavigationBar: app.active == null
        ? null
        : PageBar(
            children: [
              OtherButton(tr('Export the statement at the cursor…'), () => _new(context, backup: false)),
              MainButton(tr('New backup…'), app.active!.design == null ? null : () => _new(context, backup: true)),
            ],
          ),
    body: SafeArea(
      child: ListenableBuilder(
        listenable: app.timed,
        builder: (context, _) {
          final c = Theme.of(context).colorScheme, all = app.timed.all, words = MaterialLocalizations.of(context);
          String at(DateTime t) =>
              '${words.formatShortDate(t)} ${words.formatTimeOfDay(TimeOfDay.fromDateTime(t), alwaysUse24HourFormat: true)}';
          return ListView(
            padding: const EdgeInsets.all(16),
            children: [
              Hint(
                tr(
                  'They are made while the workbench runs, also when their page is closed. What was due while it did not run is made up for at the next start.',
                ),
              ),
              const SizedBox(height: 12),
              if (all.isEmpty) Nothing(tr('Nothing is scheduled.')),
              for (final x in all)
                ListTile(
                  contentPadding: const EdgeInsets.symmetric(horizontal: 4),
                  leading: Icon(
                    x.error != null
                        ? Icons.error_outline
                        : (x.backup
                              ? Icons.save_outlined
                              : (x.report != null ? Icons.picture_as_pdf_outlined : Icons.table_view_outlined)),
                    color: x.error != null ? c.error : c.primary,
                  ),
                  title: Text('${x.name} · ${x.place.title}', maxLines: 1, overflow: TextOverflow.ellipsis),
                  subtitle: Text(
                    [
                      x.when,
                      if (x.busy) tr('being made now') else tr('next {0}', [at(x.next())]),
                      if (x.place.locked) Place.waits else x.error ?? (x.files.isEmpty ? x.folder : x.files.last),
                    ].join(' · '),
                    maxLines: 3,
                    overflow: TextOverflow.ellipsis,
                  ),
                  trailing: Row(
                    mainAxisSize: MainAxisSize.min,
                    children: [
                      IconButton(
                        tooltip: tr('Make it now'),
                        icon: const Icon(Icons.play_arrow, size: 20),
                        onPressed: x.busy ? null : () => app.timed.run(x),
                      ),
                      IconButton(
                        tooltip: tr('Do not make it any more'),
                        icon: const Icon(Icons.close, size: 18),
                        onPressed: x.busy ? null : () => app.timed.remove(x),
                      ),
                    ],
                  ),
                ),
            ],
          );
        },
      ),
    ),
  );
}

class TimedForm extends StatefulWidget {
  const TimedForm(this.app, this.w, {this.sql, this.report, this.name, super.key});

  /// Asks when, and has a report made so.
  static Future<void> ask(
    BuildContext context,
    AppState app,
    Workspace w, {
    required String? report,
    required String name,
  }) async {
    final x = await showDialog<Timed>(
      context: context,
      builder: (_) => TimedForm(app, w, report: report, name: name),
    );
    if (x == null) return;
    app.timed.add(x);
    if (context.mounted) {
      say(
        context,
        tr('It is made from now on.'),
        action: SnackBarAction(label: tr('Open'), onPressed: () => TimedPage.show(context, app)),
      );
    }
  }

  final AppState app;
  final Workspace w;
  final String? sql, report, name;

  @override
  State<TimedForm> createState() => TimedFormState();
}

class TimedFormState extends State<TimedForm> {
  late final _name = TextEditingController(
    text: widget.name ?? (widget.sql == null ? '${widget.w.title} ${tr('backup')}' : widget.w.title),
  );
  late String folder = widget.app.export.folder;
  String _kind = 'csv', _what = 'all';
  bool _packed = true, _statements = false, _letter = false;
  Every _every = Every.day;
  int _hour = 2, _minute = 0, _weekday = DateTime.monday, _keep = 7;

  @override
  void dispose() {
    _name.dispose();
    super.dispose();
  }

  Widget _pick<T>(String label, T value, Map<T, String> all, void Function(T) take) => Padding(
    padding: const EdgeInsets.only(top: 12),
    child: DropdownButtonFormField<T>(
      initialValue: value,
      isExpanded: true,
      decoration: InputDecoration(labelText: label),
      items: [
        for (final e in all.entries)
          DropdownMenuItem(
            value: e.key,
            child: Text(e.value, overflow: TextOverflow.ellipsis),
          ),
      ],
      onChanged: (v) => setState(() => take(v as T)),
    ),
  );

  @override
  Widget build(BuildContext context) {
    final time = '${'$_hour'.padLeft(2, '0')}:${'$_minute'.padLeft(2, '0')}', report = widget.report != null;
    final backup = widget.sql == null && !report;
    return AlertDialog(
      scrollable: true,
      title: Text(
        backup
            ? tr('Scheduled backup')
            : report
            ? tr('Scheduled report')
            : tr('Scheduled export'),
      ),
      content: SizedBox(
        width: 460,
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            if (widget.sql case final s?) SqlView(widget.w.conn, s, maxLines: 6),
            if (backup)
              Hint(
                widget.w.schemas.isEmpty
                    ? tr('All tables of {0}.', [widget.w.title])
                    : tr('All tables of the schema {0}.', [widget.w.schema]),
              ),
            const SizedBox(height: 12),
            TextField(
              controller: _name,
              decoration: InputDecoration(
                labelText: tr('Its name'),
                helperText: tr('The files are called so, with the time after it.'),
                helperMaxLines: 2,
              ),
              onChanged: (_) => setState(() {}),
            ),
            if (backup) ...[
              _pick(tr('What it has'), _what, {
                'all': tr('Structure and rows'),
                'structure': tr('Only the structure'),
                'rows': tr('Only the rows'),
              }, (v) => _what = v),
              CheckboxListTile(
                contentPadding: EdgeInsets.zero,
                controlAffinity: ListTileControlAffinity.leading,
                title: Text(tr('Compressed')),
                value: _packed,
                onChanged: (v) => setState(() => _packed = v!),
              ),
            ] else if (report)
              ReportChoices(
                statements: _statements,
                letter: _letter,
                change: (s, l) => setState(() {
                  _statements = s;
                  _letter = l;
                }),
              )
            else
              _pick(tr('File'), _kind, {'csv': 'CSV', 'xlsx': 'XLSX', 'json': 'JSON', 'sql': 'SQL'}, (v) => _kind = v),
            _pick(tr('When'), _every, {for (final e in Every.values) e: e.label}, (v) => _every = v),
            if (_every == Every.week)
              _pick(tr('Day'), _weekday, {for (final (i, d) in Timed.weekdays.indexed) i + 1: d}, (v) => _weekday = v),
            if (_every != Every.hour)
              ListTile(
                contentPadding: EdgeInsets.zero,
                title: Text(tr('At {0}', [time])),
                trailing: OtherButton(tr('Change…'), () async {
                  final t = await showTimePicker(
                    context: context,
                    initialTime: TimeOfDay(hour: _hour, minute: _minute),
                  );
                  if (t == null) return;
                  setState(() {
                    _hour = t.hour;
                    _minute = t.minute;
                  });
                }),
              ),
            _pick(tr('Files kept'), _keep, {
              0: tr('All of them'),
              for (final n in const [3, 7, 30]) n: tr('The last {0}, older ones are deleted', [n]),
            }, (v) => _keep = v),
            ListTile(
              contentPadding: EdgeInsets.zero,
              title: Text(tr('Folder')),
              subtitle: Text(folder),
              trailing: OtherButton(tr('Change…'), () async {
                final d = await getDirectoryPath(initialDirectory: folder);
                if (d != null && mounted) setState(() => folder = d);
              }),
            ),
            if (backup) Hint(tr('A backup is plain text: whoever has the file can read it.'), strong: true),
          ],
        ),
      ),
      actions: [
        cancelButton(context),
        MainButton(
          tr('Schedule it'),
          _name.text.trim().isEmpty
              ? null
              : () => Navigator.pop(
                  context,
                  Timed(
                    w: widget.w,
                    name: _name.text.trim(),
                    folder: folder,
                    sql: widget.sql,
                    report: widget.report,
                    statements: _statements,
                    letter: _letter,
                    kind: _kind,
                    what: _what,
                    packed: _packed,
                    every: _every,
                    hour: _hour,
                    minute: _minute,
                    weekday: _weekday,
                    keep: _keep,
                  ),
                ),
        ),
      ],
    );
  }
}
