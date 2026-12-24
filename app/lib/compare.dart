// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

/// Two schemas side by side, and one made like the other.
library;

import 'dart:async';

import 'package:material_ui/material_ui.dart';

import 'core.dart';
import 'design.dart';
import 'model.dart';
import 'words.dart';

class ComparePage extends StatefulWidget {
  const ComparePage(this.app, this.w, {super.key, this.like, this.plan});
  final AppState app;

  /// The one to be changed.
  final Workspace w;

  /// A diagram it is to be made like, instead of another schema.
  final List<Json>? plan;

  /// Looks a plan over beside a database and makes it so; which one was
  /// changed, if any.
  static Future<Workspace?> apply(BuildContext context, AppState app, Workspace w, List<Json> plan) =>
      Navigator.of(context).push(MaterialPageRoute<Workspace>(builder: (_) => ComparePage(app, w, plan: plan)));

  /// The one it is to be like, if that is known.
  final Workspace? like;

  static Future<void> show(BuildContext context, AppState app, Workspace w, {Workspace? like}) =>
      Navigator.of(context).push(MaterialPageRoute<void>(builder: (_) => ComparePage(app, w, like: like)));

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
  late Place? from =
      places.where((p) => p.w == widget.like && p.schema == widget.like?.schema).firstOrNull ??
      places.where((p) => p != to).firstOrNull;

  bool busy = false;
  String? error;
  List<Json>? _from, _to;
  Json? found;

  /// Those to be made alike.
  Set<String> chosen = {};

  @override
  void initState() {
    super.initState();
    if (widget.plan != null) unawaited(compare());
  }

  Future<List<Json>> _designs(Place p) async =>
      (await Core.slow({'op': 'design', 'conn': p.w.conn, 'schema': p.schema}) as List).cast<Json>();

  Future<void> compare() async {
    setState(() {
      busy = true;
      error = found = null;
    });
    try {
      final plan = widget.plan;
      final both = await Future.wait([if (plan == null) _designs(from!), _designs(to)]);
      _from = plan ?? both.first;
      _to = both.last;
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
    final r = await Core.slow({
      'op': 'compare',
      'plan': widget.plan != null,
      'conn': to.w.conn,
      'from': _from,
      'to': _to,
      'only': ?only?.toList(),
    });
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
        title: Text(tr('Change {0}?', [_name(to)])),
        content: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          mainAxisSize: MainAxisSize.min,
          children: [
            Text(tr('{0} statements are run on it.', [statements.length])),
            if (to.w.mark == 'production')
              Text(tr('This is a production database.'), style: TextStyle(color: Theme.of(context).colorScheme.error)),
            for (final s in warnings) Padding(padding: const EdgeInsets.only(top: 8), child: Text('• $s')),
          ],
        ),
        actions: [
          TextButton(onPressed: () => Navigator.pop(context), child: Text(tr('Cancel'))),
          FilledButton(onPressed: () => Navigator.pop(context, true), child: Text(tr('Change it'))),
        ],
      ),
    );
    if (yes != true || !mounted) return;
    setState(() => busy = true);
    final made = await applyDesign(
      context,
      widget.app,
      to.w,
      {'op': 'compare_apply', 'schema': to.schema, 'to': _to, 'statements': statements},
      sql: sql,
      done: tr('{0} is changed.', [_name(to)]),
    );
    if (!mounted) return;
    if (made && widget.plan != null) return Navigator.pop(context, to.w);
    await compare();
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
      'new' => (tr('is made'), Colors.green.shade700),
      'gone' when widget.plan != null && !chosen.contains(name) => (tr('is not on the diagram and stays'), c.outline),
      'gone' => (tr('is dropped with its rows'), c.error),
      _ => (tr('is changed'), c.primary),
    };
    return CheckboxListTile(
      dense: true,
      controlAffinity: ListTileControlAffinity.leading,
      value: chosen.contains(name) && t['problem'] == '',
      onChanged: busy || t['problem'] != '' ? null : (on) => choose(name, on!),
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
      subtitle: (t['what'] as List).isEmpty && t['problem'] == ''
          ? null
          : Text.rich(
              TextSpan(
                text: (t['what'] as List).join('\n'),
                children: [
                  if (t['problem'] case final String why when why != '')
                    TextSpan(
                      text: tr('{0}It cannot be made so: {1}.', [(t['what'] as List).isEmpty ? '' : '\n', why]),
                      style: TextStyle(color: c.error),
                    ),
                ],
              ),
            ),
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
      appBar: AppBar(title: Text(widget.plan == null ? tr('Compare schemas') : tr('Apply the diagram'))),
      body: SafeArea(
        child: places.length < 2 && widget.plan == null
            ? Center(
                child: Padding(
                  padding: EdgeInsets.all(24),
                  child: Text(
                    tr('Open the other database too: one of the same kind can be compared with this.'),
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
                      _pick(widget.plan == null ? tr('Make this') : tr('Make it in'), to, (p) => to = p),
                      if (widget.plan == null) _pick(tr('like this'), from, (p) => from = p),
                      FilledButton(
                        onPressed: busy || widget.plan == null && (from == null || from == to) ? null : compare,
                        child: Text(tr('Compare')),
                      ),
                      Text(tr('Tables only, not their rows.'), style: TextStyle(color: c.outline, fontSize: 12)),
                    ],
                  ),
                  const SizedBox(height: 12),
                  if (busy) const LinearProgressIndicator(),
                  if (error case final e?) SelectableText(e, style: TextStyle(color: c.error)),
                  if (found != null) ...[
                    Text(
                      other.isEmpty
                          ? tr('They are alike: {0} tables.', [all.length])
                          : tr('{0} of {1} tables are different.', [other.length, all.length]),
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
                            child: Text(tr('Change {0}…', [_name(to)])),
                          ),
                          if (widget.plan == null)
                            OutlinedButton(
                              onPressed: () {
                                widget.app.page(to.w, sql, schema: to.schema);
                                Navigator.pop(context);
                              },
                              child: Text(tr('Open as SQL')),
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
