// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

/// SQL files: opened and saved, a schema backed up into one, one of any
/// size run without opening it; and files of rows, into tables.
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
import 'words.dart';
import 'ui.dart';

part 'backup.dart';
part 'gather.dart';
part 'import.dart';
part 'rows.dart';

const _sql = [
  XTypeGroup(label: 'SQL', extensions: ['sql']),
];

String _name(String path) => fileName(path);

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
      say(context, tr('{0} was read as {1}. It will be saved as UTF-8.', [_name(path), e]));
    }
  } on CoreError catch (e) {
    if (context.mounted) fail(context, e.message);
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
          tr('Replace {0}?', [f.name]),
          tr('It was changed by another program since it was opened here.'),
          [(tr('Replace'), true)],
        );
        if (yes != true) return false;
      }
    }
    await File(path).writeAsString(crlf ? text.replaceAll('\n', '\r\n') : text, flush: true);
    w.setFile(SqlFile(path, text, crlf: crlf));
    return true;
  } on FileSystemException catch (e) {
    if (context.mounted) fail(context, tr('Not saved: {0}', [e.osError?.message ?? e.message]));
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
  final save = await _ask(
    context,
    tr('Save {0}?', [w.file?.name ?? w.query!.name]),
    tr('It was changed and not saved yet.'),
    [(tr('Don’t save'), false), (tr('Save'), true)],
  );
  if (save == null || !context.mounted) return false;
  return !save || await saveSql(context, app, w);
}

Future<bool?> _ask(BuildContext context, String title, String text, List<(String, bool)> ways, {bool loses = false}) =>
    showDialog<bool>(
      context: context,
      builder: (context) => AlertDialog(
        scrollable: true,
        title: Text(title),
        content: Text(text),
        actions: [
          cancelButton(context),
          for (final (name, value) in ways)
            value
                ? MainButton(name, () => Navigator.pop(context, true), loses: loses)
                : OtherButton(name, () => Navigator.pop(context, false), loses: true),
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
      title: Text(widget.job.what),
      content: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          LinearProgressIndicator(value: part),
          const SizedBox(height: 10),
          Text(
            widget.job.stopping ? tr('Stopping') : '${p?.$3 ?? ''}${part == null ? '' : ' · ${(part * 100).floor()}%'}',
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
          ),
        ],
      ),
      actions: [
        OtherButton(tr('Hide'), () => Navigator.pop(context)),
        MainButton(
          tr('Stop'),
          widget.job.stopping
              ? null
              : () {
                  widget.job.stopping = true;
                  Core.stopJob(widget.job.id);
                },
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
    if (context.mounted) await _tell(context, job.stopping ? tr('Stopped') : tr('Not done'), e.message);
    return null;
  } finally {
    app.copying(job, false);
  }
}

Future<void> _tell(BuildContext context, String title, String text) => showTold(context, title, text);

/// Asks where, and writes what [make] gives: `svg` or `png`.
Future<void> savePicture(
  BuildContext context,
  AppState app,
  String title,
  String kind,
  Future<List<int>> Function() make,
) async {
  final place = await getSaveLocation(
    initialDirectory: app.export.folder,
    suggestedName: '${title.replaceAll(RegExp(r'[<>:"/\\|?*]+'), '-')}.$kind',
    acceptedTypeGroups: [
      XTypeGroup(label: kind.toUpperCase(), extensions: [kind]),
    ],
  );
  if (place == null) return;
  try {
    await File(place.path).writeAsBytes(await make());
    if (context.mounted) say(context, tr('Saved: {0}', [place.path]));
  } on FileSystemException catch (e) {
    if (context.mounted) fail(context, tr('It could not be saved: {0}', [e.message]));
  }
}
