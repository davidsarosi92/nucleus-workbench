// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

/// How a statement ran, drawn; and what the server would do about it.
library;

import 'package:material_ui/material_ui.dart';

import 'status_bar.dart';
import 'words.dart';
import 'ui.dart';

class PlanNode {
  PlanNode(this.depth, this.text);
  final int depth;
  final String text;
  final details = <String>[];
  double? expected;

  /// Of all its loops together; null when not measured.
  double? rows;
  double? ms;
  bool never = false;

  /// Without what the nodes under it took.
  double own = 0;

  /// How far the expected rows were off, when far enough to matter.
  double? get off {
    final (e, r) = (expected, rows);
    if (e == null || r == null || (e > r ? e : r) < 100) return null;
    final (a, b) = (e < 1 ? 1.0 : e, r < 1 ? 1.0 : r);
    final times = a > b ? a / b : b / a;
    return times >= 10 ? times : null;
  }
}

/// Nucleus's plans, and PostgreSQL's.
({List<PlanNode> nodes, List<String> notes}) readPlan(List<String> lines) {
  final arrows = lines.any((l) => l.contains('(cost='));
  final nodes = <PlanNode>[];
  final notes = <String>[];
  final above = <int>[]; // the indents of the nodes this one is under
  final expected = RegExp(r'\((?:cost=\S+ )?rows=(\d+)(?: width=\d+)?\)');
  final actual = RegExp(r'\(actual (?:time=[\d.]+\.\.([\d.]+) )?rows=([\d.]+) loops=(\d+)(?: time=([\d.]+) ms)?\)');
  for (final line in lines) {
    if (line.trim().isEmpty) continue;
    var text = line.trimLeft();
    final indent = line.length - text.length;
    final node = nodes.isEmpty || (arrows ? text.startsWith('->') : indent > 0);
    if (!node) {
      if (indent > 0 && notes.isEmpty) {
        nodes.last.details.add(text);
      } else {
        notes.add(text);
      }
      continue;
    }
    while (above.isNotEmpty && above.last >= indent) {
      above.removeLast();
    }
    final e = expected.firstMatch(text), a = actual.firstMatch(text);
    final never = text.contains('(never executed)');
    text = text
        .replaceFirst(RegExp(r'^->\s*'), '')
        .replaceAll(expected, '')
        .replaceAll(actual, '')
        .replaceAll('(never executed)', '')
        .trim();
    final n = PlanNode(above.length, text)..never = never;
    above.add(nodes.isEmpty ? -1 : indent);
    if (e != null) n.expected = double.parse(e[1]!);
    if (a != null) {
      final loops = double.parse(a[3]!);
      n.expected = n.expected == null ? null : n.expected! * loops;
      n.rows = double.parse(a[2]!) * (a[1] == null ? 1 : loops);
      // PostgreSQL's time is of one loop, nucleus's of all.
      n.ms = a[1] != null ? double.parse(a[1]!) * loops : double.tryParse(a[4] ?? '');
    }
    nodes.add(n);
  }
  for (final (i, n) in nodes.indexed) {
    var under = 0.0;
    for (var j = i + 1; j < nodes.length && nodes[j].depth > n.depth; j++) {
      if (nodes[j].depth == n.depth + 1) under += nodes[j].ms ?? 0;
    }
    n.own = ((n.ms ?? 0) - under).clamp(0, double.infinity);
  }
  return (nodes: nodes, notes: notes);
}

class PlanView extends StatefulWidget {
  const PlanView(this.lines, {super.key});
  final List<String> lines;

  @override
  State<PlanView> createState() => _PlanViewState();
}

class _PlanViewState extends State<PlanView> {
  bool _text = false;

  @override
  Widget build(BuildContext context) {
    final c = Theme.of(context).colorScheme;
    const mono = TextStyle(fontFamily: codeFont, fontFamilyFallback: codeFonts, fontSize: 12.5, height: 1.5);
    final (:nodes, :notes) = readPlan(widget.lines);
    final all = nodes.firstOrNull?.ms ?? 0;
    final small = TextStyle(fontSize: 11.5, color: c.onSurfaceVariant);

    Widget node(PlanNode n) {
      final share = all > 0 ? (n.own / all).clamp(0.0, 1.0) : 0.0;
      final hot = share >= 0.3;
      return Container(
        margin: EdgeInsets.only(left: n.depth * 18.0, bottom: 4),
        padding: const EdgeInsets.fromLTRB(10, 6, 10, 6),
        decoration: BoxDecoration(
          color: c.surfaceContainerLow,
          borderRadius: BorderRadius.circular(6),
          border: Border(left: BorderSide(width: 3, color: hot ? const Color(0xFFD29922) : c.outlineVariant)),
        ),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text(n.text, style: mono),
            for (final d in n.details) Text(d, style: small),
            if (n.never) Text(tr('Never run'), style: small),
            if (n.expected != null || n.rows != null)
              Padding(
                padding: const EdgeInsets.only(top: 4),
                child: Wrap(
                  spacing: 12,
                  runSpacing: 4,
                  crossAxisAlignment: WrapCrossAlignment.center,
                  children: [
                    if (n.ms != null) ...[
                      SizedBox(
                        width: 90,
                        child: LinearProgressIndicator(
                          value: share,
                          color: hot ? const Color(0xFFD29922) : c.primary,
                          backgroundColor: c.surfaceContainerHighest,
                        ),
                      ),
                      Text(tr('{0} ms · {1}%', [n.own.toStringAsFixed(2), (share * 100).round()]), style: small),
                    ],
                    if (n.rows != null) Text(tr('{0} rows', [count(n.rows!.round())]), style: small),
                    if (n.expected != null && (n.rows == null || n.off != null))
                      Text(tr('{0} expected', [count(n.expected!.round())]), style: small),
                    if (n.off case final off?)
                      Tooltip(
                        message: tr('The planner knew too little of the data. ANALYZE the tables to tell it more.'),
                        child: Container(
                          padding: const EdgeInsets.symmetric(horizontal: 6, vertical: 1),
                          decoration: BoxDecoration(color: c.errorContainer, borderRadius: BorderRadius.circular(4)),
                          child: Text(
                            tr('estimate {0}× off', [off.round()]),
                            style: TextStyle(fontSize: 11.5, color: c.onErrorContainer),
                          ),
                        ),
                      ),
                  ],
                ),
              ),
          ],
        ),
      );
    }

    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Align(
          alignment: Alignment.centerRight,
          child: TextButton(
            onPressed: () => setState(() => _text = !_text),
            child: Text(_text ? tr('Drawn') : tr('As text')),
          ),
        ),
        Expanded(
          child: SelectionArea(
            child: SingleChildScrollView(
              padding: const EdgeInsets.fromLTRB(12, 0, 12, 12),
              child: _text
                  ? SingleChildScrollView(
                      scrollDirection: Axis.horizontal,
                      child: Text(widget.lines.join('\n'), style: mono),
                    )
                  : Column(
                      crossAxisAlignment: CrossAxisAlignment.stretch,
                      children: [
                        for (final n in nodes) node(n),
                        for (final n in notes)
                          Padding(
                            padding: const EdgeInsets.only(top: 2),
                            child: Text(n, style: small),
                          ),
                      ],
                    ),
            ),
          ),
        ),
      ],
    );
  }
}

/// What the server found in a query, and how each may be helped.
class FindingsView extends StatelessWidget {
  const FindingsView(this.rows, {super.key, required this.onUse});

  /// Rule, place, finding, fix.
  final List<List<String>> rows;
  final void Function(String sql) onUse;

  @override
  Widget build(BuildContext context) {
    final t = Theme.of(context);
    if (rows.isEmpty) return Nothing(tr('Nothing to improve was found.'));
    return ListView(
      padding: const EdgeInsets.all(12),
      children: [
        for (final [rule, place, finding, fix] in rows)
          Card(
            child: Padding(
              padding: const EdgeInsets.all(12),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(rule.replaceAll('_', ' '), style: t.textTheme.titleSmall),
                  Text(place, style: TextStyle(color: t.colorScheme.onSurfaceVariant)),
                  Padding(padding: const EdgeInsets.symmetric(vertical: 6), child: SelectableText(finding)),
                  if (fix.isNotEmpty)
                    Wrap(
                      spacing: 8,
                      crossAxisAlignment: WrapCrossAlignment.center,
                      children: [
                        SelectableText(
                          fix,
                          style: const TextStyle(fontFamily: codeFont, fontFamilyFallback: codeFonts, fontSize: 12.5),
                        ),
                        if (RegExp(r'^(CREATE|ALTER|DROP|ANALYZE)\b').hasMatch(fix))
                          TextButton(onPressed: () => onUse(fix), child: Text(tr('Put in the editor'))),
                      ],
                    ),
                ],
              ),
            ),
          ),
      ],
    );
  }
}
