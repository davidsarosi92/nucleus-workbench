// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

/// SQL files: opened and saved, a schema backed up into one, one of any
/// size run without opening it.
library;

import 'dart:async';
import 'dart:io';

import 'package:file_selector/file_selector.dart';
import 'package:material_ui/material_ui.dart';

import 'core.dart';
import 'export.dart';
import 'model.dart';
import 'queries.dart';
import 'status_bar.dart';

const _sql = [
  XTypeGroup(label: 'SQL', extensions: ['sql']),
];

String _name(String path) => path.split(Platform.pathSeparator).last;

Future<void> openSql(BuildContext context, AppState app, Workspace w) async {
  final f = await openFile(acceptedTypeGroups: _sql);
  if (f != null && context.mounted) await openSqlAt(context, app, w, f.path);
}

/// On this page if nothing is on it, else on another of its connection.
Future<void> openSqlAt(BuildContext context, AppState app, Workspace w, String path) async {
  if (app.open.where((o) => o.file?.path == path).firstOrNull case final there?) return app.show(there);
  try {
    final r = await Core.slow({'op': 'open_sql', 'path': path}) as Map<String, dynamic>;
    final text = r['text'] as String;
    final free = w.sql.text.trim().isEmpty && w.file == null && w.query == null && app.open.contains(w);
    final to = free ? w : app.another(w);
    to.setFile(SqlFile(path, text.replaceAll('\r\n', '\n'), crlf: text.contains('\r\n')));
    app.show(to);
    if (r['encoding'] case final String e when context.mounted) {
      say(context, '${_name(path)} was read as $e. It will be saved as UTF-8.');
    }
  } on CoreError catch (e) {
    if (context.mounted) say(context, e.message);
  }
}

/// Into its query or file, or a file the user chooses; whether it was saved.
Future<bool> saveSql(BuildContext context, AppState app, Workspace w, {bool as = false}) async {
  if (!as && w.query != null) return keepQuery(context, app, w);
  var path = as ? null : w.file?.path;
  if (path == null) {
    final place = await getSaveLocation(
      suggestedName: w.file?.name ?? '${w.query?.name.replaceAll(RegExp(r'[<>:"/\\|?*]'), '-') ?? 'query'}.sql',
      acceptedTypeGroups: _sql,
    );
    if (place == null || !context.mounted) return false;
    path = place.path;
  }
  return saveSqlAt(context, w, path);
}

Future<bool> saveSqlAt(BuildContext context, Workspace w, String path) async {
  final (text, crlf) = (w.sql.text, w.file?.crlf ?? false);
  try {
    // Not over what someone else wrote meanwhile.
    if (w.file case final f? when f.path == path && File(path).existsSync()) {
      var there = f.text;
      try {
        final r = await Core.slow({'op': 'open_sql', 'path': path}) as Map<String, dynamic>;
        there = (r['text'] as String).replaceAll('\r\n', '\n');
      } on CoreError {
        there = '';
      }
      if (there != f.text) {
        if (!context.mounted) return false;
        final yes = await _ask(
          context,
          'Replace ${f.name}?',
          'It was changed by another program since it was opened here.',
          [('Replace', true)],
        );
        if (yes != true) return false;
      }
    }
    await File(path).writeAsString(crlf ? text.replaceAll('\n', '\r\n') : text, flush: true);
    w.setFile(SqlFile(path, text, crlf: crlf));
    return true;
  } on FileSystemException catch (e) {
    if (context.mounted) say(context, 'Not saved: ${e.osError?.message ?? e.message}');
    return false;
  }
}

/// Leaves the page, empty, without its file or query.
Future<void> closeSql(BuildContext context, AppState app, Workspace w) async {
  if (!await keepEdits(context, app, w)) return;
  w.setFile(null);
  w.sql.clear();
}

/// Asks what to do with changes not saved; false: stay.
Future<bool> keepEdits(BuildContext context, AppState app, Workspace w) async {
  if (!w.edited) return true;
  final save = await _ask(context, 'Save ${w.file?.name ?? w.query!.name}?', 'It was changed and not saved yet.', [
    ('Don’t save', false),
    ('Save', true),
  ]);
  if (save == null || !context.mounted) return false;
  return !save || await saveSql(context, app, w);
}

Future<bool?> _ask(BuildContext context, String title, String text, List<(String, bool)> ways) => showDialog<bool>(
  context: context,
  builder: (context) => AlertDialog(
    scrollable: true,
    constraints: const BoxConstraints(minWidth: 280, maxWidth: 480),
    title: Text(title),
    content: Text(text),
    actions: [
      TextButton(onPressed: () => Navigator.pop(context), child: const Text('Cancel')),
      for (final (name, value) in ways)
        value
            ? FilledButton(onPressed: () => Navigator.pop(context, true), child: Text(name))
            : TextButton(onPressed: () => Navigator.pop(context, false), child: Text(name)),
    ],
  ),
);

/// How far a longer work is. Hidden it goes on, among the live sessions.
class JobDialog extends StatefulWidget {
  const JobDialog(this.job, this.end, {super.key});
  final Job job;
  final Future<void> end;

  @override
  State<JobDialog> createState() => _JobDialogState();
}

class _JobDialogState extends State<JobDialog> {
  Timer? _timer;

  @override
  void initState() {
    super.initState();
    _timer = Timer.periodic(const Duration(milliseconds: 150), (_) => setState(() {}));
    widget.end.whenComplete(() {
      if (mounted) Navigator.removeRoute(context, ModalRoute.of(context)!);
    });
  }

  @override
  void dispose() {
    _timer?.cancel();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final p = Core.progress(widget.job.id);
    final part = p == null || p.$2 == 0 ? null : (p.$1 / p.$2).clamp(0.0, 1.0);
    return AlertDialog(
      scrollable: true,
      constraints: const BoxConstraints(minWidth: 280, maxWidth: 480),
      title: Text(widget.job.what),
      content: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          LinearProgressIndicator(value: part),
          const SizedBox(height: 10),
          Text(
            widget.job.stopping ? 'Stopping' : '${p?.$3 ?? ''}${part == null ? '' : ' · ${(part * 100).floor()}%'}',
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
          ),
        ],
      ),
      actions: [
        TextButton(onPressed: () => Navigator.pop(context), child: const Text('Hide')),
        TextButton(
          onPressed: widget.job.stopping
              ? null
              : () {
                  widget.job.stopping = true;
                  Core.stopJob(widget.job.id);
                },
          child: const Text('Stop'),
        ),
      ],
    );
  }
}

Future<Map<String, dynamic>?> _work(
  BuildContext context,
  AppState app,
  Workspace w,
  String what,
  Map<String, Object?> order,
) async {
  final job = Job(what);
  app.copying(job, true);
  final answer = Core.slow({...order, 'job': job.id, 'conn': w.conn, 'schema': w.schemas.isEmpty ? '' : w.schema});
  unawaited(
    showDialog<void>(
      context: context,
      barrierDismissible: false,
      builder: (_) => JobDialog(job, answer.then<void>((_) {}, onError: (_) {})),
    ),
  );
  try {
    return await answer as Map<String, dynamic>;
  } on CoreError catch (e) {
    app.record(LogEntry(at: DateTime.now(), connection: w.title, outcome: 'failed', message: '$what: ${e.message}'));
    if (context.mounted) await _tell(context, job.stopping ? 'Stopped' : 'Not done', e.message);
    return null;
  } finally {
    app.copying(job, false);
  }
}

Future<void> _tell(BuildContext context, String title, String text) => showDialog<void>(
  context: context,
  builder: (context) => AlertDialog(
    scrollable: true,
    constraints: const BoxConstraints(minWidth: 280, maxWidth: 480),
    title: Text(title),
    content: SelectableText(text),
    actions: [FilledButton(onPressed: () => Navigator.pop(context), child: const Text('OK'))],
  ),
);

/// Asks what goes into the backup, and where.
Future<void> showBackup(BuildContext context, AppState app, Workspace w) async {
  var rows = true;
  final yes = await showDialog<bool>(
    context: context,
    builder: (context) => StatefulBuilder(
      builder: (context, set) => AlertDialog(
        scrollable: true,
        constraints: const BoxConstraints(minWidth: 280, maxWidth: 480),
        title: Text('Back up “${w.title}”'),
        content: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Text(
              'All tables${w.schemas.isEmpty ? '' : ' of the schema ${w.schema}'} with their keys, indexes and relations, '
              'as one SQL file. It has the data as plain text: keep it where only those may read it who may read the database.',
            ),
            const SizedBox(height: 8),
            CheckboxListTile(
              contentPadding: EdgeInsets.zero,
              controlAffinity: ListTileControlAffinity.leading,
              title: const Text('With the rows'),
              value: rows,
              onChanged: (v) => set(() => rows = v!),
            ),
          ],
        ),
        actions: [
          TextButton(onPressed: () => Navigator.pop(context), child: const Text('Cancel')),
          FilledButton(onPressed: () => Navigator.pop(context, true), child: const Text('Choose the file…')),
        ],
      ),
    ),
  );
  if (yes != true) return;
  final folder = app.export.folder;
  final place = await getSaveLocation(
    initialDirectory: folder,
    suggestedName: freeName(folder, w, 'sql'),
    acceptedTypeGroups: _sql,
  );
  if (place != null && context.mounted) await backupTo(context, app, w, place.path, rows: rows);
}

Future<void> backupTo(BuildContext context, AppState app, Workspace w, String path, {bool rows = true}) async {
  final r = await _work(context, app, w, 'Backing up ${w.title}', {
    'op': 'backup',
    'path': path,
    'rows': rows,
    'of':
        '${w.address}${w.schema.isEmpty ? '' : ', ${w.schema}'}, ${DateTime.now().toIso8601String().substring(0, 19)}',
  });
  if (r == null) return;
  final what = '${count(r['tables'] as int)} tables, ${count(r['rows'] as int)} rows, ${size(r['bytes'] as int)}';
  app.record(
    LogEntry(
      at: DateTime.now(),
      connection: w.title,
      outcome: 'done',
      message: 'Backed up into $path: $what',
      rows: r['rows'] as int,
    ),
  );
  if (!context.mounted) return;
  final notes = (r['notes'] as List).cast<String>();
  await _tell(context, 'Backed up', '$what\n$path${notes.isEmpty ? '' : '\n\nMind that:\n• ${notes.join('\n• ')}'}');
}

Future<void> showRunFile(BuildContext context, AppState app, Workspace w) async {
  final f = await openFile(acceptedTypeGroups: _sql);
  if (f != null && context.mounted) await askRunFile(context, app, w, f.path);
}

/// Says what would happen, then runs the file.
Future<void> askRunFile(BuildContext context, AppState app, Workspace w, String path) async {
  String? whose;
  try {
    whose = await Core.slow({'op': 'whose_backup', 'path': path}) as String?;
  } on CoreError catch (e) {
    if (context.mounted) say(context, e.message);
    return;
  }
  if (!context.mounted) return;
  final other = whose != null && whose != w.design?['kind'];
  final yes = await _ask(
    context,
    whose == null ? 'Run ${_name(path)}?' : 'Load this backup?',
    'All of ${_name(path)} is run on “${w.title}”${w.schema.isEmpty ? '' : ', schema ${w.schema}'}.\n\n'
    '${whose == null ? '' : 'It makes the tables again: none of them may be there yet.\n\n'}'
    '${w.design?['together'] == true ? 'If a statement fails, none of it stays.' : 'If a statement fails, those before it stay: this database cannot take them back.'}'
    '${other ? '\n\nThe backup is of another kind of database ($whose). It will probably fail: copy the tables instead.' : ''}',
    [(whose == null ? 'Run' : 'Load', true)],
  );
  if (yes == true && context.mounted) await runFile(context, app, w, path);
}

Future<void> runFile(BuildContext context, AppState app, Workspace w, String path) async {
  final name = _name(path);
  final r = await _work(context, app, w, 'Running $name', {'op': 'run_file', 'path': path});
  if (r == null) return;
  if (!w.running && app.open.contains(w)) w.reconnect();
  final n = '${count(r['statements'] as int)} statements';
  final e = r['error'] as Map<String, dynamic>?;
  final undone = r['undone'] == true;
  app.record(
    LogEntry(
      at: DateTime.now(),
      connection: w.title,
      outcome: e == null ? 'done' : 'failed',
      message: e == null ? '$name: $n' : '$name, line ${r['line']}: ${e['message']}',
    ),
  );
  if (!context.mounted) return;
  if (e == null) return say(context, '$name: $n run.');
  await _tell(
    context,
    'Failed at line ${r['line']}',
    '${e['message']}\n\n${r['at']}\n\n'
        '${undone ? 'Nothing of the file stayed.' : 'The $n before it are in effect.'}',
  );
}
