// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

/// A table or a column given another name, with all that speaks of it.
library;

import 'dart:async';

import 'package:material_ui/material_ui.dart';

import 'core.dart';
import 'design.dart';
import 'model.dart';
import 'ui.dart';
import 'words.dart';

class RenamePage extends StatefulWidget {
  const RenamePage(this.app, this.w, this.table, {super.key});
  final AppState app;
  final Workspace w;
  final DbTable table;

  static Future<void> show(BuildContext context, AppState app, Workspace w, DbTable t) =>
      Navigator.of(context).push(MaterialPageRoute<void>(builder: (_) => RenamePage(app, w, t)));

  @override
  State<RenamePage> createState() => RenamePageState();
}

class RenamePageState extends State<RenamePage> {
  /// Empty: the table itself.
  String column = '';
  late final name = TextEditingController(text: widget.table.name);
  Json? found;
  final chosen = <int>{};
  String? _error;
  Job? _job;
  bool _applying = false;

  List<Json> get places => (found?['places'] as List? ?? const []).cast();
  String get _old => column.isEmpty ? widget.table.name : column;
  bool get _ready => name.text.trim().isNotEmpty && name.text.trim() != _old;

  @override
  void dispose() {
    if (_job case final j?) Core.stopJob(j.id);
    name.dispose();
    super.dispose();
  }

  Json get _ask => {'table': widget.table.name, 'column': column, 'to': name.text.trim()};

  Future<void> look() async {
    final w = widget.w, job = Job(tr('Rename everywhere'));
    setState(() {
      _job = job;
      _error = found = null;
      chosen.clear();
    });
    try {
      found = await Core.slow({
        'op': 'rename_look',
        'job': job.id,
        'conn': w.conn,
        'schema': w.schemas.isEmpty ? '' : w.schema,
        'saved': w.savedId,
        'ask': _ask,
      }) as Json;
      chosen.addAll([
        for (final (i, p) in places.indexed)
          if (p['follows'] != true && p['sure'] as int > 0) i,
      ]);
    } on CoreError catch (e) {
      if (!job.stopping) _error = e.message;
    }
    _job = null;
    if (mounted) setState(() {});
  }

  Iterable<Json> get _chosen => [
    for (final (i, p) in places.indexed)
      if (chosen.contains(i)) p,
  ];
  List<String> get _scripts => [
    for (final p in _chosen)
      if (p['word'] != 'QUERY') p['after'] as String,
  ];

  Future<void> apply() async {
    final w = widget.w, rename = (found!['statements'] as List).cast<String>();
    final left = places.length - chosen.length - places.where((p) => p['follows'] == true).length;
    final yes = await showDialog<bool>(
      context: context,
      builder: (context) => AlertDialog(
        scrollable: true,
        title: Text(tr('Rename {0} to {1}?', [_old, name.text.trim()])),
        content: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          mainAxisSize: MainAxisSize.min,
          children: [
            SqlView(w.conn, rename.join(';\n')),
            const SizedBox(height: 8),
            Text(tr('{0} others are changed with it.', [chosen.length])),
            if (left > 0) Hint(tr('{0} that speak of it are left as they are.', [left]), strong: true),
            Hint(tr('Programs that use the database have to be told of the new name.')),
            if (w.mark == 'production') Hint(tr('This is a production database.'), strong: true),
          ],
        ),
        actions: [cancelButton(context), MainButton(tr('Rename'), () => Navigator.pop(context, true))],
      ),
    );
    if (yes != true || !mounted) return;
    setState(() => _applying = true);
    final done = await applyDesign(
      context,
      widget.app,
      w,
      {
        'op': 'rename_apply',
        'ask': _ask,
        'scripts': _scripts,
        'queries': [
          for (final p in _chosen)
            if (p['word'] == 'QUERY') [p['id'], p['after']],
        ],
        'target': w.target ?? const <String, Object?>{},
      },
      sql: [...rename, ..._scripts].join(';\n'),
      done: tr('{0} is {1} from now on.', [_old, name.text.trim()]),
    );
    if (!mounted) return;
    setState(() => _applying = false);
    if (done) Navigator.pop(context);
  }

  static final _words = {
    'VIEW': word('view'),
    'MATERIALIZED VIEW': word('materialized'),
    'FUNCTION': word('function'),
    'PROCEDURE': word('procedure'),
    'TRIGGER': word('trigger'),
    'EVENT': word('event'),
    'QUERY': word('query kept here'),
  };

  Widget _place(int i, ColorScheme c) {
    final p = places[i], follows = p['follows'] == true;
    final sure = p['sure'] as int, unsure = p['unsure'] as int;
    final what = _words[p['word']];
    return ExpansionTile(
      key: ObjectKey(p),
      controlAffinity: ListTileControlAffinity.trailing,
      leading: follows
          ? Tooltip(
              message: tr('The database changes it by itself'),
              child: Icon(Icons.auto_mode, size: 20, color: c.primary),
            )
          : Checkbox(
              value: chosen.contains(i),
              onChanged: sure == 0 || _applying ? null : (on) => setState(() => on! ? chosen.add(i) : chosen.remove(i)),
            ),
      title: Text('${p['name']}'),
      subtitle: Text(
        [
          what == null ? '${p['word']}'.toLowerCase() : tr(what),
          if (follows) tr('follows by itself') else if (sure > 0) tr('{0} places', [sure]),
          if (unsure > 0) tr('{0} more may mean it: look at them', [unsure]),
        ].join(' · '),
        style: unsure > 0 ? TextStyle(color: c.error) : null,
      ),
      childrenPadding: const EdgeInsets.fromLTRB(16, 0, 16, 16),
      expandedCrossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        if (sure > 0 && !follows) ...[Hint(tr('As it will be')), SqlView(widget.w.conn, p['after'] as String)],
        Hint(tr('As it is now')),
        SqlView(widget.w.conn, p['before'] as String),
      ],
    );
  }

  @override
  Widget build(BuildContext context) {
    final t = Theme.of(context), c = t.colorScheme;
    final job = _job, busy = job != null || _applying, f = found;
    void changed() => setState(() => found = _error = null);
    return Scaffold(
      appBar: AppBar(title: Text(tr('Rename everywhere'))),
      bottomNavigationBar: f == null
          ? null
          : PageBar(
              children: [
                OtherButton(
                  tr('Open as SQL'),
                  busy
                      ? null
                      : () {
                          final all = [...(f['statements'] as List).map((s) => '$s;'), ..._scripts];
                          widget.app.page(widget.w, '${all.join('\n\n')}\n');
                          Navigator.pop(context);
                        },
                ),
                MainButton(tr('Rename…'), busy || widget.w.readOnly ? null : apply),
              ],
            ),
      body: SafeArea(
        child: ListView(
          padding: const EdgeInsets.all(16),
          children: [
            Wrap(
              spacing: 12,
              runSpacing: 12,
              crossAxisAlignment: WrapCrossAlignment.center,
              children: [
                SizedBox(
                  width: 260,
                  child: DropdownButtonFormField<String>(
                    initialValue: column,
                    isExpanded: true,
                    decoration: InputDecoration(labelText: tr('What')),
                    items: [
                      DropdownMenuItem(
                        value: '',
                        child: Text(tr('The table {0}', [widget.table.name]), overflow: TextOverflow.ellipsis),
                      ),
                      for (final col in widget.table.columns)
                        DropdownMenuItem(
                          value: col.name,
                          child: Text(col.name, overflow: TextOverflow.ellipsis),
                        ),
                    ],
                    onChanged: busy
                        ? null
                        : (v) {
                            column = v!;
                            name.text = _old;
                            changed();
                          },
                  ),
                ),
                SizedBox(
                  width: 260,
                  child: TextField(
                    controller: name,
                    enabled: !busy,
                    autocorrect: false,
                    decoration: InputDecoration(labelText: tr('New name')),
                    onChanged: (_) => changed(),
                    onSubmitted: (_) => _ready ? look() : null,
                  ),
                ),
                if (job != null)
                  FilledButton.tonal(
                    onPressed: () {
                      job.stopping = true;
                      Core.stopJob(job.id);
                    },
                    child: Text(tr('Stop')),
                  )
                else
                  FilledButton.tonal(onPressed: _ready && !busy ? look : null, child: Text(tr('Look for it'))),
              ],
            ),
            Hint(
              tr(
                'Views, functions, triggers and the queries kept here are looked through for it. Nothing is changed until you say so.',
              ),
            ),
            const SizedBox(height: 12),
            if (busy) const LinearProgressIndicator(),
            if (_error case final e?) Wrong(e),
            if (f != null) ...[
              SqlView(widget.w.conn, (f['statements'] as List).join(';\n')),
              const SizedBox(height: 12),
              Text(
                places.isEmpty ? tr('Nothing else speaks of it.') : tr('{0} others speak of it', [places.length]),
                style: t.textTheme.titleMedium,
              ),
              for (final n in f['notes'] as List) Hint('$n'),
              for (final i in Iterable<int>.generate(places.length)) _place(i, c),
            ],
          ],
        ),
      ),
    );
  }
}
