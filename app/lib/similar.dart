// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

/// Rows alike: the nearest by a vector column, and how many of the truly
/// nearest an approximate index finds.
library;

import 'dart:async';
import 'dart:io';

import 'package:material_ui/material_ui.dart';

import 'chart.dart';
import 'core.dart';
import 'model.dart';
import 'notebook.dart' show CellAnswer;
import 'status_bar.dart';
import 'ui.dart';
import 'words.dart';

enum Distance {
  cosine('<=>', 'vector_cosine_ops'),
  euclidean('<->', 'vector_l2_ops'),
  inner('<#>', 'vector_ip_ops');

  const Distance(this.sign, this.opclass);
  final String sign, opclass;

  String get told => switch (this) {
    cosine => tr('Cosine'),
    euclidean => tr('Euclidean'),
    inner => tr('Inner product'),
  };
}

/// How far the search looks: more finds more, and takes longer.
const reaches = [10, 20, 40, 80, 160, 320];
const _tries = 20;

String _name(String s) => '"${s.replaceAll('"', '""')}"';
String _text(String s) => "'${s.replaceAll("'", "''")}'";
final _numbers = RegExp(r'^\[\s*[-+0-9.eE]+(\s*,\s*[-+0-9.eE]+)*\s*\]$');

/// A search over [table]'s [column].
class Search {
  Search(this.table, this.column, this.distance);
  final DbTable table;
  final String column;
  final Distance distance;

  String? get key {
    final keys = [
      for (final c in table.columns)
        if (c.key) c.name,
    ];
    return keys.length == 1 ? keys.single : null;
  }

  /// The nearest [k] to [vector]; [exact]: with every row looked at.
  String nearest(String vector, int k, {String? but, bool exact = false, bool bare = false}) {
    final far = '${_name(column)} ${distance.sign} ${_text(vector)}';
    final shown = [
      if (!bare)
        for (final c in table.columns)
          if (!isVector(c.type) && !c.type.startsWith('sparsevec')) _name(c.name),
    ].take(6);
    return 'SELECT ${[...shown, '$far AS distance'].join(', ')}\nFROM ${table.sql}'
        '${but == null ? '' : '\nWHERE ${_name(key!)} <> ${_text(but)}'}'
        // What is computed from the distance is no index's to answer.
        '\nORDER BY ${exact ? '($far) + 0' : far} LIMIT $k';
  }

  String vectorOf(String of) =>
      'SELECT ${_name(column)} FROM ${table.sql} WHERE ${_name(key!)} = ${_text(of)} AND ${_name(column)} IS NOT NULL';

  String get index =>
      'CREATE INDEX ON ${table.sql} USING hnsw (${_name(column)} '
      '${table.columns.firstWhere((c) => c.name == column).type.toLowerCase().startsWith('halfvec') ? distance.opclass.replaceFirst('vector', 'halfvec') : distance.opclass})';
}

/// How many of the [exact] nearest were [found]: by their distance, so that
/// of rows as far as each other either is right.
double recall(List<double> exact, List<double> found) {
  if (exact.isEmpty) return 1;
  final edge = exact.last + exact.last.abs() * 1e-6 + 1e-9;
  return found.where((d) => d <= edge).length.clamp(0, exact.length) / exact.length;
}

class Reach {
  Reach(this.ef, this.found, this.ms);

  /// Null: every row looked at.
  final int? ef;
  final double found, ms;
}

class SimilarPage extends StatefulWidget {
  const SimilarPage(this.app, this.w, this.table, {super.key});
  final AppState app;
  final Workspace w;
  final DbTable table;

  static Future<void> show(BuildContext context, AppState app, Workspace w, [DbTable? table]) {
    final t = table ?? w.tables.where((t) => t.columns.any((c) => isVector(c.type))).firstOrNull;
    if (t == null) {
      say(context, tr('No table here has a column of vectors.'));
      return Future.value();
    }
    return Navigator.of(context).push(MaterialPageRoute<void>(builder: (_) => SimilarPage(app, w, t)));
  }

  @override
  State<SimilarPage> createState() => SimilarPageState();
}

class SimilarPageState extends State<SimilarPage> {
  final of = TextEditingController();
  late String column = _vectors.first;
  Distance distance = Distance.cosine;
  int k = 10, ef = 40;

  /// What is looked for: a row's key, a text for [_model], or a vector.
  String by = 'row';
  List<String> _models = [];
  String? _model;

  Future<int>? _conn;
  bool _gone = false, busy = false, _stop = false;
  String? error;
  CellAnswer? answer;
  double? found, ms, exactMs;

  /// The index that answered; empty: none.
  String? index;
  List<Reach> reached = [];

  Workspace get w => widget.w;
  DbTable get t => widget.table;
  List<String> get _vectors => [
    for (final c in t.columns)
      if (isVector(c.type)) c.name,
  ];
  Search get search => Search(t, column, distance);

  @override
  void initState() {
    super.initState();
    if (search.key == null) by = 'vector';
    unawaited(_begin());
  }

  @override
  void dispose() {
    _gone = true;
    _conn?.then(Core.disconnect).ignore();
    of.dispose();
    super.dispose();
  }

  Future<int> _session() => _conn ??= () async {
    final c = await Core.slow({'op': 'beside', 'conn': w.conn, 'temp': Directory.systemTemp.path}) as int;
    if (w.schemas.isNotEmpty) Core.chooseSchema(c, w.schema);
    return c;
  }();

  Future<(CellAnswer, double)> _ask(String sql) async {
    final r = await Core.slow({
      'op': 'cell',
      'conn': await _session(),
      'sql': sql,
      'target': w.target,
      'hide': true,
    }) as Map<String, dynamic>;
    return (CellAnswer(w, r), (r['us'] as int) / 1000);
  }

  Future<void> _reach(int ef) async =>
      Core.slow({'op': 'ask', 'conn': await _session(), 'sql': 'SET hnsw.ef_search = $ef'});

  static List<double> _far(CellAnswer a) => [for (final r in a.rows) double.tryParse(r.last ?? '') ?? double.infinity];

  Future<void> _begin() async {
    try {
      // The distance its index is made for, and a row to begin with.
      final models = w.modelsBy;
      if (models != null) {
        final (m, _) = await _ask(models);
        _models = [for (final r in m.rows) r.first!];
        _model = _models.firstOrNull;
      }
      if (by == 'row' && of.text.isEmpty) {
        final (a, _) = await _ask(
          'SELECT ${_name(search.key!)} FROM ${t.sql} WHERE ${_name(column)} IS NOT NULL LIMIT 1',
        );
        if (a.rows.isNotEmpty) of.text = a.rows.first.first ?? '';
      }
      if (_gone) return;
      final (one, _) = await _ask('SELECT ${_name(column)} FROM ${t.sql} WHERE ${_name(column)} IS NOT NULL LIMIT 1');
      for (final d in one.rows.isEmpty ? const <Distance>[] : Distance.values) {
        final sql = Search(t, column, d).nearest(one.rows.first.first!, 10, bare: true);
        if ((await _index(sql)).isNotEmpty) {
          distance = d;
          break;
        }
      }
    } on CoreError catch (e) {
      error = e.message;
    }
    if (!_gone) setState(() {});
  }

  /// The index that answers [sql], at the reach set; empty: none, every row
  /// is looked at.
  Future<String> _index(String sql) async {
    final (plan, _) = await _ask('EXPLAIN $sql');
    for (final r in plan.rows) {
      final m = RegExp(r'Index Scan using (.+?) on ').firstMatch(r.first ?? '');
      // Another index may serve the condition, and not the order.
      if (m != null && plan.rows.every((r) => !RegExp(r'\bSeq Scan\b').hasMatch(r.first ?? ''))) return m[1]!;
    }
    return '';
  }

  Future<String> _vector() async {
    final what = of.text.trim();
    if (what.isEmpty) throw CoreError(tr('Say what to look for.'));
    if (by == 'vector') {
      if (!_numbers.hasMatch(what)) throw CoreError(tr('A vector looks like [0.1, 0.2, 0.3].'));
      return what;
    }
    final (a, _) = await _ask(
      by == 'row' ? search.vectorOf(what) : 'SELECT embed(${_text(what)}, ${_text(_model!)}, ${_text('query')})',
    );
    final v = a.rows.firstOrNull?.first;
    if (v == null) throw CoreError(tr('No row with this key has a vector.'));
    return v;
  }

  Future<void> _work(Future<void> Function() f) async {
    if (busy) return;
    setState(() {
      busy = true;
      _stop = false;
      error = null;
    });
    String? wrong;
    try {
      await f();
    } on CoreError catch (e) {
      wrong = e.message;
      final old = _conn;
      _conn = null;
      old?.then(Core.disconnect).ignore();
    }
    if (_gone) return;
    setState(() {
      busy = false;
      error = wrong;
    });
  }

  Future<void> find() => _work(() async {
    final v = await _vector(), s = search;
    final but = by == 'row' ? of.text.trim() : null;
    await _reach(ef);
    final sql = s.nearest(v, k, but: but), way = await _index(sql);
    final (a, took) = await _ask(sql);
    final (e, whole) = await _ask(s.nearest(v, k, but: but, exact: true, bare: true));
    if (_gone) return;
    setState(() {
      index = way;
      answer = a;
      ms = took;
      exactMs = whole;
      found = recall(_far(e), _far(a));
    });
  });

  /// Some rows looked for at every reach, and by looking at every row.
  Future<void> measure() => _work(() async {
    final s = search;
    setState(() => reached = []);
    final (some, _) = await _ask(
      'SELECT ${_name(column)} FROM ${t.sql} WHERE ${_name(column)} IS NOT NULL ORDER BY random() LIMIT $_tries',
    );
    final vectors = [for (final r in some.rows) r.first!];
    if (vectors.isEmpty) throw CoreError(tr('There are no vectors in it yet.'));
    final used = <int>[];
    for (final e in reaches.where((e) => e >= k)) {
      await _reach(e);
      // With a longer one the server may rather look at every row.
      if ((await _index(s.nearest(vectors.first, k, bare: true))).isEmpty) break;
      used.add(e);
    }
    if (used.isEmpty) throw CoreError(tr('No index answers this search, so there is none to measure.'));
    final truth = <List<double>>[];
    var sum = 0.0;
    for (final v in vectors) {
      if (_gone || _stop) return;
      final (a, took) = await _ask(s.nearest(v, k, exact: true, bare: true));
      truth.add(_far(a));
      sum += took;
    }
    final whole = Reach(null, 1, sum / vectors.length);
    // The first time reads what the others find in memory.
    await _ask(s.nearest(vectors.first, k, bare: true));
    for (final e in used) {
      await _reach(e);
      var (right, time) = (0.0, 0.0);
      for (final (i, v) in vectors.indexed) {
        if (_gone || _stop) return;
        final (a, took) = await _ask(s.nearest(v, k, bare: true));
        right += recall(truth[i], _far(a));
        time += took;
      }
      if (_gone) return;
      setState(
        () => reached = [
          ...reached.where((r) => r.ef != null),
          Reach(e, right / vectors.length, time / vectors.length),
          whole,
        ],
      );
    }
  });

  static String _ms(double v) => '${v.toStringAsFixed(v < 10 ? 2 : (v < 100 ? 1 : 0))} ms';
  static String _part(double v) => '${(v * 100).toStringAsFixed(v == 1 ? 0 : 1)}%';

  // -------------------------------------------------------------- the page

  Widget _pick<T>(String label, T chosen, List<(T, String)> of, ValueChanged<T> take, {double width = 170}) =>
      DropdownMenu<T>(
        key: ValueKey((label, chosen, of.length)),
        width: width,
        label: Text(label),
        initialSelection: chosen,
        requestFocusOnTap: false,
        onSelected: busy ? null : (v) => v == null ? null : setState(() => take(v)),
        dropdownMenuEntries: [for (final (v, name) in of) DropdownMenuEntry(value: v, label: name)],
      );

  Widget _rows(CellAnswer a) => SingleChildScrollView(
    scrollDirection: Axis.horizontal,
    child: DataTable(
      headingRowHeight: 32,
      dataRowMinHeight: 28,
      dataRowMaxHeight: 28,
      columnSpacing: 24,
      columns: [for (final x in a.columns) DataColumn(label: Text(x.name), numeric: x.numeric)],
      rows: [
        for (var r = 0; r < a.rows.length; r++)
          DataRow(
            cells: [
              for (var i = 0; i < a.columns.length; i++)
                DataCell(
                  ConstrainedBox(
                    constraints: const BoxConstraints(maxWidth: 360),
                    child: Text(
                      i == a.columns.length - 1
                          ? (double.tryParse(a.at(r, i) ?? '')?.toStringAsFixed(4) ?? '')
                          : a.at(r, i) ?? 'NULL',
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                    ),
                  ),
                ),
            ],
          ),
      ],
    ),
  );

  Widget _measured() {
    final some = [
      for (final r in reached)
        if (r.ef != null) r,
    ];
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        SingleChildScrollView(
          scrollDirection: Axis.horizontal,
          child: DataTable(
            headingRowHeight: 32,
            dataRowMinHeight: 28,
            dataRowMaxHeight: 28,
            columns: [
              DataColumn(label: Text(tr('Reach'))),
              DataColumn(label: Text(tr('Found of the nearest {0}', [k])), numeric: true),
              DataColumn(label: Text(tr('Mean time')), numeric: true),
            ],
            rows: [
              for (final r in reached)
                DataRow(
                  cells: [
                    DataCell(Text(r.ef == null ? tr('Every row') : '${r.ef}')),
                    DataCell(Text(_part(r.found))),
                    DataCell(Text(_ms(r.ms))),
                  ],
                ),
            ],
          ),
        ),
        if (some.length > 1)
          ColoredBox(
            color: ChartInk.of(Theme.of(context).brightness).surface,
            child: SizedBox(
              height: 220,
              child: Chart(
                ChartSpec(
                  kind: ChartKind.line,
                  title: tr('Found, in percent, by reach'),
                  labels: [for (final r in some) '${r.ef}'],
                  series: [
                    ChartSeries(tr('Found'), [for (final r in some) r.found * 100]),
                  ],
                ),
              ),
            ),
          ),
        Hint(tr('The mean of {0} rows taken at random, each looked for by itself.', [_tries])),
      ],
    );
  }

  @override
  Widget build(BuildContext context) {
    final touch = small(context), head = Theme.of(context).textTheme.titleMedium;
    final a = answer;
    return Scaffold(
      appBar: AppBar(title: Text('${tr('Rows alike')} · ${t.name}', overflow: TextOverflow.ellipsis)),
      body: SafeArea(
        child: Align(
          alignment: Alignment.topCenter,
          child: ConstrainedBox(
            constraints: const BoxConstraints(maxWidth: 940),
            child: ListView(
              padding: EdgeInsets.all(touch ? 12 : 20),
              children: [
                Wrap(
                  spacing: 8,
                  runSpacing: 12,
                  children: [
                    if (_vectors.length > 1)
                      _pick(tr('Column'), column, [for (final c in _vectors) (c, c)], (v) => column = v),
                    _pick(
                      tr('Like'),
                      by,
                      [
                        if (search.key != null) ('row', tr('a row of it')),
                        if (_models.isNotEmpty) ('text', tr('a text')),
                        ('vector', tr('a vector')),
                      ],
                      (v) {
                        by = v;
                        of.clear();
                      },
                    ),
                    if (by == 'text') _pick(tr('Model'), _model!, [for (final m in _models) (m, m)], (v) => _model = v),
                    _pick(tr('Distance'), distance, [
                      for (final d in Distance.values) (d, d.told),
                    ], (v) => distance = v),
                    _pick(
                      tr('How many'),
                      k,
                      [
                        for (final n in const [5, 10, 20, 50]) (n, '$n'),
                      ],
                      (v) {
                        k = v;
                        if (ef < k) ef = reaches.firstWhere((e) => e >= k);
                      },
                      width: 120,
                    ),
                    _pick(
                      tr('Reach'),
                      ef,
                      [
                        for (final e in reaches)
                          if (e >= k) (e, '$e'),
                      ],
                      (v) => ef = v,
                      width: 120,
                    ),
                  ],
                ),
                const SizedBox(height: 12),
                TextField(
                  controller: of,
                  minLines: 1,
                  maxLines: 3,
                  decoration: InputDecoration(
                    labelText: switch (by) {
                      'row' => search.key!,
                      'text' => tr('Text'),
                      _ => tr('Vector'),
                    },
                  ),
                  onSubmitted: (_) => find(),
                ),
                const SizedBox(height: 12),
                Wrap(
                  spacing: 8,
                  runSpacing: 8,
                  crossAxisAlignment: WrapCrossAlignment.center,
                  children: [
                    MainButton(tr('Find'), busy ? null : find),
                    if (busy)
                      OtherButton(tr('Stop'), () => _stop = true)
                    else
                      OtherButton(tr('Measure the index'), measure),
                    OtherButton(
                      tr('To the editor'),
                      busy
                          ? null
                          : () => _work(() async {
                              final sql = search.nearest(await _vector(), k, but: by == 'row' ? of.text.trim() : null);
                              if (!mounted) return;
                              w.addStatement(sql);
                              Navigator.of(this.context).pop();
                            }),
                    ),
                  ],
                ),
                if (busy) const Padding(padding: EdgeInsets.only(top: 12), child: LinearProgressIndicator()),
                if (error != null) Padding(padding: const EdgeInsets.only(top: 12), child: Wrong(error!)),
                if (a != null) ...[
                  const SizedBox(height: 16),
                  Text(tr('The nearest'), style: head),
                  const SizedBox(height: 4),
                  Hint(
                    index!.isEmpty
                        ? tr('No index answers it: every row was looked at, in {0}.', [_ms(ms!)])
                        : tr('{0} found {1} of them in {2}; looking at every row takes {3}.', [
                            index,
                            _part(found!),
                            _ms(ms!),
                            _ms(exactMs!),
                          ]),
                  ),
                  _rows(a),
                  if (index!.isEmpty)
                    Hint(
                      tr(
                        'With an index already there, the server found this quicker: the table is small, or ANALYZE has not looked at it yet.',
                      ),
                    ),
                  if (index!.isEmpty)
                    Align(
                      alignment: Alignment.centerLeft,
                      child: OtherButton(tr('An index for it, to the editor'), () {
                        w.addStatement(search.index);
                        Navigator.of(context).pop();
                      }),
                    ),
                ],
                if (reached.isNotEmpty) ...[
                  const SizedBox(height: 16),
                  Text(tr('What the index finds'), style: head),
                  _measured(),
                ],
                const SizedBox(height: 12),
                Hint(
                  tr(
                    'The reach is hnsw.ef_search: how many candidates the index looks at. It holds for this page only.',
                  ),
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}
