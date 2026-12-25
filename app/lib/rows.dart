// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

part of 'files.dart';

/// Asks which tables get how many rows made up, and fills them.
Future<void> showSeed(BuildContext context, AppState app, Workspace w, {DbTable? table}) async {
  final (List<TableId>, int)? of = await showDialog(
    context: context,
    builder: (_) => SeedForm(w, table: table),
  );
  if (of == null || !context.mounted) return;
  final r = await _work(context, app, w, tr('Making up rows'), {
    'op': 'seed',
    'wants': [
      for (final (_, name) in of.$1) {'table': name, 'rows': of.$2},
    ],
    // Other rows each time.
    'seed': DateTime.now().microsecondsSinceEpoch,
  });
  if (r == null) return;
  final what = [
    for (final t in r['tables'] as List) '${(t as List)[0]}: ${tr('{0} rows', [count(t[1] as int)])}',
  ];
  final notes = (r['notes'] as List).cast<String>();
  app.record(
    LogEntry(
      at: DateTime.now(),
      connection: w.title,
      outcome: 'done',
      message: '${tr('Rows made up')}: ${what.join(', ')}',
    ),
  );
  if (context.mounted) await _tell(context, tr('Rows made up'), [...what, ...notes].join('\n'));
}

class SeedForm extends StatefulWidget {
  const SeedForm(this.w, {this.table, super.key});
  final Workspace w;
  final DbTable? table;

  @override
  State<SeedForm> createState() => _SeedFormState();
}

class _SeedFormState extends State<SeedForm> {
  late final _all = [
    for (final t in widget.w.tables)
      if (t.schema.isEmpty) ('', t.name),
  ];
  late final _chosen = {if (widget.table case final t?) ('', t.name)};
  final _rows = TextEditingController(text: '100');

  @override
  void dispose() {
    _rows.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final n = int.tryParse(_rows.text.trim());
    final wrong = n == null || n < 1 || n > 1000000 ? tr('From 1 to {0}.', [count(1000000)]) : null;
    return AlertDialog(
      scrollable: true,
      title: Text(tr('Fill with test data')),
      content: SizedBox(
        width: 460,
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Hint(
              tr(
                'Rows are made up by the names, types and rules of the columns, and added to what is there. Relations lead to rows that exist. Nobody in them is real.',
              ),
            ),
            const SizedBox(height: 12),
            TextField(
              controller: _rows,
              keyboardType: TextInputType.number,
              decoration: InputDecoration(labelText: tr('New rows in each table'), errorText: wrong),
              onChanged: (_) => setState(() {}),
            ),
            const SizedBox(height: 8),
            _Ticks(_all, _chosen, () => setState(() {})),
          ],
        ),
      ),
      actions: [
        cancelButton(context),
        MainButton(
          tr('Fill'),
          wrong != null || _chosen.isEmpty ? null : () => Navigator.pop(context, (_chosen.toList(), n!)),
        ),
      ],
    );
  }
}

/// Looks for what is wrong with the rows of [t], and shows it.
Future<void> showQuality(BuildContext context, AppState app, Workspace w, DbTable t) async {
  final r = await _work(context, app, w, tr('Checking {0}', [t.name]), {
    'op': 'quality',
    'of': t.schema,
    'table': t.name,
  });
  if (r == null || !context.mounted) return;
  await Navigator.of(context).push(MaterialPageRoute<void>(builder: (_) => QualityPage(app, w, t, r)));
}

class QualityPage extends StatelessWidget {
  const QualityPage(this.app, this.w, this.table, this.found, {super.key});
  final AppState app;
  final Workspace w;
  final DbTable table;
  final Map<String, dynamic> found;

  static (IconData, String) _said(Map<String, dynamic> f, int rows) {
    final n = f['count'] as int, detail = f['detail'] as String;
    final part = rows == 0 ? '' : ' (${(n * 100 / rows).toStringAsFixed(n * 100 >= rows * 10 ? 0 : 1)}%)';
    final some = '${count(n)}$part';
    return switch (f['what']) {
      'missing' => (Icons.remove_circle_outline, tr('No value in {0} rows', [some])),
      'blank' => (Icons.space_bar, tr('An empty text in {0} rows', [some])),
      'same' => (Icons.drag_handle, tr('The same in every row: {0}', [detail])),
      'repeated' => (Icons.copy_all_outlined, tr('Nearly every value is there once, but not in {0} rows', [some])),
      'far' => (
        Icons.scatter_plot_outlined,
        tr('Far from the others in {0} rows, the farthest is {1}', [some, detail]),
      ),
      'spelled' => (
        Icons.text_fields,
        tr('{0} values are written in more than one way: other capitals, or spaces', [count(n)]),
      ),
      'day' => (Icons.event_busy_outlined, tr('A day out of the ordinary in {0} rows, not in {1}', [some, detail])),
      _ => (Icons.link_off, tr('What it refers to in {1} is not there, in {0} rows', [some, detail])),
    };
  }

  @override
  Widget build(BuildContext context) {
    final c = Theme.of(context).colorScheme, rows = found['rows'] as int;
    final all = (found['findings'] as List).cast<Map<String, dynamic>>();
    final notes = (found['notes'] as List).cast<String>();
    final private = w.private[table.sql] ?? const <String>{};
    return Scaffold(
      appBar: AppBar(title: Text('${tr('Data check')} · ${table.name}', overflow: TextOverflow.ellipsis)),
      body: SafeArea(
        child: Align(
          alignment: Alignment.topCenter,
          child: ConstrainedBox(
            constraints: const BoxConstraints(maxWidth: 800),
            child: ListView(
              padding: const EdgeInsets.all(16),
              children: [
                Hint(
                  '${tr('{0} rows', [count(rows)])}, ${tr('{0} columns', [count(found['columns'] as int)])}. '
                  '${tr('These may be right as they are: you know what the data means.')}',
                ),
                const SizedBox(height: 8),
                if (all.isEmpty) Nothing(rows == 0 ? tr('There are no rows.') : tr('Nothing odd was found.')),
                for (final f in all)
                  if (_said(
                        // A value that is about people stays hidden here too.
                        w.hides && private.contains(f['column']) ? {...f, 'detail': Core.veil} : f,
                        rows,
                      )
                      case (final icon, final words))
                    ListTile(
                      contentPadding: const EdgeInsets.symmetric(horizontal: 4),
                      leading: Icon(icon, color: c.primary),
                      title: Text(f['column'] as String),
                      subtitle: Text(words),
                      trailing: TextButton(
                        onPressed: () {
                          app.page(w, f['sql'] as String);
                          Navigator.pop(context);
                        },
                        child: Text(tr('See them')),
                      ),
                    ),
                if (notes.isNotEmpty) ...[
                  const SizedBox(height: 12),
                  Wrong('${tr('Not looked at:')}\n${notes.join('\n')}'),
                ],
              ],
            ),
          ),
        ),
      ),
    );
  }
}
