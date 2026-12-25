// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

/// A result as a chart: the first guess is made from its columns, all of it
/// can be chosen otherwise.
library;

import 'dart:convert';

import 'package:material_ui/material_ui.dart';

import 'chart.dart';
import 'core.dart';
import 'files.dart';
import 'model.dart';
import 'status_bar.dart';
import 'ui.dart';
import 'words.dart';

/// What is done with the rows that share a place.
enum Together { sum, mean, count, each }

/// What is drawn of a result.
class ChartPlan {
  ChartPlan({required this.kind, this.along, required this.values, this.split, this.together = Together.sum});

  factory ChartPlan.of(Map<String, dynamic> j) => ChartPlan(
    kind: ChartKind.values.byName(j['kind'] as String),
    along: j['along'] as int?,
    values: (j['values'] as List).cast<int>(),
    split: j['split'] as int?,
    together: Together.values.byName(j['together'] as String),
  );

  Map<String, Object?> get json => {
    'kind': kind.name,
    'along': along,
    'values': values,
    'split': split,
    'together': together.name,
  };

  ChartKind kind;

  /// The columns: of the places, of the figures, and one whose values are
  /// series of their own.
  int? along, split;
  List<int> values;
  Together together;

  static final _time = RegExp('date|time', caseSensitive: false);
  static final _key = RegExp(r'(^|_)(id|nr|no|key)$', caseSensitive: false);

  /// What is likely meant by [columns]; null: nothing in them can be drawn.
  static ChartPlan? guess(List<ResultColumn> columns) {
    final figures = [
      for (final (i, c) in columns.indexed)
        if (c.numeric) i,
    ];
    // A number that only names a row is not a figure, unless it is all there is.
    final real = [
      for (final i in figures)
        if (!_key.hasMatch(columns[i].name)) i,
    ];
    final values = real.isEmpty ? figures : real;
    final time = columns.indexWhere((c) => !c.numeric && _time.hasMatch(c.type));
    if (time >= 0) {
      return ChartPlan(
        kind: ChartKind.line,
        along: time,
        values: values.take(4).toList(),
        together: values.isEmpty ? Together.count : Together.sum,
      );
    }
    final text = columns.indexWhere((c) => !c.numeric);
    if (text >= 0) {
      return ChartPlan(
        kind: ChartKind.bars,
        along: text,
        values: values.take(1).toList(),
        together: values.isEmpty ? Together.count : Together.sum,
      );
    }
    if (values.length >= 2) {
      return ChartPlan(kind: ChartKind.dots, along: values[0], values: [values[1]], together: Together.each);
    }
    if (values.isEmpty) return null;
    return ChartPlan(kind: ChartKind.line, along: null, values: values, together: Together.each);
  }

  bool fits(List<ResultColumn> columns) =>
      [?along, ?split, ...values].every((i) => i < columns.length) && values.every((i) => columns[i].numeric);
}

/// Bars that can be told apart and read; points of a line; dots.
int _mostPlaces(ChartKind k) => switch (k) {
  ChartKind.bars => 40,
  ChartKind.columns => 100,
  ChartKind.line => 5000,
  ChartKind.dots => 5000,
};

/// [cell] of a row and a column of [columns]; null for NULL. What it leaves
/// out is told.
({ChartSpec? spec, List<String> notes}) chartOf(
  ChartPlan p,
  List<ResultColumn> columns,
  int rows,
  String? Function(int row, int column) cell, {
  String title = '',
}) {
  final notes = <String>[];
  double? number(int r, int c) => double.tryParse(cell(r, c) ?? '');
  if (p.kind == ChartKind.dots) {
    if (p.along == null || p.values.isEmpty || !columns[p.along!].numeric) {
      return (spec: null, notes: [tr('Dots need a number along the bottom and one upwards.')]);
    }
    final kinds = p.split == null ? <String>[] : _kinds(p.split!, rows, cell, 3, notes);
    final n = rows.clamp(0, _mostPlaces(p.kind));
    if (n < rows) notes.add(tr('Only the first {0} rows are drawn.', [count(n)]));
    final y = p.values.first;
    return (
      spec: ChartSpec(
        kind: p.kind,
        title: title,
        labels: [
          for (var r = 0; r < n; r++) tr('Row {0}', [r + 1]),
        ],
        xs: [for (var r = 0; r < n; r++) number(r, p.along!)],
        series: kinds.isEmpty
            ? [
                ChartSeries(columns[y].name, [for (var r = 0; r < n; r++) number(r, y)]),
              ]
            : [
                for (final k in kinds)
                  ChartSeries(k, [
                    for (var r = 0; r < n; r++) _kindOf(cell(r, p.split!), kinds) == k ? number(r, y) : null,
                  ]),
              ],
        xName: columns[p.along!].name,
        yName: columns[y].name,
      ),
      notes: notes,
    );
  }
  final counted = p.together == Together.count;
  if (!counted && p.values.isEmpty) {
    return (spec: null, notes: [tr('Choose the figures to be drawn.')]);
  }
  // The places in the order they come in.
  final places = <String, int>{}, labels = <String>[];
  int placeOf(int r) {
    final label = p.along == null ? '${r + 1}' : cell(r, p.along!) ?? 'NULL';
    final key = p.together == Together.each ? '$r' : label;
    return places.putIfAbsent(key, () {
      labels.add(label);
      return labels.length - 1;
    });
  }

  final kinds = p.split == null ? <String>[] : _kinds(p.split!, rows, cell, mostSeries, notes);
  final names = kinds.isNotEmpty
      ? kinds
      : counted
      ? [tr('Rows')]
      : [for (final v in p.values.take(mostSeries)) columns[v].name];
  final sums = [for (final _ in names) <double?>[]], counts = [for (final _ in names) <int>[]];
  void put(int series, int place, double v) {
    final (s, n) = (sums[series], counts[series]);
    while (s.length <= place) {
      s.add(null);
      n.add(0);
    }
    s[place] = (s[place] ?? 0) + v;
    n[place]++;
  }

  for (var r = 0; r < rows; r++) {
    final place = placeOf(r);
    if (kinds.isNotEmpty) {
      final v = counted ? 1.0 : number(r, p.values.first);
      if (v != null) put(kinds.indexOf(_kindOf(cell(r, p.split!), kinds)), place, v);
    } else if (counted) {
      put(0, place, 1);
    } else {
      for (final (k, v) in p.values.take(mostSeries).indexed) {
        if (number(r, v) case final x?) put(k, place, x);
      }
    }
  }
  if (kinds.isEmpty && p.values.length > mostSeries) {
    notes.add(tr('Only the first {0} figures are drawn.', [mostSeries]));
  }
  final n = labels.length.clamp(0, _mostPlaces(p.kind));
  if (n < labels.length) notes.add(tr('Only the first {0} of {1} are drawn.', [count(n), count(labels.length)]));
  double? at(int k, int i) {
    if (i >= sums[k].length || sums[k][i] == null) return null;
    return p.together == Together.mean ? sums[k][i]! / counts[k][i] : sums[k][i];
  }

  final figureName = counted ? tr('Rows') : columns[p.values.first].name;
  return (
    spec: ChartSpec(
      kind: p.kind,
      title: title,
      labels: labels.take(n).toList(),
      series: [
        for (final (k, name) in names.indexed) ChartSeries(name, [for (var i = 0; i < n; i++) at(k, i)]),
      ],
      xName: p.kind == ChartKind.bars || p.along == null ? '' : columns[p.along!].name,
      yName: p.kind == ChartKind.bars || names.length > 1 && kinds.isEmpty ? '' : figureName,
    ),
    notes: notes,
  );
}

/// The [most] values that most rows have, one of them for all the others.
List<String> _kinds(int column, int rows, String? Function(int, int) cell, int most, List<String> notes) {
  final all = <String, int>{};
  for (var r = 0; r < rows; r++) {
    all.update(cell(r, column) ?? 'NULL', (n) => n + 1, ifAbsent: () => 1);
  }
  if (all.length <= most) return all.keys.toList();
  final by = all.keys.toList()..sort((a, b) => all[b]!.compareTo(all[a]!));
  notes.add(tr('{0} values are drawn together, as others.', [count(all.length - most + 1)]));
  return [...by.take(most - 1), tr('Others')];
}

String _kindOf(String? v, List<String> kinds) => kinds.contains(v ?? 'NULL') ? v ?? 'NULL' : kinds.last;

/// Rows that are read for a chart.
const mostDrawn = 20000;

class ResultChart extends StatefulWidget {
  const ResultChart(this.app, this.w, this.run, {super.key});
  final AppState app;
  final Workspace w;
  final int run;

  @override
  State<ResultChart> createState() => ResultChartState();
}

class ResultChartState extends State<ResultChart> {
  Object? _of;
  ({ChartSpec? spec, List<String> notes})? _made;

  Workspace get w => widget.w;
  ChartPlan? get plan => w.chartOf(widget.run);

  void change(void Function(ChartPlan p) f) {
    f(plan!);
    setState(() => _of = null);
  }

  ({ChartSpec? spec, List<String> notes}) _make(ChartPlan p, List<ResultColumn> columns) {
    final rows = w.rowsOf(widget.run), read = rows.clamp(0, mostDrawn);
    final wanted = {?p.along, ?p.split, ...p.values}.toList();
    final parts = [
      for (var from = 0; from < read; from += 2000) Core.window(widget.run, from, (read - from).clamp(0, 2000), wanted),
    ];
    String? cell(int r, int c) {
      final (part, row, column) = (parts[r ~/ 2000], r % 2000, wanted.indexOf(c));
      if (part == null || row >= part.rows || part.isNull(row, column) || part.isMissing(row, column)) return null;
      return part.text(row, column);
    }

    final made = chartOf(p, columns, read, cell);
    return (
      spec: made.spec,
      notes: [
        if (read < rows) tr('Made of the first {0} of {1} rows.', [count(read), count(rows)]),
        ...made.notes,
      ],
    );
  }

  Future<void> _save(String kind) {
    final spec = _made!.spec!;
    const size = Size(1200, 700);
    final look = Theme.of(context).brightness;
    return savePicture(
      context,
      widget.app,
      tr('chart'),
      kind,
      () async => kind == 'svg'
          ? utf8.encode(chartSvg(spec, size, brightness: look))
          : await chartPng(spec, size, brightness: look),
    );
  }

  @override
  Widget build(BuildContext context) {
    final columns = w.columnsOf(widget.run), p = plan;
    if (p == null) return Nothing(tr('There is no number in it to be drawn.'));
    final key = (w.rowsOf(widget.run), w.revisionOf(widget.run));
    if (_made == null || _of != key) {
      _made = _make(p, columns);
      _of = key;
    }
    final made = _made!;
    final c = Theme.of(context).colorScheme;
    final controls = ChartChoices(
      plan: p,
      columns: columns,
      change: change,
      after: PopupMenuButton<String>(
        tooltip: tr('Save the picture'),
        enabled: made.spec != null,
        icon: const Icon(Icons.save_alt, size: 20),
        onSelected: _save,
        itemBuilder: (_) => [
          PopupMenuItem(value: 'svg', child: Text(tr('Save as SVG…'))),
          PopupMenuItem(value: 'png', child: Text(tr('Save as PNG…'))),
        ],
      ),
    );
    return LayoutBuilder(
      builder: (context, box) {
        final chart = switch (made.spec) {
          final s? => Chart(s),
          null => const SizedBox(),
        };
        final notes = [for (final n in made.notes) Hint(n)];
        // Where the choices leave no room, the chart is below them.
        final low = box.maxHeight < 380;
        final all = [
          Padding(
            padding: const EdgeInsets.fromLTRB(12, 8, 12, 4),
            child: Align(alignment: Alignment.centerLeft, child: controls),
          ),
          if (notes.isNotEmpty)
            Padding(
              padding: const EdgeInsets.symmetric(horizontal: 12),
              child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: notes),
            ),
        ];
        return ColoredBox(
          color: ChartInk.of(Theme.of(context).brightness).surface,
          child: low || small(context)
              ? ListView(
                  children: [
                    ...all,
                    SizedBox(height: 300, child: chart),
                  ],
                )
              : Column(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: [
                    Material(
                      color: c.surface,
                      child: Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: all),
                    ),
                    Expanded(child: chart),
                  ],
                ),
        );
      },
    );
  }
}

/// What is drawn along what, and how.
class ChartChoices extends StatelessWidget {
  const ChartChoices({required this.plan, required this.columns, required this.change, this.after, super.key});
  final ChartPlan plan;
  final List<ResultColumn> columns;
  final void Function(void Function(ChartPlan p)) change;
  final Widget? after;

  @override
  Widget build(BuildContext context) {
    final p = plan;
    DropdownMenu<int> pick(String label, int? chosen, List<(int, String)> of, void Function(int? v) take) =>
        DropdownMenu<int>(
          key: ValueKey((label, chosen, of.length)),
          width: 160,
          menuHeight: 320,
          label: Text(label),
          initialSelection: chosen ?? -1,
          requestFocusOnTap: false,
          textStyle: const TextStyle(fontSize: 13),
          onSelected: (v) => take(v == null || v < 0 ? null : v),
          dropdownMenuEntries: [for (final (i, name) in of) DropdownMenuEntry(value: i, label: name)],
        );
    final every = [for (final (i, x) in columns.indexed) (i, x.name)];
    final dots = p.kind == ChartKind.dots;
    return Wrap(
      spacing: 8,
      runSpacing: 8,
      crossAxisAlignment: WrapCrossAlignment.center,
      children: [
        for (final (k, icon, name) in [
          (ChartKind.bars, Icons.align_horizontal_left, tr('Bars')),
          (ChartKind.columns, Icons.bar_chart, tr('Columns')),
          (ChartKind.line, Icons.show_chart, tr('Line')),
          (ChartKind.dots, Icons.scatter_plot_outlined, tr('Dots')),
        ])
          IconButton(
            tooltip: name,
            isSelected: p.kind == k,
            icon: Icon(icon, size: 20),
            onPressed: () => change((p) => p.kind = k),
          ),
        pick(tr('Along'), p.along, [
          if (!dots) (-1, tr('The rows, as they come')),
          for (final (i, x) in every)
            if (!dots || columns[i].numeric) (i, x),
        ], (v) => change((p) => p.along = v)),
        MenuAnchor(
          menuChildren: [
            for (final (i, x) in every)
              if (columns[i].numeric)
                CheckboxMenuButton(
                  value: p.values.contains(i),
                  closeOnActivate: dots,
                  onChanged: (on) => change((p) {
                    if (dots) {
                      p.values = [i];
                    } else {
                      p.values = on == true ? [...p.values, i] : [...p.values.where((v) => v != i)];
                    }
                    if (p.values.isNotEmpty && p.together == Together.count) p.together = Together.sum;
                  }),
                  child: Text(x),
                ),
          ],
          builder: (_, menu, _) => OutlinedButton.icon(
            icon: const Icon(Icons.arrow_drop_down, size: 18),
            label: ConstrainedBox(
              constraints: const BoxConstraints(maxWidth: 160),
              child: Text(
                p.values.isEmpty ? tr('Figures') : p.values.map((i) => columns[i].name).join(', '),
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
              ),
            ),
            onPressed: () => menu.isOpen ? menu.close() : menu.open(),
          ),
        ),
        pick(tr('Split by'), p.split, [(-1, tr('Nothing')), ...every], (v) => change((p) => p.split = v)),
        if (!dots)
          DropdownMenu<Together>(
            key: ValueKey(p.together),
            width: 160,
            label: Text(tr('Same place')),
            initialSelection: p.together,
            requestFocusOnTap: false,
            textStyle: const TextStyle(fontSize: 13),
            onSelected: (v) => change((p) => p.together = v ?? p.together),
            dropdownMenuEntries: [
              DropdownMenuEntry(value: Together.sum, label: tr('Added up')),
              DropdownMenuEntry(value: Together.mean, label: tr('Their mean')),
              DropdownMenuEntry(value: Together.count, label: tr('Counted')),
              DropdownMenuEntry(value: Together.each, label: tr('Each row alone')),
            ],
          ),
        ?after,
      ],
    );
  }
}
