// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

/// Two schemas side by side, and one made like the other.
library;

import 'dart:async';

import 'package:material_ui/material_ui.dart';

import 'core.dart';
import 'design.dart';
import 'export.dart' show hasFiles;
import 'migrations.dart';
import 'model.dart';
import 'words.dart';
import 'ui.dart';

class ComparePage extends StatefulWidget {
  const ComparePage(this.app, this.w, {super.key, this.like, this.plan});
  final AppState app;

  /// The one to be changed.
  final Workspace w;

  /// A diagram it is to be made like, instead of another schema.
  final Json? plan;

  /// Looks a plan over beside a database and makes it so; which one was
  /// changed, if any.
  static Future<Workspace?> apply(BuildContext context, AppState app, Workspace w, Json plan) =>
      Navigator.of(context).push(MaterialPageRoute<Workspace>(builder: (_) => ComparePage(app, w, plan: plan)));

  /// The one it is to be like, if that is known.
  final Workspace? like;

  static Future<void> show(BuildContext context, AppState app, Workspace w, {Workspace? like}) async {
    await app.wakeAll();
    if (!context.mounted) return;
    await Navigator.of(context).push(MaterialPageRoute<void>(builder: (_) => ComparePage(app, w, like: like)));
  }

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

  /// What the database has of the plan's schemas.
  Json? _there;
  List<String> get _schemas => (widget.plan!['schemas'] as List).cast();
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
      if (plan == null) {
        final both = await Future.wait([_designs(from!), _designs(to)]);
        _from = both.first;
        _to = both.last;
      } else {
        final r = await Core.slow({'op': 'drawing', 'conn': to.w.conn, 'schema': to.schema, 'schemas': _schemas});
        _there = r as Json;
      }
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
      'conn': to.w.conn,
      'only': ?only?.toList(),
      if (widget.plan == null) ...{
        'op': 'compare',
        'from': _from,
        'to': _to,
      } else ...{
        'op': 'drawing_compare',
        'plan': widget.plan,
        'there': _there,
        'home': _schemas.isEmpty ? '' : to.schema,
      },
    });
    found = r as Json;
  }

  /// The statements that undo what is chosen.
  Future<String> _back() async {
    final r = await Core.slow({
      'op': 'compare',
      'plan': false,
      'conn': to.w.conn,
      'from': _to,
      'to': _from,
      'only': chosen.toList(),
    }) as Json;
    final all = ((r['script'] as Json)['statements'] as List).cast<String>();
    return all.isEmpty ? '' : '${all.join(';\n\n')};';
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
          cancelButton(context),
          MainButton(tr('Apply'), () => Navigator.pop(context, true), loses: losesRows(statements)),
        ],
      ),
    );
    if (yes != true || !mounted) return;
    setState(() => busy = true);
    final made = await applyDesign(
      context,
      widget.app,
      to.w,
      {
        'schema': to.schema,
        'statements': statements,
        if (widget.plan == null) ...{
          'op': 'compare_apply',
          'to': _to,
        } else ...{
          'op': 'drawing_apply',
          'to': _there,
          'schemas': _schemas,
        },
      },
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
      decoration: InputDecoration(labelText: label),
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
      'gone' when t['view'] == true => (tr('is dropped'), c.error),
      'gone' => (tr('is dropped with its rows'), c.error),
      _ => (tr('is changed'), c.primary),
    };
    return CheckboxListTile(
      dense: true,
      controlAffinity: ListTileControlAffinity.leading,
      value: chosen.contains(name) && t['problem'] == '',
      onChanged: busy || t['problem'] != '' ? null : (on) => choose(name, on!),
      secondary: t['view'] == true ? const Icon(Icons.visibility_outlined, size: 18) : null,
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
      bottomNavigationBar: sql.isEmpty
          ? null
          : PageBar(
              children: [
                if (widget.plan == null)
                  OtherButton(tr('Open as SQL'), () {
                    widget.app.page(to.w, sql, schema: to.schema);
                    Navigator.pop(context);
                  }),
                if (hasFiles)
                  OtherButton(
                    tr('Save as a migration…'),
                    busy ? null : () => saveMigration(context, to.w, sql, down: widget.plan == null ? _back : null),
                  ),
                MainButton(tr('Apply…'), busy || to.w.readOnly ? null : apply),
              ],
            ),
      body: SafeArea(
        child: places.length < 2 && widget.plan == null
            ? Nothing(tr('Open the other database too: one of the same kind can be compared with this.'))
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
                      FilledButton.tonal(
                        onPressed: busy || widget.plan == null && (from == null || from == to) ? null : compare,
                        child: Text(tr('Compare')),
                      ),
                      Text(tr('Tables only, not their rows.'), style: TextStyle(color: c.outline, fontSize: 12)),
                    ],
                  ),
                  const SizedBox(height: 12),
                  if (busy) const LinearProgressIndicator(),
                  if (error case final e?) Wrong(e),
                  if (found != null) ...[
                    Text(
                      other.isEmpty
                          ? tr('They are alike: {0} tables.', [all.length])
                          : tr('{0} of {1} tables are different.', [other.length, all.length]),
                      style: Theme.of(context).textTheme.titleMedium,
                    ),
                    for (final t in other) _table(t, c),
                    for (final s in warnings) Padding(padding: const EdgeInsets.only(top: 6), child: Text('• $s')),
                    if (sql.isNotEmpty) ...[const SizedBox(height: 12), SqlView(to.w.conn, sql)],
                  ],
                ],
              ),
      ),
    );
  }
}
