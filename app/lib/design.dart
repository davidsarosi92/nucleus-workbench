// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

/// Tables made and changed by hand: columns, keys, indexes, relations and
/// checks. What would be run is in sight all the time, and nothing is run
/// before it is asked for.
library;

import 'dart:async';
import 'dart:convert';

import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import 'core.dart';
import 'model.dart';
import 'types.dart';
import 'words.dart';
import 'ui.dart';

typedef Json = Map<String, dynamic>;

/// The schema's tables as they are made. In a session of its own.
Future<List<Json>> readDesign(Workspace w) async =>
    (await Core.slow({'op': 'design', 'conn': w.conn, 'schema': w.schema}) as List).cast<Json>();

/// A column being edited; what refers to it does so by this, so that its
/// name can change freely.
class DraftColumn {
  DraftColumn(this.json);
  final Json json;
  String get name => json['name'] as String;
  bool get isNew => json['was'] == null;
}

/// What happens to a row when the one it refers to goes or changes.
String ruleText(String a) => switch (a) {
  'no action' => tr('Refuse (no action)'),
  'restrict' => tr('Refuse at once (restrict)'),
  'cascade' => tr('Follow it (cascade)'),
  'set null' => tr('Set NULL'),
  _ => tr('Set the default'),
};

/// When a relation is looked at, by what the core calls it.
Map<String, String> lateTexts() => {
  '': tr('At once'),
  'deferrable': tr('At once, or later if asked (deferrable)'),
  'deferred': tr('When the transaction ends (deferred)'),
};

/// The usual is not written down: a relation read from the database has it
/// so too, and is the same.
void setLate(Json k, String late) => late.isEmpty ? k.remove('late') : k['late'] = late;

void setUnchecked(Json k, bool on) => on ? k['unchecked'] = true : k.remove('unchecked');

/// Something named that stands on columns: an index or a foreign key. Its
/// columns are [DraftColumn]s, or texts where they are expressions.
class DraftPart {
  DraftPart(this.json, this.columns, {this.toColumns = const []});
  final Json json;
  final List<Object> columns;

  /// Of a foreign key: names there, or this table's own columns.
  List<Object?> toColumns;
}

/// A table being designed.
class Draft {
  Draft.create()
    : before = null,
      name = '',
      comment = '',
      columns = [
        DraftColumn({'was': null, 'name': 'id', 'type_name': '', 'nullable': false}),
      ] {
    key.add(columns.first);
  }

  Draft.of(Json t)
    : before = t,
      name = t['name'] as String,
      comment = t['comment'] as String,
      columns = [
        for (final c in t['columns'] as List) DraftColumn({...c as Json}),
      ] {
    List<Object> own(Object? names) => [
      for (final n in names! as List) columns.where((c) => c.name == n).firstOrNull ?? n as String,
    ];
    key = own(t['key']);
    indexes = [
      for (final i in t['indexes'] as List) DraftPart({...i as Json}, own(i['columns'])),
    ];
    checks = [
      for (final c in t['checks'] as List) {...c as Json},
    ];
    foreign = [
      for (final k in t['foreign_keys'] as List)
        DraftPart(
          {...k as Json, 'self': k['to'] == name && k['to_schema'] == ''},
          own(k['columns']),
          toColumns: k['to'] == name && k['to_schema'] == '' ? own(k['to_columns']) : [...k['to_columns'] as List],
        ),
    ];
  }

  /// As it is in the database; null: it is not there yet.
  final Json? before;
  String name;
  String comment;
  final List<DraftColumn> columns;
  List<Object> key = [];
  List<DraftPart> indexes = [];
  List<Json> checks = [];
  List<DraftPart> foreign = [];

  static List<String> _names(List<Object?> of) => [
    for (final c in of) c is DraftColumn ? c.name : (c as String?) ?? '',
  ];

  Json get after => {
    'was': before?['was'],
    'name': name.trim(),
    'comment': comment,
    'columns': [
      for (final c in columns) {...c.json, 'name': c.name.trim()},
    ],
    'key_name': before?['key_name'] ?? '',
    'key': _names(key),
    'indexes': [
      for (final i in indexes) {...i.json, 'columns': _names(i.columns)},
    ],
    'checks': checks,
    'foreign_keys': [
      for (final k in foreign)
        {
          ...k.json,
          'to': k.json['self'] == true ? name.trim() : k.json['to'],
          'columns': _names(k.columns),
          'to_columns': _names(k.toColumns),
        },
    ],
  };

  void drop(DraftColumn c) {
    columns.remove(c);
    key.remove(c);
    // What stood on it goes with it.
    indexes.removeWhere((i) => i.columns.contains(c));
    foreign.removeWhere((k) => k.columns.contains(c) || k.toColumns.contains(c));
  }
}

/// Runs a change and says how it went; whether all of it is done.
Future<bool> applyDesign(
  BuildContext context,
  AppState app,
  Workspace w,
  Map<String, Object?> request, {
  required String sql,
  required String done,
}) async {
  final from = DateTime.now();
  String? why;
  try {
    final r = await Core.slow({'conn': w.conn, 'schema': w.schema, ...request}) as Json;
    if (r['error'] case final Json e) {
      final n = r['done'] as int;
      why = '${e['message']}\n\n${r['at'] == null ? '' : tr('In: {0}\n\n', [r['at']])}';
      why += n == 0 ? tr('Nothing was changed.') : tr('{0} of {1} statements took effect before it.', [n, r['of']]);
    }
  } on CoreError catch (e) {
    why = tr('{0}\n\nNothing was changed.', [e.message]);
  }
  app.record(
    LogEntry(
      at: from,
      connection: w.title,
      outcome: why == null ? 'done' : 'failed',
      sql: sql,
      message: why ?? '',
      ms: DateTime.now().difference(from).inMilliseconds,
    ),
  );
  w.reconnect();
  if (!context.mounted) return why == null;
  if (why == null) {
    say(context, done);
    return true;
  }
  await showDialog<void>(
    context: context,
    builder: (context) => AlertDialog(
      scrollable: true,
      title: Text(tr('It could not be done')),
      content: SelectableText(why!),
      actions: [closeButton(context)],
    ),
  );
  return false;
}

/// Asks, showing what would be run, then drops the table.
Future<void> dropTable(BuildContext context, AppState app, Workspace w, String name) async {
  try {
    final all = await readDesign(w);
    final t = all.where((t) => t['name'] == name).firstOrNull;
    if (t == null) throw CoreError(tr('{0} is no table of its own: it cannot be dropped here.', [name]));
    final script =
        await Core.slow({'op': 'design_script', 'conn': w.conn, 'all': all, 'before': t, 'after': null}) as Json;
    if (!context.mounted) return;
    final sql = '${(script['statements'] as List).join(';\n')};';
    final yes = await showDialog<bool>(
      context: context,
      builder: (context) => AlertDialog(
        scrollable: true,
        title: Text(tr('Drop {0}?', [name])),
        content: SizedBox(
          width: 460,
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            mainAxisSize: MainAxisSize.min,
            children: [
              for (final s in script['warnings'] as List) Text('• $s'),
              const SizedBox(height: 12),
              SqlView(w.conn, sql),
            ],
          ),
        ),
        actions: [cancelButton(context), MainButton(tr('Drop'), () => Navigator.pop(context, true), loses: true)],
      ),
    );
    if (yes != true || !context.mounted) return;
    await applyDesign(
      context,
      app,
      w,
      {'op': 'design_apply', 'before': t, 'after': null},
      sql: sql,
      done: tr('{0} is dropped.', [name]),
    );
  } on CoreError catch (e) {
    if (context.mounted) fail(context, e.message);
  }
}

/// A new schema or database, by its name.
Future<void> createPlace(BuildContext context, AppState app, Workspace w, String what) async {
  final field = TextEditingController();
  final name = await showDialog<String>(
    context: context,
    builder: (context) => AlertDialog(
      scrollable: true,
      title: Text(tr('New {0}', [what])),
      content: TextField(
        controller: field,
        autofocus: true,
        autocorrect: false,
        decoration: InputDecoration(labelText: tr('Name')),
        onSubmitted: (s) => Navigator.pop(context, s),
      ),
      actions: [cancelButton(context), MainButton(tr('Create'), () => Navigator.pop(context, field.text))],
    ),
  );
  if (name == null || name.trim().isEmpty || !context.mounted) return;
  await applyDesign(
    context,
    app,
    w,
    {'op': 'create', 'what': what, 'name': name},
    sql: 'CREATE ${what.toUpperCase()} ${name.trim()}',
    done: tr('{0} is there.', [name.trim()]),
  );
}

class DesignPage extends StatefulWidget {
  const DesignPage(this.app, this.w, {super.key, this.table}) : draft = null, others = null;
  const DesignPage._(this.app, this.w, this.draft, this.others) : table = null;
  final AppState app;
  final Workspace w;

  /// Null: a new one.
  final String? table;

  /// Of a plan: only changed in it, among these others.
  final Draft? draft;
  final List<Json>? others;

  /// Changes a table of a plan; true when it is to be taken.
  static Future<bool?> plan(BuildContext context, AppState app, Workspace w, Draft draft, List<Json> others) =>
      Navigator.of(context).push(MaterialPageRoute<bool>(builder: (_) => DesignPage._(app, w, draft, others)));

  static Future<void> show(BuildContext context, AppState app, Workspace w, {String? table}) =>
      Navigator.of(context).push(MaterialPageRoute<void>(builder: (_) => DesignPage(app, w, table: table)));

  @override
  State<DesignPage> createState() => DesignPageState();
}

class DesignPageState extends State<DesignPage> {
  List<Json>? _all;
  Draft? draft;
  String? _trouble;
  List<String> statements = [];
  List<String> _warnings = [];

  /// Why there are no statements.
  String? problem;
  Timer? _soon;
  int _asked = 0;
  bool _busy = false;
  late final Json _rules = widget.w.design!;
  late final types = KnownTypes((_rules['types'] as List).cast());

  @override
  void initState() {
    super.initState();
    widget.app.guards.add(_may);
    _load();
    unawaited(types.load(widget.w));
  }

  @override
  void dispose() {
    widget.app.guards.remove(_may);
    types.dispose();
    _soon?.cancel();
    super.dispose();
  }

  bool get _planned => widget.draft != null;
  late final String _first = jsonEncode(widget.draft?.after);

  Future<void> _load() async {
    if (widget.draft case final d?) {
      _all = widget.others;
      draft = d;
      _first;
      return _changed();
    }
    try {
      final all = await readDesign(widget.w);
      final t = all.where((t) => t['name'] == widget.table).firstOrNull;
      if (widget.table != null && t == null) {
        throw CoreError(tr('{0} is no table that can be changed here.', [widget.table]));
      }
      final d = t == null ? Draft.create() : Draft.of(t);
      if (t == null) d.columns.first.json['type_name'] = (_rules['types'] as List).first;
      if (!mounted) return;
      setState(() {
        _all = all;
        draft = d;
      });
      _changed();
    } on CoreError catch (e) {
      if (mounted) setState(() => _trouble = e.message);
    }
  }

  /// Something was edited: what would be run is worked out anew.
  void _changed([VoidCallback? f]) {
    setState(f ?? () {});
    _soon?.cancel();
    _soon = Timer(const Duration(milliseconds: 120), () async {
      final n = ++_asked;
      var (s, warnings, why) = (<String>[], <String>[], null as String?);
      try {
        final r = await Core.slow({
          'op': 'design_script',
          'conn': widget.w.conn,
          'all': const <Object>[],
          'before': _planned ? null : draft!.before,
          'after': draft!.after,
        }) as Json;
        s = (r['statements'] as List).cast();
        warnings = (r['warnings'] as List).cast();
      } on CoreError catch (e) {
        why = e.message;
      }
      if (!mounted || n != _asked) return;
      setState(() {
        statements = s;
        _warnings = warnings;
        problem = why;
      });
    });
  }

  String get _sql => statements.isEmpty ? '' : '${statements.join(';\n')};';

  Future<void> _apply() async {
    setState(() => _busy = true);
    final d = draft!;
    final ok = await applyDesign(
      context,
      widget.app,
      widget.w,
      {'op': 'design_apply', 'before': d.before, 'after': d.after},
      sql: _sql,
      done: d.before == null ? tr('{0} is made.', [d.name]) : tr('{0} is changed.', [d.name]),
    );
    if (!mounted) return;
    setState(() => _busy = false);
    if (ok) Navigator.pop(context);
  }

  /// Whether the page may go: nothing was changed, or it is not wanted.
  Future<bool> _may() async {
    while (_busy) {
      await Future<void>.delayed(const Duration(milliseconds: 50));
    }
    if (!mounted) return true;
    if (_planned
        ? jsonEncode(draft!.after) != _first
        : statements.isNotEmpty && draft?.before != null ||
              (draft?.name.isNotEmpty ?? false) && draft!.before == null) {
      final yes = await showDialog<bool>(
        context: context,
        builder: (context) => AlertDialog(
          title: Text(tr('Leave without the changes?')),
          actions: [cancelButton(context), MainButton(tr('Discard'), () => Navigator.pop(context, true), loses: true)],
        ),
      );
      if (yes != true) return false;
    }
    return true;
  }

  Future<void> _leave() async {
    if (await _may() && mounted) Navigator.pop(context);
  }

  // ------------------------------------------------------------- the parts

  Widget _text(
    Object of,
    String label,
    String value,
    void Function(String) set, {
    double? width,
    String? hint,
    bool on = true,
  }) => SizedBox(
    width: width,
    child: TextFormField(
      key: ValueKey((of, label)),
      initialValue: value,
      enabled: on,
      autocorrect: false,
      enableSuggestions: false,
      style: const TextStyle(fontSize: 14),
      decoration: InputDecoration(labelText: label, hintText: hint),
      onChanged: (s) => _changed(() => set(s)),
    ),
  );

  Widget _choice<T>(String label, T? value, Map<T, String> all, void Function(T) set, {double? width}) => SizedBox(
    width: width,
    child: DropdownButtonFormField<T>(
      key: ValueKey((label, value, all.length)),
      initialValue: all.containsKey(value) ? value : null,
      isExpanded: true,
      decoration: InputDecoration(labelText: label),
      style: TextStyle(fontSize: 14, color: Theme.of(context).colorScheme.onSurface),
      items: [
        for (final e in all.entries)
          DropdownMenuItem(
            value: e.key,
            child: Text(e.value, overflow: TextOverflow.ellipsis),
          ),
      ],
      onChanged: (v) => v == null ? null : _changed(() => set(v)),
    ),
  );

  Widget _tick(String label, bool value, void Function(bool)? set, {String? why}) {
    final chip = FilterChip(
      label: Text(label, style: const TextStyle(fontSize: 13)),
      selected: value,
      onSelected: set == null ? null : (v) => _changed(() => set(v)),
    );
    return why == null ? chip : Tooltip(message: why, child: chip);
  }

  Widget _type(DraftColumn c) => SizedBox(
    width: 180,
    child: Autocomplete<TypeOption>(
      key: ValueKey((c, 'type')),
      initialValue: TextEditingValue(text: c.json['type_name'] as String),
      displayStringForOption: (t) => t.name,
      optionsBuilder: (v) => types.like(v.text),
      onSelected: (t) => _changed(() => c.json['type_name'] = t.name),
      optionsViewBuilder: (context, choose, options) {
        final all = options.toList();
        return Align(
          alignment: Alignment.topLeft,
          child: Material(
            elevation: 6,
            borderRadius: BorderRadius.circular(6),
            clipBehavior: Clip.antiAlias,
            child: SizedBox(
              width: 260,
              child: TypeList(
                all,
                picked: AutocompleteHighlightedOption.of(context),
                onChosen: (name) => choose(all.firstWhere((t) => t.name == name)),
              ),
            ),
          ),
        );
      },
      fieldViewBuilder: (context, text, focus, submit) => ListenableBuilder(
        listenable: types,
        builder: (_, _) => TextField(
          controller: text,
          focusNode: focus,
          autocorrect: false,
          enableSuggestions: false,
          style: const TextStyle(fontSize: 14),
          decoration: InputDecoration(
            labelText: tr('Type'),
            errorText: types.wrong(c.json['type_name'] as String),
            errorMaxLines: 3,
          ),
          onChanged: (s) => _changed(() => c.json['type_name'] = s),
        ),
      ),
    ),
  );

  Widget _card(List<Widget> children, {VoidCallback? drop, String what = 'it'}) => Card(
    margin: const EdgeInsets.only(bottom: 8),
    child: Padding(
      padding: const EdgeInsets.fromLTRB(12, 12, 4, 12),
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Expanded(
            child: Wrap(spacing: 8, runSpacing: 10, crossAxisAlignment: WrapCrossAlignment.center, children: children),
          ),
          if (drop != null)
            IconButton(
              tooltip: tr('Drop {0}', [what]),
              icon: const Icon(Icons.delete_outline, size: 20),
              onPressed: () => _changed(drop),
            ),
        ],
      ),
    ),
  );

  List<Widget> _columns(Draft d) => [
    for (final c in d.columns)
      KeyedSubtree(
        key: ObjectKey(c),
        child: _card(what: 'column', drop: () => d.drop(c), [
          _text(c, tr('Name'), c.name, (s) => c.json['name'] = s, width: 180),
          _type(c),
          if ((c.json['generated'] as String? ?? '').isEmpty && c.json['identity'] != true)
            _text(
              c,
              tr('Default'),
              c.json['default'] as String? ?? '',
              (s) => c.json['default'] = s,
              width: 170,
              hint: "0, 'text', now()",
            ),
          _tick(
            tr('Key'),
            d.key.contains(c),
            d.before?['was'] != null && _rules['alter_key'] != true
                ? null
                : (v) {
                    if (v) {
                      d.key.add(c);
                      c.json['nullable'] = false;
                    } else {
                      d.key.remove(c);
                    }
                  },
            why: d.before?['was'] != null && _rules['alter_key'] != true
                ? tr('This database keeps a table’s key as it was made')
                : null,
          ),
          _tick(
            tr('May be NULL'),
            c.json['nullable'] == true,
            d.key.contains(c) ? null : (v) => c.json['nullable'] = v,
          ),
          if (_rules['identity'] == true && (c.json['generated'] as String? ?? '').isEmpty)
            _tick(tr('Numbers itself'), c.json['identity'] == true, (v) {
              c.json['identity'] = v;
              if (v) c.json['default'] = '';
            }),
          if (c.isNew && c.json['identity'] != true || (c.json['generated'] as String? ?? '').isNotEmpty)
            _text(
              c,
              tr('Computed as'),
              c.json['generated'] as String? ?? '',
              (s) => c.json['generated'] = s,
              width: 200,
              hint: 'price * amount',
              on: c.isNew,
            ),
          if (_rules['comments'] == true)
            _text(c, tr('Comment'), c.json['comment'] as String? ?? '', (s) => c.json['comment'] = s, width: 260),
        ]),
      ),
    Align(
      alignment: Alignment.centerLeft,
      child: TextButton.icon(
        onPressed: () => _changed(
          () => d.columns.add(
            DraftColumn({'was': null, 'name': '', 'type_name': (_rules['types'] as List).first, 'nullable': true}),
          ),
        ),
        icon: const Icon(Icons.add, size: 18),
        label: Text(tr('Add column')),
      ),
    ),
  ];

  /// Columns picked in their order.
  Widget _pick(Draft d, List<Object> chosen) => Wrap(
    spacing: 6,
    runSpacing: 6,
    children: [
      for (final e in chosen.whereType<String>()) Chip(label: Text(e, style: const TextStyle(fontSize: 13))),
      for (final c in d.columns)
        FilterChip(
          label: Text(
            chosen.contains(c) && chosen.length > 1 ? '${chosen.indexOf(c) + 1}. ${c.name}' : c.name,
            style: const TextStyle(fontSize: 13),
          ),
          selected: chosen.contains(c),
          onSelected: (v) => _changed(() => v ? chosen.add(c) : chosen.remove(c)),
        ),
    ],
  );

  List<Widget> _indexes(Draft d) => [
    if (d.indexes.isEmpty) Text(tr('None besides the primary key.')),
    for (final i in d.indexes)
      KeyedSubtree(
        key: ObjectKey(i),
        child: _card(what: 'index', drop: () => d.indexes.remove(i), [
          _text(
            i,
            tr('Name'),
            i.json['name'] as String,
            (s) => i.json['name'] = s,
            width: 220,
            hint: tr('Made up if empty'),
          ),
          if (i.json['special'] == true)
            SelectableText(
              '${i.json['definition']}'.isEmpty ? tr('More than is shown here') : '${i.json['definition']}',
              style: const TextStyle(fontSize: 13),
            )
          else ...[
            _tick(
              tr('Unique'),
              i.json['unique'] == true,
              i.json['constraint'] == true ? null : (v) => i.json['unique'] = v,
            ),
            if ((_rules['methods'] as List).length > 1 && i.json['constraint'] != true)
              _choice(
                tr('Kind'),
                i.json['method'] as String,
                {for (final m in _rules['methods'] as List) m as String: m},
                (m) => i.json['method'] = m,
                width: 120,
              ),
            _pick(d, i.columns),
            if (_rules['partial'] == true && i.json['constraint'] != true)
              _text(
                i,
                tr('Only rows where'),
                '${i.json['condition'] ?? ''}',
                (s) => i.json['condition'] = s,
                width: 420,
                hint: tr('All of them; or deleted_at IS NULL'),
              ),
          ],
        ]),
      ),
    Align(
      alignment: Alignment.centerLeft,
      child: TextButton.icon(
        onPressed: () => _changed(
          () => d.indexes.add(
            DraftPart({
              'was': null,
              'name': '',
              'unique': false,
              'method': (_rules['methods'] as List).firstOrNull ?? '',
              'constraint': false,
              'special': false,
            }, []),
          ),
        ),
        icon: const Icon(Icons.add, size: 18),
        label: Text(tr('Add index')),
      ),
    ),
  ];

  List<Widget> _relations(Draft d) {
    final all = _all!;
    return [
      if (d.foreign.isEmpty) Text(tr('This table refers to no other.')),
      for (final k in d.foreign)
        KeyedSubtree(
          key: ObjectKey(k),
          child: _card(what: 'relation', drop: () => d.foreign.remove(k), [
            _choice(
              tr('Refers to'),
              k.json['self'] == true ? '' : k.json['to'] as String?,
              {
                '': tr('This table itself'),
                for (final t in all)
                  if (t['name'] != d.before?['name']) t['name'] as String: t['name'] as String,
                // Of another schema.
                if (k.json['to_schema'] != '') k.json['to'] as String: '${k.json['to_schema']}.${k.json['to']}',
              },
              (String to) {
                k.json['self'] = to.isEmpty;
                k.json['to'] = to;
                k.json['to_schema'] = '';
                // Its key, as is usual.
                k.toColumns = to.isEmpty ? [...d.key] : [...all.firstWhere((t) => t['name'] == to)['key'] as List];
                while (k.columns.length > k.toColumns.length && k.columns.length > 1) {
                  k.columns.removeLast();
                }
              },
              width: 240,
            ),
            _text(
              k,
              tr('Name'),
              k.json['name'] as String,
              (s) => k.json['name'] = s,
              width: 200,
              hint: tr('Made up if empty'),
            ),
            if (k.json['self'] == true || k.json['to'] != null)
              for (var n = 0; n < k.toColumns.length; n++)
                Row(
                  children: [
                    Expanded(
                      child: _choice<Object>(tr('This column'), n < k.columns.length ? k.columns[n] : null, {
                        for (final c in d.columns) c: c.name,
                      }, (c) => n < k.columns.length ? k.columns[n] = c : k.columns.add(c)),
                    ),
                    const Padding(padding: EdgeInsets.all(6), child: Icon(Icons.arrow_forward, size: 16)),
                    Expanded(
                      child: _choice<Object>(
                        tr('That one'),
                        k.toColumns[n],
                        k.json['self'] == true
                            ? {for (final c in d.columns) c: c.name}
                            : {
                                for (final c
                                    in all.where((t) => t['name'] == k.json['to']).firstOrNull?['columns'] as List? ??
                                        const [])
                                  (c as Json)['name'] as String: c['name'] as String,
                                k.toColumns[n] ?? '': '${k.toColumns[n] ?? ''}',
                              },
                        (c) => k.toColumns[n] = c,
                      ),
                    ),
                  ],
                ),
            for (final (label, field, rule) in [
              (tr('When that row is deleted'), 'on_delete', 'on_delete'),
              (tr('When its key changes'), 'on_update', 'on_update'),
            ])
              if ((_rules[rule] as List).isNotEmpty)
                _choice(
                  label,
                  k.json[field] as String,
                  {for (final a in _rules[rule] as List) a as String: ruleText(a)},
                  (a) => k.json[field] = a,
                  width: 220,
                ),
            if (_rules['late'] == true) ...[
              _choice(
                tr('When it is checked'),
                k.json['late'] as String? ?? '',
                lateTexts(),
                (a) => setLate(k.json, a),
                width: 220,
              ),
              _existing(k.json),
            ],
          ]),
        ),
      Align(
        alignment: Alignment.centerLeft,
        child: TextButton.icon(
          onPressed: () => _changed(
            () => d.foreign.add(
              DraftPart(
                {
                  'was': null,
                  'name': '',
                  'to_schema': '',
                  'to': null,
                  'self': false,
                  'on_delete': 'no action',
                  'on_update': 'no action',
                },
                [],
                toColumns: [],
              ),
            ),
          ),
          icon: const Icon(Icons.add, size: 18),
          label: Text(tr('Add relation')),
        ),
      ),
    ];
  }

  /// Whether the rows there are have to meet it, not only those to come.
  Widget _existing(Json k) => _tick(
    tr('Existing rows too'),
    k['unchecked'] != true,
    (on) => setUnchecked(k, !on),
    why: tr('Off: only new and changed rows are checked'),
  );

  List<Widget> _checks(Draft d) => [
    if (d.checks.isEmpty) Text(tr('Conditions every row has to meet, such as price > 0.')),
    for (final c in d.checks)
      KeyedSubtree(
        key: ObjectKey(c),
        child: _card(what: 'check', drop: () => d.checks.remove(c), [
          _text(c, tr('Name'), c['name'] as String, (s) => c['name'] = s, width: 200, hint: tr('Made up if empty')),
          _text(c, tr('Condition'), c['expression'] as String, (s) => c['expression'] = s, width: 380),
          if (_rules['late'] == true) _existing(c),
        ]),
      ),
    Align(
      alignment: Alignment.centerLeft,
      child: TextButton.icon(
        onPressed: () => _changed(() => d.checks.add({'was': null, 'name': '', 'expression': ''})),
        icon: const Icon(Icons.add, size: 18),
        label: Text(tr('Add check')),
      ),
    ),
  ];

  Widget _script(ColorScheme c) => ListView(
    padding: const EdgeInsets.all(16),
    children: [
      if (problem case final why?)
        Text(tr('Not yet: {0}.', [why]), style: TextStyle(color: c.error))
      else if (statements.isEmpty)
        Text(tr('Nothing is changed yet.'), style: TextStyle(color: c.outline))
      else ...[
        for (final w in _warnings)
          Padding(
            padding: const EdgeInsets.only(bottom: 8),
            child: Row(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Icon(Icons.warning_amber, size: 18, color: c.error),
                const SizedBox(width: 8),
                Expanded(child: Text(w)),
              ],
            ),
          ),
        if (statements.length > 1)
          Padding(
            padding: const EdgeInsets.only(bottom: 8),
            child: Text(
              _rules['together'] == true
                  ? tr('All of these take effect together, or none does.')
                  : tr('This database makes each of these final at once: after a failure the ones before it stay.'),
              style: TextStyle(color: c.outline),
            ),
          ),
        SqlView(widget.w.conn, _sql),
        Align(
          alignment: Alignment.centerLeft,
          child: TextButton.icon(
            onPressed: () {
              Clipboard.setData(ClipboardData(text: _sql));
              say(context, tr('Copied.'));
            },
            icon: const Icon(Icons.copy, size: 16),
            label: Text(tr('Copy')),
          ),
        ),
      ],
    ],
  );

  @override
  Widget build(BuildContext context) {
    final c = Theme.of(context).colorScheme;
    final d = draft;
    final wide = MediaQuery.sizeOf(context).width >= 1000;
    final body = d == null
        ? _trouble == null
              ? const Nothing.yet()
              : Padding(padding: const EdgeInsets.all(16), child: Wrong(_trouble!))
        : DefaultTabController(
            length: wide ? 4 : 5,
            child: Column(
              children: [
                TabBar(
                  isScrollable: true,
                  tabAlignment: TabAlignment.start,
                  tabs: [
                    Tab(text: tr('Columns')),
                    Tab(text: d.indexes.isEmpty ? tr('Indexes') : tr('Indexes ({0})', [d.indexes.length])),
                    Tab(text: d.foreign.isEmpty ? tr('Relations') : tr('Relations ({0})', [d.foreign.length])),
                    Tab(text: d.checks.isEmpty ? tr('Checks') : tr('Checks ({0})', [d.checks.length])),
                    if (!wide) Tab(text: statements.isEmpty ? 'SQL' : tr('SQL ({0})', [statements.length])),
                  ],
                ),
                Expanded(
                  child: Row(
                    children: [
                      Expanded(
                        flex: 3,
                        child: TabBarView(
                          physics: const NeverScrollableScrollPhysics(),
                          children: [
                            ListView(
                              padding: const EdgeInsets.all(16),
                              children: [
                                Wrap(
                                  spacing: 8,
                                  runSpacing: 10,
                                  children: [
                                    _text(d, tr('Table name'), d.name, (s) => d.name = s, width: 260),
                                    if (_rules['comments'] == true)
                                      _text(d, tr('Comment'), d.comment, (s) => d.comment = s, width: 360),
                                  ],
                                ),
                                const SizedBox(height: 16),
                                ..._columns(d),
                              ],
                            ),
                            for (final part in [_indexes, _relations, _checks])
                              ListView(padding: const EdgeInsets.all(16), children: part(d)),
                            if (!wide) _script(c),
                          ],
                        ),
                      ),
                      if (wide) ...[const VerticalDivider(width: 1), Expanded(flex: 2, child: _script(c))],
                    ],
                  ),
                ),
              ],
            ),
          );
    return PopScope(
      canPop: false,
      onPopInvokedWithResult: (gone, _) => gone || _busy ? null : _leave(),
      child: Scaffold(
        appBar: AppBar(
          leading: IconButton(tooltip: tr('Back'), icon: const BackButtonIcon(), onPressed: _busy ? null : _leave),
          title: Text(widget.table ?? widget.draft?.before?['name'] as String? ?? tr('New table')),
        ),
        body: body,
        bottomNavigationBar: d == null
            ? null
            : PageBar(
                wrong: problem,
                children: [
                  MainButton(
                    _busy
                        ? tr('Working…')
                        : _planned
                        ? tr('Done')
                        : d.before == null
                        ? tr('Create')
                        : tr('Apply'),
                    _busy || statements.isEmpty || problem != null
                        ? null
                        : _planned
                        ? () => Navigator.pop(context, true)
                        : _apply,
                    loses: !_planned && losesRows(statements),
                  ),
                ],
              ),
      ),
    );
  }
}
