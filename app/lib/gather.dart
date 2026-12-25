// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

part of 'files.dart';

/// A table's name for what [sql] gives: that of the first it reads.
String _nameOf(String sql, Iterable<String> taken) {
  final from = RegExp(
    r'\bfrom\s+((?:["`\[]?[\p{L}\p{N}_$ ]+["`\]]\s*\.\s*|[\p{L}\p{N}_$]+\.)*)(["`\[][^"`\]]+["`\]]|[\p{L}\p{N}_$]+)',
    caseSensitive: false,
    unicode: true,
  ).firstMatch(sql);
  final base = (from?.group(2) ?? '')
      .toLowerCase()
      .replaceAll(RegExp(r'[^\p{L}\p{N}]+', unicode: true), '_')
      .replaceAll(RegExp(r'^_+|_+$'), '');
  final name = base.isEmpty || RegExp(r'^\d').hasMatch(base) ? 'result' : base;
  final all = {for (final t in taken) t.toLowerCase()};
  var out = name;
  for (var n = 2; all.contains(out); n++) {
    out = '${name}_$n';
  }
  return out;
}

/// As a name is written that may need its quotes.
String _written(String n) => RegExp(r'^[a-z_][a-z0-9_]*$').hasMatch(n) ? n : '"${n.replaceAll('"', '""')}"';

/// Where a result goes, and as what; gives `(Workspace?, String)`, null
/// being a new scratch database.
class GatherForm extends StatefulWidget {
  const GatherForm(this.app, this.w, {super.key});
  final AppState app;
  final Workspace w;

  @override
  State<GatherForm> createState() => _GatherFormState();
}

class _GatherFormState extends State<GatherForm> {
  late final List<Workspace> _places = [
    for (final x in widget.app.open)
      if (x != widget.w && x.linkState == 'ready' && !x.readOnly && x.design != null) x,
  ]..sort((a, b) => (b.inMemory ? 1 : 0) - (a.inMemory ? 1 : 0));
  late Workspace? _to = _places.where((x) => x.inMemory).firstOrNull;
  late final _name = TextEditingController(text: _suggested());

  String _suggested() => _nameOf(widget.w.results.where((r) => r.run == widget.w.run).firstOrNull?.sql ?? '', [
    ...?_to?.tables.map((t) => t.name),
  ]);

  @override
  void dispose() {
    _name.dispose();
    super.dispose();
  }

  String? get _why {
    final n = _name.text.trim();
    if (n.isEmpty) return tr('The new table needs a name.');
    if (_to?.tables.any((t) => t.schema.isEmpty && t.name.toLowerCase() == n.toLowerCase()) ?? false) {
      return tr('{0} is there already: choose another name.', [n]);
    }
    return null;
  }

  @override
  Widget build(BuildContext context) {
    final why = _why;
    return _form(
      context,
      title: tr('Join it with others'),
      error: null,
      yes: tr('Make the table'),
      onYes: why != null ? null : () => Navigator.pop(context, (_to, _name.text.trim())),
      parts: [
        _hint(
          context,
          tr(
            'The {0} rows of this result become a table, as they are now. Do the same with a result of another database, or import a file there, and one query reads them all.',
            [count(widget.w.rows)],
          ),
        ),
        _pick(
          tr('Where'),
          '${_to?.conn ?? ''}',
          {'': tr('A new scratch database'), for (final x in _places) '${x.conn}': x.title},
          (v) => setState(() {
            final was = _suggested();
            _to = _places.where((x) => '${x.conn}' == v).firstOrNull;
            if (_name.text == was) _name.text = _suggested();
          }),
        ),
        if (_to?.inMemory ?? true)
          _hint(context, tr('It is in this computer’s memory, and gone when its page is closed.'))
        else
          _hint(context, tr('The table is made in that database, and stays there.'), strong: true),
        Padding(
          padding: const EdgeInsets.only(top: 12),
          child: TextField(
            controller: _name,
            onChanged: (_) => setState(() {}),
            decoration: InputDecoration(labelText: tr('The table’s name'), errorText: why, errorMaxLines: 3),
          ),
        ),
      ],
    );
  }
}

/// The query that reads what is gathered: begun, and joined on while nobody
/// has changed it.
final _begun = Expando<({String sql, String table, List<String> columns})>();

void _begin(Workspace to, String table, List<String> columns) {
  final was = _begun[to];
  final t = _written(table);
  if (to.sql.text.trim().isEmpty) {
    to.sql.text = 'SELECT *\nFROM $t';
    _begun[to] = (sql: to.sql.text, table: t, columns: columns);
  } else if (was != null && was.sql == to.sql.text) {
    // A name both have, `id` last: that is most often each one's own.
    final there = {for (final c in was.columns) c.toLowerCase(): c};
    final same = columns.where((c) => there.containsKey(c.toLowerCase())).toList();
    final on = same.where((c) => c.toLowerCase() != 'id').firstOrNull ?? same.firstOrNull;
    final condition = on == null ? '' : '$t.${_written(on)} = ${was.table}.${_written(there[on.toLowerCase()]!)}';
    to.sql.text = '${was.sql}\nJOIN $t ON $condition';
    to.sql.selection = TextSelection.collapsed(offset: to.sql.text.length);
  }
}

/// Asks where the shown result goes, and makes a table of it there.
Future<void> showGather(BuildContext context, AppState app, Workspace w) async {
  final run = w.run;
  if (run == null) return;
  final columns = [for (final c in w.columns) c.name];
  final how = await showDialog<(Workspace?, String)>(context: context, builder: (_) => GatherForm(app, w));
  if (how == null || !context.mounted) return;
  await gather(context, app, run, columns, how.$1, how.$2);
}

/// Makes [table] of the result [run]; the page it is on, null if it failed.
Future<Workspace?> gather(
  BuildContext context,
  AppState app,
  int run,
  List<String> columns,
  Workspace? into,
  String table,
) async {
  final to = into ?? app.scratch(tr('Joined'));
  // Its database is there as long as somebody has it open: the page first.
  while (app.open.contains(to) && to.linkState != 'ready' && to.linkState != 'failed') {
    await Future<void>.delayed(const Duration(milliseconds: 30));
  }
  if (!context.mounted) return null;
  final r = await _work(context, app, to, tr('Making the table {0}', [table]), {
    'op': 'keep',
    'run': run,
    'table': table,
  });
  if (r == null) return null;
  final name = r['table'] as String;
  _begin(to, name, columns);
  if (!to.running && app.open.contains(to)) to.reconnect();
  app.show(to);
  final text = tr('{0} rows are in {1} now.', [count(r['rows'] as int), name]);
  app.record(
    LogEntry(at: DateTime.now(), connection: to.title, outcome: 'done', message: text, rows: r['rows'] as int),
  );
  if (!context.mounted) return to;
  (r['notes'] as List).isEmpty ? say(context, text) : await _tell(context, tr('Made'), '$text${_mind(r['notes'])}');
  return to;
}
