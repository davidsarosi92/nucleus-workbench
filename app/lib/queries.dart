// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

/// Queries the user keeps: their list, the form for their values, and the
/// offer to keep one that comes back.
library;

import 'dart:async';
import 'dart:math';

import 'package:file_selector/file_selector.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import 'core.dart';
import 'export.dart';
import 'model.dart';
import 'status_bar.dart';
import 'words.dart';

/// The tables, or the queries kept.
class SidePanel extends StatefulWidget {
  const SidePanel(this.app, this.w, {super.key, required this.touch, required this.onOpen, required this.tables});
  final AppState app;
  final Workspace w;
  final bool touch;

  /// A query was put into this page's editor.
  final VoidCallback onOpen;
  final Widget tables;

  @override
  State<SidePanel> createState() => SidePanelState();
}

class SidePanelState extends State<SidePanel> {
  int _at = 0;

  void show(int at) => setState(() => _at = at);

  @override
  Widget build(BuildContext context) {
    final c = Theme.of(context).colorScheme;
    Widget part(String name, int at) => Expanded(
      child: InkWell(
        onTap: () => show(at),
        child: Container(
          height: widget.touch ? 44 : 30,
          alignment: Alignment.center,
          decoration: BoxDecoration(
            border: Border(bottom: BorderSide(width: 2, color: _at == at ? c.primary : Colors.transparent)),
          ),
          child: Text(
            name,
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
            style: TextStyle(fontSize: widget.touch ? 14 : 12.5, color: _at == at ? c.primary : c.onSurfaceVariant),
          ),
        ),
      ),
    );
    return Column(
      children: [
        Row(children: [part(tr('Tables'), 0), part(tr('Queries'), 1)]),
        Expanded(
          child: IndexedStack(
            index: _at,
            children: [
              widget.tables,
              QueriesPanel(widget.app, widget.w, touch: widget.touch, onOpen: widget.onOpen),
            ],
          ),
        ),
      ],
    );
  }
}

/// Puts [q] into this page's editor, or into another page's where this one
/// has something of its own; with [run] it is run as well.
void openQuery(AppState app, Workspace w, SavedQuery q, {bool run = false}) {
  final free = w.sql.text.trim().isEmpty || (w.query != null && !w.edited);
  final to = free && !w.running ? w : app.another(w);
  to.setQuery(q);
  if (run) to.runWhenReady();
}

/// What the page has goes into its query as it is.
Future<bool> keepQuery(BuildContext context, AppState app, Workspace w) async {
  final q = w.query!;
  try {
    final kept = await app.saveQuery(
      SavedQuery(
        id: q.id,
        name: q.name,
        tags: q.tags,
        connection: q.connection,
        sql: w.sql.text,
        params: _asKept(w, values: q.params.any((p) => p['value'] != null || p['null'] == true)),
      ),
    );
    w.setQuery(kept, fresh: false);
    return true;
  } on CoreError catch (e) {
    if (context.mounted) say(context, tr('Not saved: {0}', [e.message]));
    return false;
  }
}

List<Map<String, Object?>> _asKept(Workspace w, {required bool values}) => [
  for (final p in w.params)
    {
      ...p.json,
      if (!values) ...{'value': null, 'null': false},
    },
];

/// The queries for this connection and for any, to be found, opened and run.
class QueriesPanel extends StatefulWidget {
  const QueriesPanel(this.app, this.w, {super.key, required this.touch, required this.onOpen});
  final AppState app;
  final Workspace w;
  final bool touch;
  final VoidCallback onOpen;

  @override
  State<QueriesPanel> createState() => _QueriesPanelState();
}

class _QueriesPanelState extends State<QueriesPanel> {
  final _search = TextEditingController();

  @override
  void dispose() {
    _search.dispose();
    super.dispose();
  }

  void _open(SavedQuery q, {bool run = false}) {
    openQuery(widget.app, widget.w, q, run: run);
    if (widget.app.active == widget.w && !(run && widget.w.running)) widget.onOpen();
  }

  Future<void> _tried(Future<void> Function() f) async {
    try {
      await f();
    } on CoreError catch (e) {
      if (mounted) say(context, e.message);
    }
  }

  Future<void> _import() async {
    final files = await openFiles(
      acceptedTypeGroups: const [
        XTypeGroup(label: 'SQL', extensions: ['sql']),
      ],
    );
    if (files.isEmpty || !mounted) return;
    await _tried(() async {
      final n = await importQueries(widget.app, [for (final f in files) f.path]);
      if (mounted) {
        say(
          context,
          n == files.length ? tr('{0} queries read.', [n]) : tr('{0} read; the others are here already.', [n]),
        );
      }
    });
  }

  Future<void> _export(List<SavedQuery> all) async {
    final dir = await getDirectoryPath(initialDirectory: widget.app.export.folder);
    if (dir == null || !mounted) return;
    await _tried(() async {
      final n = await Core.slow({
        'op': 'write_queries',
        'path': dir,
        'queries': [for (final q in all) q.json],
      });
      if (mounted) say(context, tr('{0} written into {1}. Values kept with them are in the files too.', [n, dir]));
    });
  }

  Future<void> _forget(SavedQuery q) async {
    final yes = await showDialog<bool>(
      context: context,
      builder: (context) => AlertDialog(
        scrollable: true,
        title: Text(tr('Delete “{0}”?', [q.name])),
        content: Text(tr('The query is deleted from this computer. What it was run for stays as it is.')),
        actions: [
          TextButton(onPressed: () => Navigator.pop(context), child: Text(tr('Cancel'))),
          FilledButton(onPressed: () => Navigator.pop(context, true), child: Text(tr('Delete'))),
        ],
      ),
    );
    if (yes == true) await _tried(() => widget.app.forgetQuery(q));
  }

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: widget.app,
    builder: (context, _) {
      final app = widget.app, w = widget.w, touch = widget.touch;
      final c = Theme.of(context).colorScheme;
      final here = [
        for (final q in app.queries)
          if (q.connection.isEmpty || q.connection == w.savedId) q,
      ];
      final shown = [
        for (final q in here)
          if (q.matches(_search.text)) q,
      ];
      final size = touch ? 15.0 : 13.0;
      return Column(
        children: [
          Padding(
            padding: const EdgeInsets.fromLTRB(8, 8, 0, 6),
            child: Row(
              children: [
                Expanded(
                  child: TextField(
                    controller: _search,
                    onChanged: (_) => setState(() {}),
                    style: TextStyle(fontSize: size),
                    decoration: InputDecoration(
                      isDense: true,
                      hintText: tr('Find a query'),
                      prefixIcon: Icon(Icons.search, size: 16),
                      prefixIconConstraints: BoxConstraints(minWidth: 32),
                      border: OutlineInputBorder(),
                    ),
                  ),
                ),
                IconButton(
                  tooltip: tr('Keep what the editor has'),
                  icon: const Icon(Icons.add, size: 18),
                  onPressed: () => showQueryForm(context, app, w),
                ),
                if (hasFiles)
                  PopupMenuButton<VoidCallback>(
                    tooltip: tr('Files'),
                    icon: const Icon(Icons.more_vert, size: 18),
                    onSelected: (f) => f(),
                    itemBuilder: (_) => [
                      PopupMenuItem(value: _import, child: Text(tr('Read from files…'))),
                      PopupMenuItem(
                        enabled: shown.isNotEmpty,
                        value: () => _export(shown),
                        child: Text(tr('Write {0} into a folder…', [shown.length])),
                      ),
                    ],
                  ),
              ],
            ),
          ),
          Expanded(
            child: shown.isEmpty
                ? SingleChildScrollView(
                    padding: const EdgeInsets.all(16),
                    child: Text(
                      here.isEmpty
                          ? tr('Queries you keep appear here. Write :name in one where a value is to be asked for.')
                          : tr('None has these words.'),
                      textAlign: TextAlign.center,
                      style: TextStyle(color: c.outline, fontSize: size),
                    ),
                  )
                : ListView.builder(
                    itemCount: shown.length,
                    itemBuilder: (context, i) {
                      final q = shown[i];
                      final about = [
                        if (q.tags.isNotEmpty) q.tags.join(', '),
                        if (q.params.isNotEmpty) q.params.map((p) => ':${p['name']}').join(' '),
                      ].join(' · ');
                      return InkWell(
                        onTap: () => _open(q),
                        child: Container(
                          color: w.query?.id == q.id ? c.secondaryContainer : null,
                          padding: EdgeInsets.only(left: 12, top: touch ? 6 : 1, bottom: touch ? 6 : 1),
                          child: Row(
                            children: [
                              Expanded(
                                child: Column(
                                  crossAxisAlignment: CrossAxisAlignment.start,
                                  children: [
                                    Text(
                                      q.name,
                                      overflow: TextOverflow.ellipsis,
                                      style: TextStyle(fontSize: size),
                                    ),
                                    if (about.isNotEmpty)
                                      Text(
                                        about,
                                        overflow: TextOverflow.ellipsis,
                                        style: TextStyle(fontSize: 11, color: c.outline),
                                      ),
                                  ],
                                ),
                              ),
                              IconButton(
                                tooltip: tr('Run'),
                                visualDensity: touch ? null : VisualDensity.compact,
                                icon: const Icon(Icons.play_arrow, size: 16),
                                onPressed: () => _open(q, run: true),
                              ),
                              PopupMenuButton<VoidCallback>(
                                tooltip: tr('More'),
                                icon: const Icon(Icons.more_vert, size: 16),
                                onSelected: (f) => f(),
                                itemBuilder: (_) => [
                                  PopupMenuItem(
                                    value: () => showQueryForm(context, app, w, edit: q),
                                    child: Text(tr('Name and tags…')),
                                  ),
                                  if (hasFiles)
                                    PopupMenuItem(value: () => _export([q]), child: Text(tr('Write into a file…'))),
                                  PopupMenuItem(value: () => _forget(q), child: Text(tr('Delete…'))),
                                ],
                              ),
                            ],
                          ),
                        ),
                      );
                    },
                  ),
          ),
        ],
      );
    },
  );
}

/// Keeps the queries of [files]; how many were not here yet.
Future<int> importQueries(AppState app, List<String> files) async {
  final all = await Core.slow({'op': 'read_queries', 'files': files}) as List;
  var n = 0;
  for (final j in all) {
    final q = SavedQuery.of(j as Map<String, dynamic>);
    if (app.queries.any((o) => o.name == q.name && o.sql.trim() == q.sql.trim())) continue;
    var name = q.name;
    for (var k = 2; app.queries.any((o) => o.name == name); k++) {
      name = '${q.name} ($k)';
    }
    await app.saveQuery(SavedQuery(name: name, tags: q.tags, sql: q.sql, params: q.params));
    n++;
  }
  return n;
}

/// Asks what to call the editor's text, or [edit]'s name and tags anew, or
/// keeps an [offer].
Future<void> showQueryForm(BuildContext context, AppState app, Workspace w, {SavedQuery? edit, Offer? offer}) async {
  if (edit == null && offer == null && w.sql.text.trim().isEmpty) {
    return say(context, tr('Write a query first.'));
  }
  final done = await showDialog<SavedQuery>(
    context: context,
    builder: (_) => QueryForm(app, w, edit: edit, offer: offer),
  );
  if (done == null) return;
  if (edit != null) {
    if (w.query?.id == edit.id) w.setQuery(done, fresh: false);
  } else if (offer != null) {
    w.takeOffer();
    // In the editor in place of the statement it was made of.
    final all = Core.statements(w.conn, w.sql.text);
    final same = w.query == null && w.file == null && all.length == 1 && all.first.trim() == w.statement.trim();
    if (same) w.setQuery(done);
  } else {
    w.setQuery(done, fresh: false);
  }
  if (context.mounted) say(context, tr('“{0}” is kept, under Queries.', [done.name]));
}

class QueryForm extends StatefulWidget {
  const QueryForm(this.app, this.w, {super.key, this.edit, this.offer});
  final AppState app;
  final Workspace w;
  final SavedQuery? edit;
  final Offer? offer;

  @override
  State<QueryForm> createState() => _QueryFormState();
}

class _QueryFormState extends State<QueryForm> {
  late final _of = widget.edit ?? (widget.offer == null ? widget.w.query : null);
  late final _name = TextEditingController(text: widget.edit?.name ?? '');
  late final _tags = TextEditingController(text: _of?.tags.join(', ') ?? '');
  late bool _here = _of?.connection.isNotEmpty ?? false;
  bool _values = true;
  String? _wrong;

  @override
  void dispose() {
    _name.dispose();
    _tags.dispose();
    super.dispose();
  }

  Future<void> _save() async {
    final e = widget.edit;
    try {
      final q = await widget.app.saveQuery(
        SavedQuery(
          id: e?.id ?? '',
          name: _name.text,
          tags: [
            for (final t in _tags.text.split(','))
              if (t.trim().isNotEmpty) t.trim(),
          ],
          connection: _here ? (_of?.connection.isNotEmpty ?? false ? _of!.connection : widget.w.savedId) : '',
          sql: e?.sql ?? widget.offer?.sql ?? widget.w.sql.text,
          params:
              e?.params ??
              (widget.offer != null
                  ? [
                      for (final p in widget.offer!.params) {...p, if (!_values) 'value': null},
                    ]
                  : _asKept(widget.w, values: _values)),
        ),
      );
      if (mounted) Navigator.pop(context, q);
    } on CoreError catch (e) {
      if (mounted) setState(() => _wrong = e.message);
    }
  }

  @override
  Widget build(BuildContext context) {
    final params = widget.edit != null
        ? const <Map<String, Object?>>[]
        : widget.offer?.params ?? [for (final p in widget.w.params) p.json];
    return AlertDialog(
      scrollable: true,
      title: Text(widget.edit == null ? tr('Keep this query') : tr('Name and tags')),
      content: SizedBox(
        width: 420,
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            const SizedBox(height: 6),
            TextField(
              controller: _name,
              autofocus: true,
              onSubmitted: (_) => _save(),
              decoration: InputDecoration(labelText: tr('Name'), border: const OutlineInputBorder(), errorText: _wrong),
            ),
            const SizedBox(height: 12),
            TextField(
              controller: _tags,
              decoration: InputDecoration(
                labelText: tr('Tags'),
                hintText: tr('orders, monthly'),
                border: OutlineInputBorder(),
              ),
            ),
            if (widget.w.savedId.isNotEmpty || _here)
              CheckboxListTile(
                contentPadding: EdgeInsets.zero,
                controlAffinity: ListTileControlAffinity.leading,
                dense: true,
                title: Text(tr('Only for this connection')),
                value: _here,
                onChanged: (v) => setState(() => _here = v!),
              ),
            if (widget.offer case final o?) ...[
              const SizedBox(height: 12),
              SelectableText(
                o.sql,
                maxLines: 8,
                style: const TextStyle(
                  fontFamily: 'Menlo',
                  fontFamilyFallback: ['monospace', 'Consolas'],
                  fontSize: 12,
                ),
              ),
            ],
            if (params.isNotEmpty) ...[
              const SizedBox(height: 12),
              Text(tr('Asks for {0}', [params.map((p) => ':${p['name']}').join(', ')])),
              CheckboxListTile(
                contentPadding: EdgeInsets.zero,
                controlAffinity: ListTileControlAffinity.leading,
                dense: true,
                title: Text(tr('Start with the values it has now')),
                value: _values,
                onChanged: (v) => setState(() => _values = v!),
              ),
            ],
          ],
        ),
      ),
      actions: [
        TextButton(onPressed: () => Navigator.pop(context), child: Text(tr('Cancel'))),
        FilledButton(onPressed: _save, child: Text(tr('Save'))),
      ],
    );
  }
}

Map<String, String> get _types => {
  'text': tr('Text'),
  'number': tr('Number'),
  'date': tr('Day'),
  'timestamp': tr('Day and time'),
  'boolean': tr('True or false'),
};

/// The values the editor's text asks for.
class ParamsForm extends StatelessWidget {
  const ParamsForm(this.w, {super.key, required this.most, required this.touch});
  final Workspace w;
  final double most;
  final bool touch;

  @override
  Widget build(BuildContext context) => Material(
    color: Theme.of(context).colorScheme.surfaceContainerLow,
    child: ConstrainedBox(
      constraints: BoxConstraints(maxHeight: max(0, most), minWidth: double.infinity),
      child: SingleChildScrollView(
        padding: const EdgeInsets.fromLTRB(12, 12, 12, 10),
        child: LayoutBuilder(
          builder: (context, box) => Wrap(
            spacing: 10,
            runSpacing: 12,
            children: [
              for (final p in w.params)
                SizedBox(
                  width: min(
                    box.maxWidth,
                    !touch
                        ? 230
                        : box.maxWidth < 530
                        ? box.maxWidth
                        : (box.maxWidth - 10) / 2,
                  ),
                  child: ParamField(w, p, key: ObjectKey(p)),
                ),
            ],
          ),
        ),
      ),
    ),
  );
}

class ParamField extends StatefulWidget {
  const ParamField(this.w, this.p, {super.key});
  final Workspace w;
  final QueryParam p;

  @override
  State<ParamField> createState() => _ParamFieldState();
}

class _ParamFieldState extends State<ParamField> {
  late final _text = TextEditingController(text: widget.p.value ?? '');
  QueryParam get p => widget.p;

  @override
  void dispose() {
    _text.dispose();
    super.dispose();
  }

  void _set(void Function() f) {
    f();
    widget.w.gave(p);
  }

  Future<void> _day() async {
    final now = DateTime.now();
    final has = DateTime.tryParse(_text.text.trim());
    final d = await showDatePicker(
      context: context,
      initialDate: has ?? now,
      firstDate: DateTime(1),
      lastDate: DateTime(9999, 12, 31),
    );
    if (d == null || !mounted) return;
    String two(int n) => '$n'.padLeft(2, '0');
    final day = '${'${d.year}'.padLeft(4, '0')}-${two(d.month)}-${two(d.day)}';
    final time = has == null ? '00:00' : '${two(has.hour)}:${two(has.minute)}';
    _text.text = p.type == 'date' ? day : '$day $time';
    _set(() => p.value = _text.text);
  }

  @override
  Widget build(BuildContext context) {
    final menu = PopupMenuButton<VoidCallback>(
      tooltip: tr('What it is'),
      icon: const Icon(Icons.tune, size: 16),
      onSelected: _set,
      itemBuilder: (_) => [
        for (final t in _types.entries)
          CheckedPopupMenuItem(
            checked: p.type == t.key,
            value: () => p
              ..type = t.key
              ..said = true,
            child: Text(t.value),
          ),
        const PopupMenuDivider(),
        CheckedPopupMenuItem(
          checked: p.many,
          value: () => p
            ..many = !p.many
            ..said = true,
          child: Text(tr('A list, for IN (…)')),
        ),
        CheckedPopupMenuItem(checked: p.isNull, value: () => p.isNull = !p.isNull, child: const Text('NULL')),
      ],
    );
    final day = p.type == 'date' || p.type == 'timestamp';
    final look = InputDecoration(
      isDense: true,
      labelText: p.name,
      errorText: p.wrong,
      errorMaxLines: 2,
      hintText: p.isNull
          ? 'NULL'
          : p.many
          ? tr('one, two, three')
          : switch (p.type) {
              'date' => '2026-01-31',
              'timestamp' => '2026-01-31 18:30',
              _ => null,
            },
      border: const OutlineInputBorder(),
      suffixIconConstraints: const BoxConstraints(minHeight: 32),
      suffixIcon: Row(
        mainAxisSize: MainAxisSize.min,
        children: [
          if (day && !p.many && !p.isNull)
            IconButton(
              tooltip: tr('Choose a day'),
              icon: const Icon(Icons.calendar_today_outlined, size: 16),
              onPressed: _day,
            ),
          menu,
        ],
      ),
    );
    if (p.type == 'boolean' && !p.many && !p.isNull) {
      return DropdownButtonFormField<String>(
        key: ValueKey(p.value),
        initialValue: const ['true', 'false'].contains(p.value) ? p.value : null,
        isExpanded: true,
        decoration: look,
        items: const [
          DropdownMenuItem(value: 'true', child: Text('true')),
          DropdownMenuItem(value: 'false', child: Text('false')),
        ],
        onChanged: (v) => _set(() => p.value = v),
      );
    }
    return TextField(
      controller: _text,
      enabled: true,
      readOnly: p.isNull,
      autocorrect: false,
      enableSuggestions: false,
      keyboardType: p.many
          ? TextInputType.text
          : switch (p.type) {
              'number' => const TextInputType.numberWithOptions(decimal: true, signed: true),
              'date' || 'timestamp' => TextInputType.datetime,
              _ => TextInputType.text,
            },
      textInputAction: TextInputAction.go,
      inputFormatters: [if (!p.many) FilteringTextInputFormatter.singleLineFormatter],
      decoration: look,
      onChanged: (v) => _set(() => p.value = v),
      onSubmitted: (_) => widget.w.executeEditor(),
    );
  }
}

/// Says that a statement comes back with other values, and could be kept.
class OfferBar extends StatelessWidget {
  const OfferBar(this.app, this.w, {super.key});
  final AppState app;
  final Workspace w;

  @override
  Widget build(BuildContext context) {
    final o = w.offer!;
    final c = Theme.of(context).colorScheme;
    return Material(
      color: c.secondaryContainer,
      child: Padding(
        padding: const EdgeInsets.fromLTRB(12, 4, 4, 4),
        child: Row(
          children: [
            Expanded(
              child: Text(
                tr('Run with {0} different values so far. Keep it as a query that asks for {1}?', [
                  o.times,
                  o.params.map((p) => ':${p['name']}').join(', '),
                ]),
                maxLines: 2,
                overflow: TextOverflow.ellipsis,
                style: TextStyle(fontSize: 12.5, color: c.onSecondaryContainer),
              ),
            ),
            TextButton(
              onPressed: () => showQueryForm(context, app, w, offer: o),
              child: Text(tr('Keep…')),
            ),
            IconButton(tooltip: tr('Not this one'), icon: const Icon(Icons.close, size: 16), onPressed: w.decline),
          ],
        ),
      ),
    );
  }
}
