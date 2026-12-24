// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

/// Tables with their rows, from one open database into another.
library;

import 'dart:async';

import 'package:material_ui/material_ui.dart';

import 'core.dart';
import 'marks.dart';
import 'model.dart';
import 'status_bar.dart';

Future<void> showMigrate(BuildContext context, AppState app, Workspace from, {DbTable? table}) => showDialog(
  context: context,
  barrierDismissible: false,
  builder: (_) => Dialog(
    insetPadding: const EdgeInsets.all(16),
    child: ConstrainedBox(
      constraints: const BoxConstraints(maxWidth: 520, maxHeight: 640),
      child: MigrateForm(app, from, table: table),
    ),
  ),
);

class MigrateForm extends StatefulWidget {
  const MigrateForm(this.app, this.from, {super.key, this.table});
  final AppState app;
  final Workspace from;
  final DbTable? table;

  @override
  State<MigrateForm> createState() => MigrateFormState();
}

class MigrateFormState extends State<MigrateForm> {
  /// Those of the schema chosen.
  late final List<DbTable> _tables = [
    for (final t in widget.from.tables)
      if (widget.from.schemas.isEmpty || t.schema.isEmpty) t,
  ];
  late final Set<DbTable> chosen = {if (widget.table case final t?) t else ..._tables};
  late final List<Workspace> _targets = [
    for (final w in widget.app.open)
      if (w.canReceive && !w.sameDatabase(widget.from)) w,
  ];
  late Workspace? target = _targets.firstOrNull;
  bool append = false;
  bool branch = false;

  Job? _job;
  Timer? _timer;
  (int, int, String)? _progress;
  DateTime _moved = DateTime.now();
  String? _error;
  String _into = '';
  List<Map<String, dynamic>>? report;

  @override
  void dispose() {
    _timer?.cancel();
    if (_job case final j?) Core.stopJob(j.id);
    super.dispose();
  }

  void _tick() {
    final p = Core.progress(_job!.id);
    if (p != _progress) _moved = DateTime.now();
    setState(() => _progress = p);
  }

  Future<void> _over(Workspace w) async {
    while (w.running || w.linkState == 'connecting') {
      await Future<void>.delayed(const Duration(milliseconds: 50));
    }
  }

  Future<void> start() async {
    var to = target!;
    final job = _job = Job('Copying from ${widget.from.title} into ${to.title}');
    widget.app.copying(job, true);
    _moved = DateTime.now();
    _timer = Timer.periodic(const Duration(milliseconds: 150), (_) => _tick());
    setState(() => _error = null);
    try {
      if (branch && to.canBranch) {
        if (to.running) throw CoreError('“${to.title}” is at work: wait for it, or stop it.');
        final n = DateTime.now().toIso8601String().substring(0, 19).replaceAll(RegExp('[-:]'), '').replaceAll('T', '-');
        final name = 'copy-$n';
        to.createBranch(name);
        await _over(to);
        if (to.phase != 'done') throw CoreError('The branch was not made: ${to.error?['message']}');
        to = widget.app.another(to, branch: name);
        await _over(to);
      }
      _into = to.title;
      final from = widget.from;
      final r = await Core.slow({
        'op': 'migrate',
        'job': job.id,
        'from': from.conn,
        'to': to.conn,
        'from_schema': from.schemas.isEmpty ? '' : from.schema,
        'to_schema': to.schemas.isEmpty ? '' : to.schema,
        'plan': {
          'tables': [
            for (final t in _tables)
              if (chosen.contains(t)) [t.schema, t.name],
          ],
          'append': append,
        },
      }) as List;
      report = r.cast();
      final copied = report!.where((r) => r['state'] == 'copied');
      widget.app.record(
        LogEntry(
          at: DateTime.now(),
          connection: from.title,
          outcome: 'done',
          message: '${copied.length} tables copied into ${to.title}',
          rows: copied.fold(0, (n, r) => n + (r['rows'] as int)),
        ),
      );
    } on CoreError catch (e) {
      _error = job.stopping ? 'Stopped. ${e.message}' : e.message;
    }
    if (!to.running) to.reconnect();
    _timer?.cancel();
    widget.app.copying(job, false);
    _job = null;
    if (mounted) setState(() {});
  }

  Widget _choose(ColorScheme c) => ListView(
    children: [
      DropdownButtonFormField<Workspace>(
        initialValue: target,
        isExpanded: true,
        decoration: const InputDecoration(labelText: 'Into', border: OutlineInputBorder()),
        items: [
          for (final w in _targets)
            DropdownMenuItem(
              value: w,
              child: Row(
                children: [
                  DbMark(w.target),
                  const SizedBox(width: 8),
                  Expanded(
                    child: Text(
                      w.schemas.isEmpty ? w.title : '${w.title} · ${w.schema}',
                      overflow: TextOverflow.ellipsis,
                    ),
                  ),
                ],
              ),
            ),
        ],
        onChanged: (w) => setState(() => target = w),
      ),
      if (target?.canBranch ?? false)
        CheckboxListTile(
          contentPadding: EdgeInsets.zero,
          controlAffinity: ListTileControlAffinity.leading,
          title: const Text('Try it on a new branch first'),
          subtitle: const Text('The database itself is not touched.'),
          value: branch,
          onChanged: (v) => setState(() => branch = v!),
        ),
      CheckboxListTile(
        contentPadding: EdgeInsets.zero,
        controlAffinity: ListTileControlAffinity.leading,
        title: const Text('Add rows to tables already there'),
        subtitle: const Text('Else such a table is left out. No row there is changed or removed either way.'),
        value: append,
        onChanged: (v) => setState(() => append = v!),
      ),
      CheckboxListTile(
        contentPadding: EdgeInsets.zero,
        controlAffinity: ListTileControlAffinity.leading,
        tristate: true,
        title: Text('${chosen.length} of ${_tables.length} tables'),
        value: chosen.length == _tables.length ? true : (chosen.isEmpty ? false : null),
        onChanged: (_) => setState(() => chosen.length == _tables.length ? chosen.clear() : chosen.addAll(_tables)),
      ),
      for (final t in _tables)
        CheckboxListTile(
          contentPadding: const EdgeInsets.only(left: 20),
          controlAffinity: ListTileControlAffinity.leading,
          dense: true,
          title: Text(t.name),
          value: chosen.contains(t),
          onChanged: (v) => setState(() => v! ? chosen.add(t) : chosen.remove(t)),
        ),
    ],
  );

  Widget _working(ColorScheme c) {
    final (done, of, at) = _progress ?? (0, 0, '');
    final silent = DateTime.now().difference(_moved).inSeconds;
    return Column(
      mainAxisAlignment: MainAxisAlignment.center,
      children: [
        LinearProgressIndicator(
          value: silent > 5 ? 1 : (of == 0 ? null : (done / of).clamp(0, 1)),
          color: silent > 5 ? const Color(0xFFD29922) : null,
        ),
        const SizedBox(height: 12),
        Text(at.isEmpty ? 'Connecting' : at),
        Text(of == 0 ? '' : '${count(done)} of ${count(of)} rows', style: TextStyle(color: c.onSurfaceVariant)),
        if (silent > 5) Text('No news for $silent s'),
      ],
    );
  }

  Widget _reported(ColorScheme c) => ListView(
    children: [
      Text('Into $_into. The rows were counted on both sides.'),
      for (final r in report!)
        ListTile(
          dense: true,
          contentPadding: EdgeInsets.zero,
          leading: switch (r['state']) {
            'copied' => const Icon(Icons.check_circle_outline, color: Color(0xFF2DA44E)),
            'skipped' => Icon(Icons.remove_circle_outline, color: c.outline),
            _ => Icon(Icons.error_outline, color: c.error),
          },
          title: Text(r['table'] as String),
          subtitle: (r['notes'] as List).isEmpty ? null : Text((r['notes'] as List).join('\n')),
          trailing: r['state'] == 'copied' ? Text('${count(r['rows'] as int)} rows') : null,
        ),
    ],
  );

  @override
  Widget build(BuildContext context) {
    final t = Theme.of(context);
    final c = t.colorScheme;
    final busy = _job != null;
    return Padding(
      padding: const EdgeInsets.all(20),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Text('Copy tables from ${widget.from.title}', style: t.textTheme.titleLarge),
          const SizedBox(height: 16),
          Expanded(
            child: _targets.isEmpty
                ? const Center(
                    child: Text(
                      'Open the database to copy into as well: it then appears here.\n\n'
                      'Nucleus, PostgreSQL, MySQL, MariaDB, SQL Server and Oracle can be copied into; '
                      'any database can be copied from.',
                      textAlign: TextAlign.center,
                    ),
                  )
                : busy
                ? _working(c)
                : report != null
                ? _reported(c)
                : _choose(c),
          ),
          if (_error case final e?)
            Padding(
              padding: const EdgeInsets.only(top: 8),
              child: SelectableText(e, style: TextStyle(color: c.error)),
            ),
          const SizedBox(height: 12),
          OverflowBar(
            alignment: MainAxisAlignment.end,
            spacing: 8,
            children: [
              if (busy)
                FilledButton.tonal(
                  onPressed: () {
                    _job!.stopping = true;
                    Core.stopJob(_job!.id);
                  },
                  child: const Text('Stop'),
                )
              else
                TextButton(onPressed: () => Navigator.pop(context), child: const Text('Close')),
              if (!busy && report == null && _targets.isNotEmpty)
                FilledButton(onPressed: chosen.isEmpty ? null : start, child: const Text('Copy')),
            ],
          ),
        ],
      ),
    );
  }
}
