// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

/// A text looked for in every table of a database.
library;

import 'dart:async';

import 'package:material_ui/material_ui.dart';

import 'core.dart';
import 'design.dart' show Json;
import 'model.dart';
import 'status_bar.dart';
import 'ui.dart';
import 'words.dart';

class FindPage extends StatefulWidget {
  const FindPage(this.app, this.w, {super.key});
  final AppState app;
  final Workspace w;

  static Future<void> show(BuildContext context, AppState app, Workspace w) =>
      Navigator.of(context).push(MaterialPageRoute<void>(builder: (_) => FindPage(app, w)));

  @override
  State<FindPage> createState() => FindPageState();
}

class FindPageState extends State<FindPage> {
  final _text = TextEditingController();
  bool _case = false, _whole = false, _all = false;

  /// Only in the schema chosen.
  bool _here = true;
  Json? found;
  String? _error;
  Job? _job;
  Timer? _timer;

  @override
  void dispose() {
    _timer?.cancel();
    if (_job case final j?) Core.stopJob(j.id);
    _text.dispose();
    super.dispose();
  }

  Future<void> find() async {
    if (_text.text.isEmpty || _job != null) return;
    final w = widget.w, job = Job(tr('Find in every table'));
    setState(() {
      _job = job;
      _error = found = null;
    });
    _timer = Timer.periodic(const Duration(milliseconds: 150), (_) => setState(() {}));
    try {
      found = await Core.slow({
        'op': 'find',
        'job': job.id,
        'conn': w.conn,
        'schema': w.schemas.isEmpty ? '' : w.schema,
        'ask': {
          'text': _text.text,
          'case': _case,
          'whole': _whole,
          'all': _all,
          // The one names are looked up in.
          if (_here && w.schemas.isNotEmpty) 'schemas': [''],
        },
      }) as Json;
    } on CoreError catch (e) {
      _error = e.message;
    }
    _timer?.cancel();
    _job = null;
    if (mounted) setState(() {});
  }

  void _open(Json h) {
    final w = widget.app.page(widget.w, h['sql'] as String);
    Navigator.pop(context);
    w.whenReady(w.executeAll);
  }

  Widget _hit(Json h, ColorScheme c) {
    final w = widget.w;
    final path = DbTable.pathOf(h['schema'] as String, h['table'] as String);
    final sql = w.tables.where((t) => t.path == path).firstOrNull?.sql;
    final hidden = w.hides ? w.private[sql] ?? const <String>{} : const <String>{};
    return ListTile(
      leading: Icon(Icons.table_chart_outlined, size: 20, color: c.primary),
      title: Text(path),
      subtitle: Text(
        [
          for (final p in (h['places'] as List).cast<Json>())
            '${p['column']}: ${hidden.contains(p['column']) ? Core.veil : p['like']}',
        ].join('\n'),
        maxLines: 6,
        overflow: TextOverflow.ellipsis,
      ),
      trailing: Text(
        h['more'] == true
            ? tr('more than {0} rows', [count(h['rows'] as int)])
            : tr('{0} rows', [count(h['rows'] as int)]),
      ),
      onTap: () => _open(h),
    );
  }

  @override
  Widget build(BuildContext context) {
    final t = Theme.of(context), c = t.colorScheme;
    final job = _job, at = job == null ? null : Core.progress(job.id), f = found;
    final hits = (f?['hits'] as List? ?? const []).cast<Json>(), failed = f?['failed'] as List? ?? const [];
    Widget choice(String label, bool on, void Function(bool) set) =>
        FilterChip(label: Text(label), selected: on, onSelected: job != null ? null : (v) => setState(() => set(v)));
    return Scaffold(
      appBar: AppBar(title: Text(tr('Find in every table'))),
      body: SafeArea(
        child: ListView(
          padding: const EdgeInsets.all(16),
          children: [
            Row(
              children: [
                Expanded(
                  child: TextField(
                    controller: _text,
                    autofocus: true,
                    autocorrect: false,
                    enabled: job == null,
                    decoration: InputDecoration(
                      labelText: tr('What to look for'),
                      prefixIcon: const Icon(Icons.search),
                    ),
                    onChanged: (_) => setState(() {}),
                    onSubmitted: (_) => find(),
                  ),
                ),
                const SizedBox(width: 8),
                if (job != null)
                  FilledButton.tonal(onPressed: () => Core.stopJob(job.id), child: Text(tr('Stop')))
                else
                  MainButton(tr('Find'), _text.text.isEmpty ? null : find),
              ],
            ),
            const SizedBox(height: 8),
            Wrap(
              spacing: 8,
              runSpacing: 8,
              children: [
                choice(tr('Capitals count'), _case, (v) => _case = v),
                choice(tr('The whole value'), _whole, (v) => _whole = v),
                if (widget.w.design != null) choice(tr('In numbers and dates too'), _all, (v) => _all = v),
                if (widget.w.schemas.length > 1) choice(tr('Only in {0}', [widget.w.schema]), _here, (v) => _here = v),
              ],
            ),
            Hint(tr('Every row of every table is read: on a large database it takes a while. It can be stopped.')),
            if (job != null) ...[
              const SizedBox(height: 12),
              LinearProgressIndicator(value: at == null || at.$2 == 0 ? null : at.$1 / at.$2),
              const SizedBox(height: 6),
              Text(
                tr('{0} of {1} tables: {2}', [at?.$1 ?? 0, at?.$2 ?? 0, at?.$3 ?? '']),
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
              ),
            ],
            const SizedBox(height: 12),
            if (_error case final e?) Wrong(e),
            if (f != null) ...[
              Text(
                hits.isEmpty
                    ? tr('It is in none of {0} tables.', [f['looked']])
                    : tr('In {0} of {1} tables', [hits.length, f['looked']]),
                style: t.textTheme.titleMedium,
              ),
              if (f['stopped'] == true) Hint(tr('It was stopped: the rest was not looked at.'), strong: true),
              for (final h in hits) _hit(h, c),
              if (failed.isNotEmpty) Hint(tr('These could not be read:'), strong: true),
              for (final x in failed) Hint('${(x as List)[0]}: ${x[1]}'),
            ],
          ],
        ),
      ),
    );
  }
}
