// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

/// Two schemas side by side, and one made like the other.
library;

import 'package:material_ui/material_ui.dart';

import 'core.dart';
import 'design.dart';
import 'model.dart';

class ComparePage extends StatefulWidget {
  const ComparePage(this.app, this.w, {super.key});
  final AppState app;

  /// The one to be changed.
  final Workspace w;

  static Future<void> show(BuildContext context, AppState app, Workspace w) =>
      Navigator.of(context).push(MaterialPageRoute<void>(builder: (_) => ComparePage(app, w)));

  @override
  State<ComparePage> createState() => ComparePageState();
}

/// A schema of an open connection.
typedef Place = ({Workspace w, String schema});

class ComparePageState extends State<ComparePage> {
  late final List<Place> places = [
    for (final w in {widget.w, ...widget.app.open})
      if (w.design != null && w.design!['kind'] == widget.w.design!['kind'])
        if (w == widget.w || !w.sameDatabase(widget.w))
          for (final s in w.schemas.isEmpty ? [w.schema] : w.schemas) (w: w, schema: s),
  ];
  late Place to = places.firstWhere((p) => p.w == widget.w && p.schema == widget.w.schema, orElse: () => places.first);
  late Place? from = places.where((p) => p != to).firstOrNull;

  bool busy = false;
  String? error;
  List<Json>? _from, _to;
  Json? found;

  /// Those to be made alike.
  Set<String> chosen = {};

  Future<List<Json>> _designs(Place p) async =>
      (await Core.slow({'op': 'design', 'conn': p.w.conn, 'schema': p.schema}) as List).cast<Json>();

  Future<void> compare() async {
    setState(() {
      busy = true;
      error = found = null;
    });
    try {
      final both = await Future.wait([_designs(from!), _designs(to)]);
      _from = both[0];
      _to = both[1];
      await _look(null);
      chosen = {
        for (final t in found!['tables'] as List)
          // What would lose a whole table is chosen by hand.
          if (t['state'] != 'same' && t['state'] != 'gone') t['name'] as String,
      };
      await _look(chosen);
    } on CoreError catch (e) {
      error = e.message;
    }
    if (mounted) setState(() => busy = false);
  }

  Future<void> _look(Set<String>? only) async {
    final r = await Core.slow({'op': 'compare', 'conn': to.w.conn, 'from': _from, 'to': _to, 'only': ?only?.toList()});
    found = r as Json;
  }

  Future<void> choose(String name, bool on) async {
    on ? chosen.add(name) : chosen.remove(name);
    setState(() {});
    try {
      await _look(chosen);
      error = null;
    } on CoreError catch (e) {
      error = e.message;
    }
    if (mounted) setState(() {});
  }

  List<String> get statements => ((found?['script'] as Json?)?['statements'] as List? ?? const []).cast();
  List<String> get warnings => ((found?['script'] as Json?)?['warnings'] as List? ?? const []).cast();
  String get sql => statements.isEmpty ? '' : '${statements.join(';\n\n')};\n';

  Future<void> apply() async {
    final yes = await showDialog<bool>(
      context: context,
      builder: (context) => AlertDialog(
        scrollable: true,
        title: Text('Change ${_name(to)}?'),
        content: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          mainAxisSize: MainAxisSize.min,
          children: [
            Text('${statements.length} statements are run on it.'),
            if (to.w.mark == 'production')
              Text('This is a production database.', style: TextStyle(color: Theme.of(context).colorScheme.error)),
            for (final s in warnings) Padding(padding: const EdgeInsets.only(top: 8), child: Text('• $s')),
          ],
        ),
        actions: [
          TextButton(onPressed: () => Navigator.pop(context), child: const Text('Cancel')),
          FilledButton(onPressed: () => Navigator.pop(context, true), child: const Text('Change it')),
        ],
      ),
    );
    if (yes != true || !mounted) return;
    setState(() => busy = true);
    await applyDesign(
      context,
      widget.app,
      to.w,
      {'op': 'compare_apply', 'schema': to.schema, 'to': _to, 'statements': statements},
      sql: sql,
      done: '${_name(to)} is changed.',
    );
    if (mounted) await compare();
  }

  static String _name(Place p) => p.schema.isEmpty || p.w.schemas.length < 2 ? p.w.title : '${p.w.title} · ${p.schema}';

  Widget _pick(String label, Place? value, void Function(Place) set) => ConstrainedBox(
    constraints: const BoxConstraints(maxWidth: 340),
    child: DropdownButtonFormField<Place>(
      key: ValueKey((label, value)),
      initialValue: value,
      isExpanded: true,
      decoration: InputDecoration(labelText: label, isDense: true, border: const OutlineInputBorder()),
      items: [
        for (final p in places)
          DropdownMenuItem(
            value: p,
            child: Text(_name(p), overflow: TextOverflow.ellipsis),
          ),
      ],
      onChanged: busy
          ? null
          : (p) => setState(() {
              set(p!);
              found = null;
            }),
    ),
  );

  Widget _table(Json t, ColorScheme c) {
    final name = t['name'] as String;
    final (word, colour) = switch (t['state']) {
      'new' => ('is made', Colors.green.shade700),
      'gone' => ('is dropped with its rows', c.error),
      _ => ('is changed', c.primary),
    };
    return CheckboxListTile(
      dense: true,
      controlAffinity: ListTileControlAffinity.leading,
      value: chosen.contains(name),
      onChanged: busy ? null : (on) => choose(name, on!),
      title: Text.rich(
        TextSpan(
          text: '$name ',
          children: [
            TextSpan(
              text: word,
              style: TextStyle(color: colour),
            ),
          ],
        ),
      ),
      subtitle: (t['what'] as List).isEmpty ? null : Text((t['what'] as List).join('\n')),
    );
  }

  @override
  Widget build(BuildContext context) {
    final c = Theme.of(context).colorScheme;
    final all = ((found?['tables'] as List?) ?? const []).cast<Json>();
    final other = [
      for (final t in all)
        if (t['state'] != 'same') t,
    ];
    return Scaffold(
      appBar: AppBar(title: const Text('Compare schemas')),
      body: SafeArea(
        child: places.length < 2
            ? const Center(
                child: Padding(
                  padding: EdgeInsets.all(24),
                  child: Text(
                    'Open the other database too: one of the same kind can be compared with this.',
                    textAlign: TextAlign.center,
                  ),
                ),
              )
            : ListView(
                padding: const EdgeInsets.all(16),
                children: [
                  Wrap(
                    spacing: 12,
                    runSpacing: 12,
                    crossAxisAlignment: WrapCrossAlignment.center,
                    children: [
                      _pick('Make this', to, (p) => to = p),
                      _pick('like this', from, (p) => from = p),
                      FilledButton(
                        onPressed: busy || from == null || from == to ? null : compare,
                        child: const Text('Compare'),
                      ),
                      Text('Tables only, not their rows.', style: TextStyle(color: c.outline, fontSize: 12)),
                    ],
                  ),
                  const SizedBox(height: 12),
                  if (busy) const LinearProgressIndicator(),
                  if (error case final e?) SelectableText(e, style: TextStyle(color: c.error)),
                  if (found != null) ...[
                    Text(
                      other.isEmpty
                          ? 'They are alike: ${all.length} tables.'
                          : '${other.length} of ${all.length} tables are different.',
                      style: Theme.of(context).textTheme.titleMedium,
                    ),
                    for (final t in other) _table(t, c),
                    for (final s in warnings) Padding(padding: const EdgeInsets.only(top: 6), child: Text('• $s')),
                    if (sql.isNotEmpty) ...[
                      const SizedBox(height: 12),
                      Wrap(
                        spacing: 8,
                        runSpacing: 8,
                        children: [
                          FilledButton(
                            onPressed: busy || to.w.readOnly ? null : apply,
                            child: Text('Change ${_name(to)}…'),
                          ),
                          OutlinedButton(
                            onPressed: () {
                              widget.app.page(to.w, sql, schema: to.schema);
                              Navigator.pop(context);
                            },
                            child: const Text('Open as SQL'),
                          ),
                        ],
                      ),
                      const SizedBox(height: 8),
                      SqlView(to.w.conn, sql),
                    ],
                  ],
                ],
              ),
      ),
    );
  }
}
