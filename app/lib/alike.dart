// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

/// The rows of two tables compared, and one made like the other.
library;

import 'dart:async';
import 'dart:io';

import 'package:material_ui/material_ui.dart';

import 'core.dart';
import 'design.dart' show Json;
import 'model.dart';
import 'status_bar.dart';
import 'ui.dart';
import 'words.dart';

class RowsPage extends StatefulWidget {
  const RowsPage(this.app, this.w, this.table, {super.key});
  final AppState app;

  /// Whose table is to be changed.
  final Workspace w;
  final DbTable table;

  static Future<void> show(BuildContext context, AppState app, Workspace w, DbTable t) async {
    await app.wakeAll();
    if (!context.mounted) return;
    await Navigator.of(context).push(MaterialPageRoute<void>(builder: (_) => RowsPage(app, w, t)));
  }

  @override
  State<RowsPage> createState() => RowsPageState();
}

class RowsPageState extends State<RowsPage> {
  late Workspace like = _first();
  late DbTable? other = _named(like);

  /// What a row is known by, and what may differ.
  late final key = {
    for (final c in widget.table.columns)
      if (c.key) c.name,
  };
  final leave = <String>{};

  Json? found;
  final chosen = <int>{};
  String? only;
  String? _error;
  Job? _job;
  Timer? _timer;

  List<Json> get rows => (found?['rows'] as List? ?? const []).cast();

  /// Another connection that has such a table; else another table here.
  Workspace _first() =>
      widget.app.open.where((w) => w != widget.w && !w.sameDatabase(widget.w) && _named(w) != null).firstOrNull ??
      widget.w;

  DbTable? _named(Workspace w) => w.tables
      .where(
        (t) =>
            !(w == widget.w && t.path == widget.table.path) && t.name.toLowerCase() == widget.table.name.toLowerCase(),
      )
      .firstOrNull;

  @override
  void dispose() {
    _timer?.cancel();
    if (_job case final j?) Core.stopJob(j.id);
    super.dispose();
  }

  Json _sides() => {
    'from': like.conn,
    'from_schema': like.schemas.isEmpty ? '' : like.schema,
    'to': widget.w.conn,
    'to_schema': widget.w.schemas.isEmpty ? '' : widget.w.schema,
  };

  Future<T?> _work<T>(String what, Future<T> Function(int job) f) async {
    final job = Job(what);
    setState(() {
      _job = job;
      _error = null;
    });
    _timer = Timer.periodic(const Duration(milliseconds: 150), (_) => setState(() {}));
    try {
      return await f(job.id);
    } on CoreError catch (e) {
      if (mounted) _error = job.stopping ? null : e.message;
      return null;
    } finally {
      _timer?.cancel();
      _job = null;
      if (mounted) setState(() {});
    }
  }

  Future<void> compare() async {
    found = null;
    chosen.clear();
    final r = await _work(
      tr('Compare'),
      (job) async => await Core.slow({
        'op': 'rows_compare',
        'job': job,
        'temp': Directory.systemTemp.path,
        ..._sides(),
        'ask': {
          'from': {'schema': other!.schema, 'table': other!.name},
          'to': {'schema': widget.table.schema, 'table': widget.table.name},
          'key': [...key],
          'leave': [...leave],
        },
      }) as Json,
    );
    if (!mounted || r == null) return;
    setState(() {
      found = r;
      only = null;
      // Those that would lose a row are chosen by hand.
      chosen.addAll([
        for (final (i, x) in rows.indexed)
          if (x['state'] != 'gone' && x['sql'] != '') i,
      ]);
    });
  }

  List<String> get _statements => [
    for (final (i, r) in rows.indexed)
      if (chosen.contains(i)) r['sql'] as String,
  ];

  Future<void> apply() async {
    final all = _statements, w = widget.w;
    final gone = chosen.where((i) => rows[i]['state'] == 'gone').length;
    final yes = await showDialog<bool>(
      context: context,
      builder: (context) => AlertDialog(
        scrollable: true,
        title: Text(tr('Change {0}?', [widget.table.path])),
        content: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          mainAxisSize: MainAxisSize.min,
          children: [
            Text(
              tr('{0} rows are changed in {1}: all of them, or none if one is not as it was read.', [
                count(all.length),
                w.title,
              ]),
            ),
            if (gone > 0) Hint(tr('{0} of them are deleted.', [count(gone)]), strong: true),
            if (w.mark == 'production') Hint(tr('This is a production database.'), strong: true),
          ],
        ),
        actions: [
          cancelButton(context),
          MainButton(tr('Apply'), () => Navigator.pop(context, true), loses: gone > 0),
        ],
      ),
    );
    if (yes != true || !mounted) return;
    final from = DateTime.now();
    await _work(
      tr('Change {0}', [widget.table.path]),
      (job) => Core.slow({'op': 'rows_apply', 'job': job, ..._sides(), 'statements': all}),
    );
    if (!mounted) return;
    final why = _error;
    widget.app.record(
      LogEntry(
        at: from,
        connection: w.title,
        outcome: why == null ? 'done' : 'failed',
        sql: _hidden.isEmpty ? all.take(20).join(';\n') : '',
        message: why ?? tr('Rows of {0} made like those of {1}', [widget.table.path, like.title]),
        rows: all.length,
        ms: DateTime.now().difference(from).inMilliseconds,
      ),
    );
    if (why != null) return;
    say(context, tr('{0} is changed.', [widget.table.path]));
    await compare();
  }

  /// Columns about people, while those are not shown.
  Set<String> get _hidden => widget.w.hides ? widget.w.private[widget.table.sql] ?? const {} : const {};

  String _value(List? of, int i) {
    if (_hidden.contains((found!['columns'] as List)[i])) return Core.veil;
    final v = of?[i] as String?;
    if (v == null) return 'NULL';
    return v.length > 80 ? '${v.substring(0, 80)}…' : v;
  }

  Widget _side(String label, Workspace w, DbTable? t, {bool fixed = false}) => Wrap(
    spacing: 8,
    runSpacing: 8,
    children: [
      SizedBox(
        width: 260,
        child: DropdownButtonFormField<Workspace>(
          key: ValueKey((label, w)),
          initialValue: w,
          isExpanded: true,
          decoration: InputDecoration(labelText: label),
          items: [
            for (final o in fixed ? [w] : widget.app.open)
              DropdownMenuItem(
                value: o,
                child: Text(o.title, overflow: TextOverflow.ellipsis),
              ),
          ],
          onChanged: fixed || _job != null
              ? null
              : (o) => setState(() {
                  like = o!;
                  other = _named(o);
                  found = null;
                }),
        ),
      ),
      SizedBox(
        width: 260,
        child: DropdownButtonFormField<DbTable>(
          key: ValueKey((label, w, t)),
          initialValue: t,
          isExpanded: true,
          decoration: InputDecoration(labelText: tr('Table')),
          items: [
            for (final o in fixed ? [t!] : w.tables)
              if (fixed || w != widget.w || o.path != widget.table.path)
                DropdownMenuItem(
                  value: o,
                  child: Text(o.path, overflow: TextOverflow.ellipsis),
                ),
          ],
          onChanged: fixed || _job != null
              ? null
              : (o) => setState(() {
                  other = o;
                  found = null;
                }),
        ),
      ),
    ],
  );

  Widget _columns(String label, Set<String> of, {Set<String> but = const {}}) => Column(
    crossAxisAlignment: CrossAxisAlignment.start,
    children: [
      Hint(label),
      Wrap(
        spacing: 6,
        runSpacing: 4,
        children: [
          for (final c in widget.table.columns)
            if (!but.contains(c.name))
              FilterChip(
                label: Text(c.name),
                selected: of.contains(c.name),
                onSelected: _job != null
                    ? null
                    : (on) => setState(() {
                        on ? of.add(c.name) : of.remove(c.name);
                        if (identical(of, key)) leave.remove(c.name);
                        found = null;
                      }),
              ),
        ],
      ),
    ],
  );

  static final _words = {'new': word('missing here'), 'changed': word('different'), 'gone': word('only here')};

  Widget _row(int i, ColorScheme c) {
    final r = rows[i], state = r['state'] as String;
    final names = (found!['columns'] as List).cast<String>();
    final (from, to) = (r['from'] as List?, r['to'] as List?);
    final known = [for (final k in (found!['key'] as List).cast<int>()) '${names[k]} ${_value(to ?? from, k)}'];
    return CheckboxListTile(
      dense: true,
      controlAffinity: ListTileControlAffinity.leading,
      value: chosen.contains(i),
      onChanged: _job != null || r['sql'] == '' ? null : (on) => setState(() => on! ? chosen.add(i) : chosen.remove(i)),
      title: Text.rich(
        TextSpan(
          text: '${known.join(', ')} ',
          children: [
            TextSpan(
              text: tr(_words[state]!),
              style: TextStyle(
                color: switch (state) {
                  'new' => Colors.green.shade700,
                  'gone' => c.error,
                  _ => c.primary,
                },
              ),
            ),
          ],
        ),
      ),
      subtitle: Text(
        state == 'changed'
            ? [for (final d in (r['differ'] as List).cast<int>()) '${names[d]}: ${_value(to, d)} → ${_value(from, d)}']
                  .join('\n')
            : [
                for (final (k, n) in names.indexed)
                  if (!(found!['key'] as List).contains(k)) '$n ${_value(to ?? from, k)}',
              ].join(', '),
        maxLines: 4,
        overflow: TextOverflow.ellipsis,
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final t = Theme.of(context), c = t.colorScheme;
    final busy = _job != null, f = found;
    final shown = [
      for (final (i, r) in rows.indexed)
        if (only == null || r['state'] == only) i,
    ];
    final can = shown.where((i) => rows[i]['sql'] != '');
    final at = busy ? Core.progress(_job!.id) : null;
    return Scaffold(
      appBar: AppBar(title: Text(tr('Compare rows'))),
      bottomNavigationBar: rows.isEmpty
          ? null
          : PageBar(
              children: [
                if (_hidden.isEmpty)
                  OtherButton(
                    tr('Open as SQL'),
                    chosen.isEmpty
                        ? null
                        : () {
                            widget.app.page(widget.w, '${_statements.join(';\n')};\n');
                            Navigator.pop(context);
                          },
                  ),
                MainButton(tr('Apply…'), busy || chosen.isEmpty || widget.w.readOnly ? null : apply),
              ],
            ),
      body: SafeArea(
        child: CustomScrollView(
          slivers: [
            SliverPadding(
              padding: const EdgeInsets.all(16),
              sliver: SliverList.list(
                children: [
                  _side(tr('Make this'), widget.w, widget.table, fixed: true),
                  const SizedBox(height: 12),
                  _side(tr('like this'), like, other),
                  _columns(tr('A row is known by'), key),
                  _columns(tr('These may differ'), leave, but: key),
                  const SizedBox(height: 12),
                  Row(
                    children: [
                      if (busy)
                        FilledButton.tonal(
                          onPressed: () {
                            _job!.stopping = true;
                            Core.stopJob(_job!.id);
                          },
                          child: Text(tr('Stop')),
                        )
                      else
                        FilledButton.tonal(
                          onPressed: other == null || key.isEmpty ? null : compare,
                          child: Text(tr('Compare')),
                        ),
                      const SizedBox(width: 12),
                      if (at != null) Expanded(child: Text(tr('{0} rows', [count(at.$1)]))),
                    ],
                  ),
                  const SizedBox(height: 12),
                  if (busy) const LinearProgressIndicator(),
                  if (_error case final e?) Wrong(e),
                  if (f != null) ...[
                    Text(
                      rows.isEmpty
                          ? tr('They are alike: {0} rows.', [count(f['same'] as int)])
                          : tr('{0} rows are the same.', [count(f['same'] as int)]),
                      style: t.textTheme.titleMedium,
                    ),
                    for (final n in f['notes'] as List) Hint('$n'),
                    if (f['more'] == true)
                      Hint(
                        tr('Only the first {0} that differ are listed: apply these, then compare again.', [
                          count(rows.length),
                        ]),
                      ),
                    if (rows.isNotEmpty) ...[
                      const SizedBox(height: 8),
                      Wrap(
                        spacing: 8,
                        runSpacing: 8,
                        crossAxisAlignment: WrapCrossAlignment.center,
                        children: [
                          for (final s in _words.keys)
                            if (f[s] as int > 0)
                              FilterChip(
                                label: Text('${tr(_words[s]!)} ${count(f[s] as int)}'),
                                selected: only == s,
                                onSelected: (on) => setState(() => only = on ? s : null),
                              ),
                          TextButton(
                            onPressed: busy ? null : () => setState(() => chosen.addAll(can)),
                            child: Text(tr('Choose all')),
                          ),
                          TextButton(
                            onPressed: busy ? null : () => setState(() => chosen.removeAll(shown)),
                            child: Text(tr('Choose none')),
                          ),
                        ],
                      ),
                    ],
                  ],
                ],
              ),
            ),
            SliverList.builder(itemCount: shown.length, itemBuilder: (_, i) => _row(shown[i], c)),
          ],
        ),
      ),
    );
  }
}
