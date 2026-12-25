// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

/// Everything from one field: what the menus do, the pages, the tables of
/// the page's connection, the queries kept and the connections.
library;

import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import 'menus.dart';
import 'model.dart';
import 'queries.dart';
import 'reaching.dart';
import 'results.dart' show brief;
import 'ui.dart';
import 'words.dart';

class Found {
  const Found(this.label, this.kind, this.icon, this.run, {this.detail = '', this.keys});
  final String label, kind, detail;
  final IconData icon;
  final VoidCallback run;
  final SingleActivator? keys;
}

/// How well [text] answers to [typed]; null: not at all. Its beginning
/// counts most, then the beginnings of its words, then anything in it, then
/// the letters in their order.
int? answers(String text, String typed) {
  if (typed.isEmpty) return 0;
  final (t, q) = (_plain(text), _plain(typed));
  if (t == q) return 1000;
  if (t.startsWith(q)) return 900 - t.length.clamp(0, 99);
  final words = t.split(RegExp(r'[^a-z0-9]+'));
  final wanted = q.split(RegExp(r'[^a-z0-9]+')).where((w) => w.isNotEmpty);
  if (wanted.isEmpty) return null;
  if (wanted.every((w) => words.any((x) => x.startsWith(w)))) return 700 - t.length.clamp(0, 99);
  if (wanted.every(t.contains)) return 500 - t.length.clamp(0, 99);
  // "ocu" finds "order_customers"; far apart it is a coincidence.
  final letters = q.replaceAll(RegExp('[^a-z0-9]'), '');
  if (letters.length < 2) return null;
  var (at, gaps) = (-1, 0);
  for (final l in letters.split('')) {
    final next = t.indexOf(l, at + 1);
    if (next < 0) return null;
    if (at >= 0) gaps += next - at - 1;
    at = next;
  }
  return gaps > letters.length * 3 ? null : 200 - gaps;
}

/// Without its accents: "elo" finds "Élő".
String _plain(String s) {
  const from = 'áàâäãåąéèêëęíìîïóòôöõőúùûüűçćñńßšśžźżýł';
  const to = 'aaaaaaaeeeeeiiiioooooouuuuuccnnssszzzyl';
  final out = StringBuffer();
  for (final c in s.toLowerCase().split('')) {
    final i = from.indexOf(c);
    out.write(i < 0 ? c : to[i]);
  }
  return out.toString();
}

/// All there is to find, the nearest first.
List<Found> everything(BuildContext context, AppState app) {
  final w = app.active;
  return [
    for (final c in Menus.commands(context, app))
      Found(c.label.replaceAll('…', ''), c.menu, Icons.chevron_right, c.run, keys: c.keys),
    for (final p in app.open)
      if (p != w)
        Found(
          p.title,
          tr('Page'),
          Icons.tab,
          () => app.show(p),
          detail: p.sql.text.isEmpty ? '' : brief(p.sql.text, 60),
        ),
    if (w != null)
      for (final t in w.tables)
        Found(
          t.schema.isEmpty ? t.name : '${t.schema}.${t.name}',
          tr('Table'),
          Icons.table_chart_outlined,
          // The page's own text stays: the rows are shown under it.
          () => w.running ? app.page(w, 'SELECT * FROM ${t.sql}') : w.execute('SELECT * FROM ${t.sql}'),
          detail: t.columns.take(6).map((c) => c.name).join(', '),
        ),
    if (w != null)
      for (final q in app.queries)
        Found(q.name, tr('Query'), Icons.bookmark_outline, () => openQuery(app, w, q), detail: q.tags.join(', ')),
    for (final c in app.saved)
      Found(
        c.name,
        tr('Connection'),
        Icons.dns_outlined,
        () => openPage(context, app, c.name, saved: c),
        detail: c.address,
      ),
  ];
}

/// The best [most] for [typed].
List<Found> found(List<Found> all, String typed, {int most = 60}) {
  final got = <(int, int, Found)>[];
  for (final (i, f) in all.indexed) {
    final score = [
      answers(f.label, typed),
      if (typed.length > 2) ...[
        if (answers('${f.kind} ${f.label}', typed) case final s?) s - 150,
        if (f.detail.isNotEmpty && _plain(f.detail).contains(_plain(typed))) 100,
      ],
    ].nonNulls.fold<int?>(null, (a, b) => a == null || b > a ? b : a);
    if (score != null) got.add((score, i, f));
  }
  got.sort((a, b) => a.$1 != b.$1 ? b.$1 - a.$1 : a.$2 - b.$2);
  return [for (final g in got.take(most)) g.$3];
}

Future<void> showPalette(BuildContext context, AppState app) async {
  final all = everything(context, app);
  final chosen = await showDialog<Found>(
    context: context,
    builder: (_) => Dialog(
      alignment: const Alignment(0, -0.6),
      child: SizedBox(width: 560, child: Palette(all)),
    ),
  );
  chosen?.run();
}

class Palette extends StatefulWidget {
  const Palette(this.all, {super.key});
  final List<Found> all;

  @override
  State<Palette> createState() => _PaletteState();
}

class _PaletteState extends State<Palette> {
  final _typed = TextEditingController();
  final _scroll = ScrollController();
  late List<Found> _found = found(widget.all, '');
  int _at = 0;
  double get _high => MediaQuery.textScalerOf(context).scale(44);

  @override
  void dispose() {
    _typed.dispose();
    _scroll.dispose();
    super.dispose();
  }

  void _go(int by) {
    if (_found.isEmpty) return;
    setState(() => _at = (_at + by) % _found.length);
    final (top, view) = (_at * _high, _scroll.position.viewportDimension);
    if (top < _scroll.offset) _scroll.jumpTo(top);
    if (top + _high > _scroll.offset + view) _scroll.jumpTo(top + _high - view);
  }

  void _take(int i) {
    if (i < _found.length) Navigator.pop(context, _found[i]);
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context), c = theme.colorScheme;
    return CallbackShortcuts(
      bindings: {
        const SingleActivator(LogicalKeyboardKey.arrowDown): () => _go(1),
        const SingleActivator(LogicalKeyboardKey.arrowUp): () => _go(-1),
      },
      child: Column(
        mainAxisSize: MainAxisSize.min,
        children: [
          Padding(
            padding: const EdgeInsets.all(12),
            child: TextField(
              controller: _typed,
              autofocus: true,
              decoration: InputDecoration(
                hintText: tr('A table, a query, a connection, or what to do'),
                prefixIcon: const Icon(Icons.search, size: 20),
              ),
              onChanged: (v) => setState(() {
                _found = found(widget.all, v.trim());
                _at = 0;
                if (_scroll.hasClients) _scroll.jumpTo(0);
              }),
              onSubmitted: (_) => _take(_at),
            ),
          ),
          Flexible(
            child: SizedBox(
              height: 8 * _high,
              child: _found.isEmpty
                  ? Nothing(tr('Nothing is called so.'))
                  : ListView.builder(
                      controller: _scroll,
                      itemExtent: _high,
                      itemCount: _found.length,
                      itemBuilder: (context, i) {
                        final f = _found[i];
                        return InkWell(
                          onTap: () => _take(i),
                          child: Container(
                            color: i == _at ? c.secondaryContainer : null,
                            padding: const EdgeInsets.symmetric(horizontal: 16),
                            child: Row(
                              children: [
                                Icon(f.icon, size: 18, color: c.onSurfaceVariant),
                                const SizedBox(width: 12),
                                Expanded(
                                  child: Column(
                                    mainAxisAlignment: MainAxisAlignment.center,
                                    crossAxisAlignment: CrossAxisAlignment.start,
                                    children: [
                                      Text(f.label, maxLines: 1, overflow: TextOverflow.ellipsis),
                                      if (f.detail.isNotEmpty)
                                        Text(
                                          f.detail,
                                          maxLines: 1,
                                          overflow: TextOverflow.ellipsis,
                                          style: TextStyle(fontSize: 11, color: c.onSurfaceVariant),
                                        ),
                                    ],
                                  ),
                                ),
                                const SizedBox(width: 12),
                                Text(
                                  f.keys == null ? f.kind : keysSaid(f.keys!),
                                  style: TextStyle(fontSize: 12, color: c.onSurfaceVariant),
                                ),
                              ],
                            ),
                          ),
                        );
                      },
                    ),
            ),
          ),
          const SizedBox(height: 8),
        ],
      ),
    );
  }
}

/// ⇧⌘E, or Ctrl+Shift+E.
String keysSaid(SingleActivator k) {
  final key = k.trigger.keyLabel.toUpperCase();
  return k.meta ? '${k.shift ? '⇧' : ''}⌘$key' : ['Ctrl', if (k.shift) 'Shift', key].join('+');
}
