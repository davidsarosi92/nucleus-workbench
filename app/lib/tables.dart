// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

import 'package:material_ui/material_ui.dart';

import 'alike.dart';
import 'databases.dart';
import 'design.dart';
import 'dictionary.dart';
import 'diagram.dart';
import 'export.dart';
import 'files.dart';
import 'migrate.dart';
import 'model.dart';
import 'renaming.dart';
import 'objects.dart';
import 'server.dart';
import 'past.dart';
import 'similar.dart';
import 'words.dart';
import 'ui.dart';

/// The schema to work in, its tables, and their columns.
class TablesPanel extends StatefulWidget {
  const TablesPanel(this.app, this.w, {super.key, required this.touch, required this.onShow, required this.onBranch});
  final AppState app;
  final Workspace w;
  final bool touch;
  final void Function(DbTable) onShow;

  /// Opens a branch, on a page of its own.
  final void Function(String) onBranch;

  @override
  State<TablesPanel> createState() => _TablesPanelState();
}

class _TablesPanelState extends State<TablesPanel> {
  final _filter = TextEditingController();
  final _expanded = <String>{};
  late final _objects = ObjectList(widget.app, widget.w)..addListener(() => setState(() {}));

  /// Whether there are other databases to go to; asked once for each session.
  bool get _databases {
    final w = widget.w;
    if (w.linkState != 'ready') return _several;
    if (w.conn != _askedOf) {
      _askedOf = w.conn;
      _several = w.hasDatabases;
    }
    return _several;
  }

  int? _askedOf;
  bool _several = false;

  @override
  void dispose() {
    _filter.dispose();
    _objects.dispose();
    super.dispose();
  }

  Future<void> _branch() async {
    final w = widget.w;
    final field = TextEditingController();
    final name = await showDialog<String>(
      context: context,
      builder: (context) => AlertDialog(
        title: Text(tr('New branch')),
        content: TextField(
          controller: field,
          autofocus: true,
          autocorrect: false,
          decoration: InputDecoration(
            labelText: tr('Name'),
            helperText: tr('A copy of “{0}”. What is changed there stays there.', [w.branch]),
            helperMaxLines: 2,
          ),
          onSubmitted: (s) => Navigator.pop(context, s),
        ),
        actions: [cancelButton(context), MainButton(tr('Create'), () => Navigator.pop(context, field.text))],
      ),
    );
    if (name == null || name.trim().isEmpty || !mounted) return;
    w.createBranch(name.trim());
  }

  @override
  Widget build(BuildContext context) {
    final w = widget.w, touch = widget.touch;
    final c = Theme.of(context).colorScheme;
    final words = _filter.text.toLowerCase();
    // One line each: a table, or a column of one opened.
    final lines = <(DbTable, int)>[];
    for (final t in w.tables) {
      // Where schemas can be chosen, the chosen one's.
      if (w.schemas.isNotEmpty && t.schema.isNotEmpty) continue;
      if (words.isNotEmpty && !t.name.toLowerCase().contains(words)) continue;
      lines.add((t, -1));
      if (_expanded.contains(t.sql)) {
        for (var i = 0; i < t.columns.length; i++) {
          lines.add((t, i));
        }
      }
    }
    final size = touch ? 15.0 : 13.0;
    final objects = _objects.lines(context, words: words, touch: touch);
    final above = Column(
      mainAxisSize: MainAxisSize.min,
      children: [
        if (_databases)
          Padding(
            padding: const EdgeInsets.fromLTRB(8, 8, 0, 0),
            child: DatabaseSwitch(widget.app, w, size: size),
          ),
        if (w.canBranch && w.branches.isNotEmpty)
          Padding(
            padding: const EdgeInsets.fromLTRB(8, 8, 8, 0),
            child: Row(
              children: [
                Expanded(
                  child: DropdownButtonFormField<String>(
                    key: ValueKey('${w.branch} ${w.branches.length}'),
                    initialValue: w.branches.contains(w.branch) ? w.branch : null,
                    isExpanded: true,
                    decoration: InputDecoration(labelText: tr('Branch')),
                    style: TextStyle(fontSize: size, color: c.onSurface),
                    items: [
                      for (final b in w.branches)
                        DropdownMenuItem(
                          value: b,
                          child: Text(b, overflow: TextOverflow.ellipsis),
                        ),
                    ],
                    onChanged: (b) => b == null || b == w.branch ? null : widget.onBranch(b),
                  ),
                ),
                IconButton(
                  tooltip: tr('New branch: a copy to try things on'),
                  icon: const Icon(Icons.call_split, size: 18),
                  onPressed: w.running ? null : _branch,
                ),
              ],
            ),
          ),
        if (w.schemas.isNotEmpty)
          Padding(
            padding: const EdgeInsets.fromLTRB(8, 8, 8, 0),
            child: DropdownButtonFormField<String>(
              key: ValueKey(w.schema),
              initialValue: w.schemas.contains(w.schema) ? w.schema : null,
              isExpanded: true,
              decoration: InputDecoration(labelText: tr('Schema')),
              style: TextStyle(fontSize: size, color: c.onSurface),
              items: [
                for (final s in w.schemas)
                  DropdownMenuItem(
                    value: s,
                    child: Text(s, overflow: TextOverflow.ellipsis),
                  ),
              ],
              onChanged: w.running ? null : (s) => s == null ? null : w.chooseSchema(s),
            ),
          ),
        Padding(
          padding: const EdgeInsets.fromLTRB(8, 8, 4, 8),
          child: Row(
            children: [
              Expanded(
                child: TextField(
                  controller: _filter,
                  onChanged: (_) => setState(() {}),
                  style: TextStyle(fontSize: size),
                  decoration: InputDecoration(
                    hintText: tr('Filter tables'),
                    prefixIcon: const Icon(Icons.search, size: 16),
                    prefixIconConstraints: const BoxConstraints(minWidth: 32),
                    suffixIcon: IconButton(
                      tooltip: tr('Read the schema again'),
                      icon: const Icon(Icons.refresh, size: 16),
                      onPressed: w.running ? null : w.reconnect,
                    ),
                  ),
                ),
              ),
              if (w.canAdmin)
                IconButton(
                  tooltip: tr('The server: load, sessions, users'),
                  icon: const Icon(Icons.monitor_heart_outlined, size: 18),
                  onPressed: () => ServerPage.show(context, widget.app, w),
                ),
              IconButton(
                tooltip: tr('Diagram of the tables'),
                icon: const Icon(Icons.schema_outlined, size: 18),
                onPressed: () => DiagramPage.show(context, widget.app, w),
              ),
              if (w.design case final rules?)
                PopupMenuButton<VoidCallback>(
                  tooltip: tr('New'),
                  icon: const Icon(Icons.add, size: 20),
                  onSelected: (f) => f(),
                  itemBuilder: (_) => [
                    PopupMenuItem(value: () => DesignPage.show(context, widget.app, w), child: Text(tr('New table…'))),
                    if (hasFiles)
                      PopupMenuItem(
                        value: () => showImport(context, widget.app, w),
                        child: Text(tr('Table from a file…')),
                      ),
                    for (final s in objectSorts(w))
                      PopupMenuItem(
                        value: () => widget.app.page(w, s['template'] as String),
                        child: Text(tr('New {0}…', [tr((s['word'] as String).toLowerCase())])),
                      ),
                    for (final what in ['schema', 'database'])
                      if (rules['create_$what'] == true)
                        PopupMenuItem(
                          value: () => createPlace(context, widget.app, w, what),
                          child: Text(tr('New {0}…', [what])),
                        ),
                  ],
                ),
            ],
          ),
        ),
      ],
    );
    return LayoutBuilder(
      builder: (context, box) => Column(
        children: [
          // In a low window with large letters it scrolls, the filter in sight.
          ConstrainedBox(
            constraints: BoxConstraints(maxHeight: box.maxHeight * 0.7),
            child: SingleChildScrollView(primary: false, reverse: true, child: above),
          ),
          Expanded(
            child: lines.isEmpty && !_objects.open
                ? Center(
                    child: SingleChildScrollView(
                      primary: false,
                      child: Column(
                        mainAxisSize: MainAxisSize.min,
                        children: [
                          Text(
                            words.isEmpty ? tr('No tables yet') : tr('No table by this name'),
                            style: TextStyle(color: c.outline, fontSize: size),
                          ),
                          for (final o in objects) SizedBox(height: touch ? 48 : 26, child: o),
                        ],
                      ),
                    ),
                  )
                : ListView.builder(
                    itemCount: lines.length + objects.length,
                    itemExtent: touch ? 48 : 26,
                    itemBuilder: (_, i) {
                      if (i >= lines.length) return objects[i - lines.length];
                      final (t, column) = lines[i];
                      if (column >= 0) {
                        final col = t.columns[column];
                        return Padding(
                          padding: const EdgeInsets.only(left: 36, right: 12),
                          child: Row(
                            children: [
                              SizedBox(width: 20, child: col.key ? Icon(Icons.key, size: 12, color: c.outline) : null),
                              Expanded(
                                child: _Meant(
                                  w.noteOf(t, col.name),
                                  Text(
                                    col.name,
                                    overflow: TextOverflow.ellipsis,
                                    style: TextStyle(fontSize: size),
                                  ),
                                ),
                              ),
                              if (w.private[t.sql]?.contains(col.name) ?? false)
                                Padding(
                                  padding: const EdgeInsets.symmetric(horizontal: 4),
                                  child: Icon(
                                    Icons.visibility_off_outlined,
                                    size: 12,
                                    color: c.outline,
                                    semanticLabel: tr('About people'),
                                  ),
                                ),
                              Text(
                                col.type,
                                style: TextStyle(fontSize: size - 2, color: c.outline),
                              ),
                            ],
                          ),
                        );
                      }
                      final open = _expanded.contains(t.sql);
                      return InkWell(
                        onTap: () => setState(() => open ? _expanded.remove(t.sql) : _expanded.add(t.sql)),
                        onDoubleTap: touch ? null : () => widget.onShow(t),
                        child: Padding(
                          padding: const EdgeInsets.only(left: 8, right: 4),
                          child: Row(
                            children: [
                              Icon(open ? Icons.expand_more : Icons.chevron_right, size: 16, color: c.outline),
                              const SizedBox(width: 4),
                              Icon(
                                t.isView ? Icons.visibility_outlined : Icons.table_chart_outlined,
                                size: touch ? 18 : 14,
                                color: t.isView ? c.tertiary : c.primary,
                              ),
                              const SizedBox(width: 8),
                              Expanded(
                                child: _Meant(
                                  w.noteOf(t),
                                  Text(
                                    t.schema.isEmpty ? t.name : '${t.schema}.${t.name}',
                                    overflow: TextOverflow.ellipsis,
                                    style: TextStyle(fontSize: size),
                                  ),
                                ),
                              ),
                              IconButton(
                                tooltip: tr('Show rows'),
                                padding: EdgeInsets.zero,
                                constraints: BoxConstraints.tightFor(width: touch ? 48 : 26, height: touch ? 48 : 26),
                                icon: Icon(Icons.play_arrow, size: touch ? 20 : 15),
                                onPressed: () => widget.onShow(t),
                              ),
                              SizedBox.square(
                                dimension: touch ? 48 : 26,
                                child: PopupMenuButton<VoidCallback>(
                                  tooltip: tr('More'),
                                  padding: EdgeInsets.zero,
                                  iconSize: touch ? 20 : 15,
                                  icon: const Icon(Icons.more_vert),
                                  onSelected: (f) => f(),
                                  itemBuilder: (_) => [
                                    // Another schema's is changed from there.
                                    if (w.design != null && t.schema.isEmpty) ...[
                                      PopupMenuItem(
                                        value: () => DesignPage.show(context, widget.app, w, table: t.name),
                                        child: Text(tr('Change the table…')),
                                      ),
                                      PopupMenuItem(
                                        value: () => dropTable(context, widget.app, w, t.name),
                                        child: Text(tr('Drop the table…')),
                                      ),
                                      const PopupMenuDivider(),
                                    ],
                                    if (hasFiles && w.design != null)
                                      PopupMenuItem(
                                        value: () => showImport(context, widget.app, w, table: t),
                                        child: Text(tr('Import rows from a file…')),
                                      ),
                                    if (w.canLive)
                                      PopupMenuItem(
                                        enabled: !w.running,
                                        value: () {
                                          if (w.follow('SELECT * FROM ${t.sql}') case final why?) fail(context, why);
                                        },
                                        child: Text(tr('Follow its changes')),
                                      ),
                                    if (w.canPast)
                                      PopupMenuItem(
                                        enabled: !w.running,
                                        value: () => showPast(context, w, t),
                                        child: Text(tr('As it was…')),
                                      ),
                                    if (w.hasVectors && t.columns.any((c) => isVector(c.type)))
                                      PopupMenuItem(
                                        value: () => SimilarPage.show(context, widget.app, w, t),
                                        child: Text(tr('Rows alike…')),
                                      ),
                                    if (w.design != null && !w.readOnly && t.schema.isEmpty)
                                      PopupMenuItem(
                                        value: () => showSeed(context, widget.app, w, table: t),
                                        child: Text(tr('Fill with test data…')),
                                      ),
                                    PopupMenuItem(
                                      value: () => showQuality(context, widget.app, w, t),
                                      child: Text(tr('Check the data')),
                                    ),
                                    PopupMenuItem(
                                      value: () => DictionaryPage.show(context, w, table: t),
                                      child: Text(tr('What it means…')),
                                    ),
                                    if (t.kind == 'table' && w.design != null && t.schema.isEmpty)
                                      PopupMenuItem(
                                        value: () => RenamePage.show(context, widget.app, w, t),
                                        child: Text(tr('Rename everywhere…')),
                                      ),
                                    if (t.kind == 'table')
                                      PopupMenuItem(
                                        value: () => RowsPage.show(context, widget.app, w, t),
                                        child: Text(tr('Compare its rows…')),
                                      ),
                                    PopupMenuItem(
                                      value: () => showMigrate(context, widget.app, w, table: t),
                                      child: Text(tr('Copy to another database…')),
                                    ),
                                  ],
                                ),
                              ),
                            ],
                          ),
                        ),
                      );
                    },
                  ),
          ),
        ],
      ),
    );
  }
}

/// With what was noted of it, if something was.
class _Meant extends StatelessWidget {
  const _Meant(this.note, this.child);
  final String? note;
  final Widget child;

  @override
  Widget build(BuildContext context) => note == null
      ? child
      : Tooltip(
          message: note,
          child: Align(alignment: Alignment.centerLeft, child: child),
        );
}
