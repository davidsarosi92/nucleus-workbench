// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

/// A result's rows looked through and changed: the bars over it, a value on
/// its own, and what is looked over before it is saved.
library;

import 'dart:async';

import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import 'cells.dart';
import 'core.dart';
import 'edits.dart';
import 'model.dart';
import 'status_bar.dart';
import 'words.dart';
import 'ui.dart';

/// Changes not saved yet, and what to do with them.
class EditBar extends StatelessWidget {
  const EditBar(this.w, this.run, {super.key});
  final Workspace w;
  final int run;

  @override
  Widget build(BuildContext context) {
    final c = Theme.of(context).colorScheme;
    final n = w.editsOf(run)!.count;
    final free = !w.running && w.job == null;
    return Material(
      color: c.tertiaryContainer,
      child: Container(
        width: double.infinity,
        padding: const EdgeInsets.fromLTRB(12, 2, 6, 2),
        child: Wrap(
          alignment: WrapAlignment.spaceBetween,
          crossAxisAlignment: WrapCrossAlignment.center,
          children: [
            Text(
              n == 1 ? tr('One row changed, not saved yet') : tr('{0} rows changed, not saved yet', [n]),
              style: TextStyle(fontSize: 12.5, color: c.onTertiaryContainer),
            ),
            Wrap(
              spacing: 4,
              children: [
                if (w.editsOf(run)!.canUndo)
                  TextButton(onPressed: free ? () => w.undoEdit(run) : null, child: Text(tr('Undo'))),
                TextButton(onPressed: free ? () => w.discardEdits(run) : null, child: Text(tr('Discard'))),
                MainButton(tr('Look over and save…'), free ? () => lookOver(context, w, run) : null),
              ],
            ),
          ],
        ),
      ),
    );
  }
}

/// Shows the statements the changes make, and runs them when told to.
Future<void> lookOver(BuildContext context, Workspace w, int run) async {
  final List<String> all;
  try {
    all = await w.editScript(run);
  } on CoreError catch (e) {
    if (context.mounted) fail(context, e.message);
    return;
  }
  if (!context.mounted) return;
  final yes = await showDialog<bool>(
    context: context,
    builder: (context) {
      final c = Theme.of(context).colorScheme;
      final low = small(context) || MediaQuery.heightOf(context) < 700;
      // A page of thousands could not be read, nor laid out in time.
      const most = 300;
      final script = SqlView(
        w.conn,
        '${all.take(most).join(';\n')};${all.length > most ? '\n\n-- ${tr('and {0} more', [count(all.length - most)])}' : ''}',
        size: 12.5,
      );
      return AlertDialog(
        scrollable: low,
        title: Text(tr('Save to {0}?', [w.editsOf(run)?.table])),
        constraints: const BoxConstraints(minWidth: 280, maxWidth: 720),
        content: SizedBox(
          width: double.maxFinite,
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              if (w.mark == 'production')
                Padding(
                  padding: const EdgeInsets.only(bottom: 8),
                  child: Text(
                    tr('This is production.'),
                    style: TextStyle(color: c.error, fontWeight: FontWeight.w600),
                  ),
                ),
              Text(
                w.txn == 'open'
                    ? tr('All of it or nothing, within the open transaction: it is final when you commit that.')
                    : tr('All of it or nothing. A row someone else changed meanwhile stops it.'),
              ),
              const SizedBox(height: 12),
              if (low)
                Container(padding: const EdgeInsets.all(10), color: c.surfaceContainerHighest, child: script)
              else
                Flexible(
                  child: Container(
                    padding: const EdgeInsets.all(10),
                    color: c.surfaceContainerHighest,
                    child: SingleChildScrollView(child: script),
                  ),
                ),
            ],
          ),
        ),
        actions: [cancelButton(context), MainButton(tr('Save'), () => Navigator.pop(context, true))],
      );
    },
  );
  if (yes != true) return;
  final why = await w.saveEdits(run);
  if (!context.mounted || why == null) return;
  await showDialog<void>(
    context: context,
    builder: (context) => AlertDialog(
      scrollable: true,
      title: Text(tr('Not saved')),
      content: SelectableText(why),
      actions: [closeButton(context)],
    ),
  );
}

Map<String, String> get _hows => {
  'contains': tr('contains'),
  'lacks': tr('does not contain'),
  'is': tr('is'),
  'is_not': tr('is not'),
  'starts': tr('starts with'),
  'over': tr('is more than'),
  'under': tr('is less than'),
  'null': tr('is NULL'),
  'not_null': tr('is not NULL'),
};

class _Condition {
  int? column;
  String how = 'contains';
  final value = TextEditingController();
  bool get plain => how == 'null' || how == 'not_null';
  Map<String, Object?>? get json =>
      !plain && value.text.isEmpty ? null : {'column': column, 'how': how, 'value': value.text};
}

/// What rows of the result are shown. The server is not asked again.
class FilterBar extends StatefulWidget {
  const FilterBar(this.w, this.run, {super.key, required this.touch});
  final Workspace w;
  final int run;
  final bool touch;

  @override
  State<FilterBar> createState() => _FilterBarState();
}

class _FilterBarState extends State<FilterBar> {
  final _all = [_Condition()];
  Timer? _soon;
  bool _busy = false, _again = false;

  @override
  void initState() {
    super.initState();
    // What it was filtered by before it was run again.
    final had = widget.w.filterOf(widget.run);
    if (had.isEmpty) return;
    _all.clear();
    for (final h in had) {
      _all.add(
        _Condition()
          ..column = h['column'] as int?
          ..how = h['how']! as String
          ..value.text = h['value']! as String,
      );
    }
  }

  @override
  void dispose() {
    _soon?.cancel();
    for (final c in _all) {
      c.value.dispose();
    }
    super.dispose();
  }

  void _typed() {
    _soon?.cancel();
    _soon = Timer(const Duration(milliseconds: 250), _apply);
  }

  /// The latest wins: asked again while at work, it is done once more.
  Future<void> _apply() async {
    if (_busy) {
      _again = true;
      return;
    }
    _busy = true;
    try {
      do {
        _again = false;
        final why = await widget.w.filter(widget.run, [for (final c in _all) ?c.json]);
        if (why != null && mounted) fail(context, why);
      } while (_again && mounted);
    } finally {
      _busy = false;
    }
  }

  @override
  Widget build(BuildContext context) {
    final c = Theme.of(context).colorScheme;
    final columns = widget.w.columnsOf(widget.run);
    final style = TextStyle(fontSize: widget.touch ? 15 : 12.5, color: c.onSurface);
    Widget line(_Condition of) => Padding(
      padding: const EdgeInsets.symmetric(vertical: 2),
      child: Row(
        children: [
          Flexible(
            flex: 4,
            child: DropdownButton<int?>(
              value: of.column,
              isExpanded: true,
              style: style,
              underline: const SizedBox(),
              items: [
                DropdownMenuItem(child: Text(tr('Any column'), maxLines: 1, overflow: TextOverflow.ellipsis)),
                for (final (i, col) in columns.indexed)
                  DropdownMenuItem(
                    value: i,
                    child: Text(col.name, overflow: TextOverflow.ellipsis),
                  ),
              ],
              onChanged: (v) => setState(() {
                of.column = v;
                _apply();
              }),
            ),
          ),
          const SizedBox(width: 6),
          Flexible(
            flex: 4,
            child: DropdownButton<String>(
              value: of.how,
              isExpanded: true,
              style: style,
              underline: const SizedBox(),
              items: [
                for (final h in _hows.entries)
                  DropdownMenuItem(
                    value: h.key,
                    child: Text(h.value, overflow: TextOverflow.ellipsis),
                  ),
              ],
              onChanged: (v) => setState(() {
                of.how = v!;
                _apply();
              }),
            ),
          ),
          const SizedBox(width: 6),
          Expanded(
            flex: 5,
            child: of.plain
                ? const SizedBox()
                : TextField(
                    controller: of.value,
                    autofocus: !widget.touch,
                    autocorrect: false,
                    style: style,
                    onChanged: (_) => _typed(),
                    onSubmitted: (_) => _apply(),
                    decoration: InputDecoration(
                      hintText: tr('Find in the result'),
                      contentPadding: EdgeInsets.symmetric(horizontal: 8, vertical: 7),
                    ),
                  ),
          ),
          IconButton(
            tooltip: _all.length > 1 ? tr('Leave this condition out') : tr('Show all rows'),
            visualDensity: VisualDensity.compact,
            icon: const Icon(Icons.close, size: 15),
            onPressed: () {
              if (_all.length == 1) return widget.w.toggleFilter(widget.run);
              setState(() => _all.remove(of));
              of.value.dispose();
              _apply();
            },
          ),
        ],
      ),
    );
    final total = widget.w.receivedOf(widget.run), shown = widget.w.rowsOf(widget.run);
    return Material(
      color: c.surfaceContainerLow,
      child: ConstrainedBox(
        constraints: BoxConstraints(maxHeight: MediaQuery.sizeOf(context).height * 0.3),
        child: SingleChildScrollView(
          padding: const EdgeInsets.fromLTRB(10, 2, 4, 2),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            mainAxisSize: MainAxisSize.min,
            children: [
              for (final of in _all) line(of),
              Row(
                children: [
                  Expanded(
                    child: Text(
                      tr('{0} of {1} rows shown', [count(shown), count(total)]),
                      overflow: TextOverflow.ellipsis,
                      style: TextStyle(fontSize: 12, color: c.onSurfaceVariant),
                    ),
                  ),
                  TextButton(
                    onPressed: () => setState(() => _all.add(_Condition())),
                    child: Text(tr('And another condition'), style: TextStyle(fontSize: 12)),
                  ),
                ],
              ),
            ],
          ),
        ),
      ),
    );
  }
}

/// A cell's whole value; changed there too, where it can be.
Future<void> showValue(BuildContext context, Workspace w, int run, int row, int column) => showModalBottomSheet<void>(
  context: context,
  showDragHandle: true,
  isScrollControlled: true,
  useSafeArea: true,
  builder: (_) => ValueSheet(w, run, row, column),
);

class ValueSheet extends StatefulWidget {
  const ValueSheet(this.w, this.run, this.row, this.column, {super.key});
  final Workspace w;
  final int run, row, column;

  @override
  State<ValueSheet> createState() => _ValueSheetState();
}

class _ValueSheetState extends State<ValueSheet> {
  final _field = TextEditingController();
  bool _ready = false, _null = false;
  String? _was;
  String? _error;

  late final _related = widget.w.related(widget.run, widget.row, widget.column);

  /// Why it cannot be changed.
  late final String? _why = widget.w.cannotEdit(widget.run, widget.column);

  @override
  void initState() {
    super.initState();
    _load();
  }

  Future<void> _load() async {
    final e = widget.w.editsOf(widget.run);
    try {
      _was = e != null && (e.isAdded(widget.row) || e.has(widget.row, widget.column))
          ? e.value(widget.row, widget.column)
          : await Core.value(widget.run, widget.row, widget.column);
      _null = _was == null;
      _field.text = _was ?? '';
    } on CoreError catch (e) {
      _error = e.message;
    }
    if (mounted) setState(() => _ready = true);
  }

  @override
  void dispose() {
    _field.dispose();
    super.dispose();
  }

  void _keep() {
    final now = _null ? null : _field.text;
    if (now != _was) widget.w.setCell(widget.run, widget.row, widget.column, now);
    Navigator.pop(context);
  }

  @override
  Widget build(BuildContext context) {
    final t = Theme.of(context);
    final of = widget.w.columnsOf(widget.run)[widget.column];
    final can = _why == null;
    final deleted = widget.w.editsOf(widget.run)?.isDeleted(widget.row) ?? false;
    return Padding(
      padding: EdgeInsets.fromLTRB(20, 0, 20, 16 + MediaQuery.viewInsetsOf(context).bottom),
      child: ConstrainedBox(
        constraints: BoxConstraints(maxHeight: MediaQuery.sizeOf(context).height * 0.7),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Row(
              children: [
                Expanded(
                  child: Text(
                    '${of.name} · ${of.type}',
                    style: t.textTheme.titleMedium,
                    overflow: TextOverflow.ellipsis,
                  ),
                ),
                if (_ready && !_null)
                  TextButton.icon(
                    icon: const Icon(Icons.copy, size: 16),
                    label: Text(tr('Copy')),
                    onPressed: () => Clipboard.setData(ClipboardData(text: _field.text)),
                  ),
              ],
            ),
            if (_error case final e?)
              Text(e)
            else if (!_ready)
              const LinearProgressIndicator()
            else if (!can)
              Flexible(child: SingleChildScrollView(child: SelectableText(_null ? 'NULL' : _field.text)))
            else
              Flexible(
                child: TextField(
                  controller: _field,
                  maxLines: null,
                  autocorrect: false,
                  enableSuggestions: false,
                  onChanged: (_) => _null ? setState(() => _null = false) : null,
                  decoration: InputDecoration(hintText: _null ? 'NULL' : null),
                ),
              ),
            if (_ready && _related.isNotEmpty)
              Padding(
                padding: const EdgeInsets.only(top: 8),
                child: Wrap(
                  spacing: 6,
                  runSpacing: 4,
                  children: [
                    for (final r in _related)
                      ActionChip(
                        avatar: const Icon(Icons.link, size: 16),
                        label: Text(r.label),
                        onPressed: widget.w.running
                            ? null
                            : () {
                                Navigator.pop(context);
                                widget.w.go(widget.run, r.sql);
                              },
                      ),
                  ],
                ),
              ),
            const SizedBox(height: 8),
            if (_ready && can)
              Wrap(
                alignment: WrapAlignment.end,
                spacing: 8,
                children: [
                  TextButton(
                    onPressed: () {
                      widget.w.toggleDeleted(widget.run, widget.row);
                      Navigator.pop(context);
                    },
                    child: Text(deleted ? tr('Keep the row') : tr('Delete the row')),
                  ),
                  if (widget.w.nullable(widget.run, widget.column))
                    TextButton(
                      onPressed: () => setState(() {
                        _null = true;
                        _field.clear();
                      }),
                      child: Text(tr('Set to NULL')),
                    ),
                  if (widget.w.textual(widget.run, widget.column))
                    TextButton(
                      onPressed: () => setState(() {
                        _null = false;
                        _field.clear();
                      }),
                      child: Text(tr('Empty text')),
                    ),
                  if (widget.w.editsOf(widget.run)?.has(widget.row, widget.column) ?? false)
                    TextButton(
                      onPressed: () {
                        widget.w.setCells(
                          widget.run,
                          CellRange((widget.row, widget.column), (widget.row, widget.column)),
                          Emptied.asWas,
                        );
                        Navigator.pop(context);
                      },
                      child: Text(
                        widget.row >= widget.w.rowsOf(widget.run) ? tr('Back to its default') : tr('As it was'),
                      ),
                    ),
                  TextButton(
                    onPressed: () async {
                      await pasteCells(
                        context,
                        widget.w,
                        widget.run,
                        CellRange((widget.row, widget.column), (widget.row, widget.column)),
                      );
                      if (context.mounted) Navigator.pop(context);
                    },
                    child: Text(tr('Paste cells from here')),
                  ),
                  MainButton(tr('Done'), _keep),
                ],
              )
            else if (_ready)
              Text(
                tr('It cannot be changed here: {0}', [_why]),
                style: TextStyle(fontSize: 12, color: t.colorScheme.outline),
              ),
          ],
        ),
      ),
    );
  }
}

/// Cells to NULL, to an empty text, or back; and says which could not be.
void emptyCells(BuildContext context, Workspace w, int run, CellRange at, Emptied to) {
  if (w.setCells(run, at, to) case final why?) fail(context, why);
}

/// What can be done with the cells selected, at the mouse.
Future<void> showCellMenu(
  BuildContext context,
  Workspace w,
  int run,
  Offset where,
  (int, int) cell,
  CellRange at,
) async {
  final screen = Overlay.of(context).context.findRenderObject()! as RenderBox;
  final can = [
    for (var c = at.left; c <= at.right; c++)
      if (w.cannotEdit(run, c) == null) c,
  ];
  final e = w.editsOf(run);
  final touched =
      e != null &&
      at.rows <= Workspace.mostRows &&
      [for (var r = at.top; r <= at.bottom; r++) r].any((r) => can.any((c) => e.has(r, c)));
  PopupMenuItem<VoidCallback> item(String text, VoidCallback? then, [String? keys]) => PopupMenuItem(
    height: 36,
    enabled: then != null,
    value: then,
    child: Row(
      children: [
        Expanded(child: Text(text)),
        if (keys != null)
          Padding(
            padding: const EdgeInsets.only(left: 24),
            child: Text(keys, style: TextStyle(fontSize: 12, color: Theme.of(context).colorScheme.outline)),
          ),
      ],
    ),
  );
  final mac = Theme.of(context).platform == TargetPlatform.macOS;
  final command = mac ? '⌘' : 'Ctrl+';
  void empty(Emptied to) => emptyCells(context, w, run, at, to);
  final chosen = await showMenu<VoidCallback>(
    context: context,
    position: RelativeRect.fromSize(screen.globalToLocal(where) & Size.zero, screen.size),
    items: [
      item(tr('Open the value'), () => showValue(context, w, run, cell.$1, cell.$2), mac ? '⇧Enter' : 'Shift+Enter'),
      item(tr('Copy'), () => copyCells(context, w, run, at), '${command}C'),
      if (can.isNotEmpty) ...[
        item(tr('Paste'), () => pasteCells(context, w, run, at), '${command}V'),
        const PopupMenuDivider(),
        item(
          tr('Set to NULL'),
          can.any((c) => w.nullable(run, c)) ? () => empty(Emptied.nothing) : null,
          '${command}0',
        ),
        item(
          tr('Empty text'),
          can.any((c) => w.textual(run, c)) ? () => empty(Emptied.text) : null,
          mac ? '⌘⌫' : 'Ctrl+Backspace',
        ),
        if (touched) item(e.isAdded(at.top) ? tr('Back to its default') : tr('As it was'), () => empty(Emptied.asWas)),
      ],
    ],
  );
  if (context.mounted) chosen?.call();
}

/// Several cells onto the clipboard, as spreadsheets take them.
Future<void> copyCells(BuildContext context, Workspace w, int run, CellRange at) async {
  if (at.rows * at.columns > 200000) {
    return say(context, tr('That is too much for the clipboard: use Export…'));
  }
  try {
    final text = writeCells(await w.cellsOf(run, at));
    await Clipboard.setData(ClipboardData(text: text));
  } on CoreError catch (e) {
    if (context.mounted) fail(context, e.message);
  }
}

/// The clipboard's cells into [at] and on; nothing is saved by it.
Future<CellRange?> pasteCells(BuildContext context, Workspace w, int run, CellRange at) async {
  final text = (await Clipboard.getData(Clipboard.kTextPlain))?.text ?? '';
  if (!context.mounted) return null;
  w.focus(run);
  final done = w.paste(run, at, text);
  if (done.say case final s?) say(context, s);
  return done.filled;
}

/// Draws cells on by their corner.
Future<CellRange?> drawCells(BuildContext context, Workspace w, int run, CellRange from, CellRange to) async {
  try {
    w.focus(run);
    if (from.rows > Workspace.mostRows) {
      say(context, tr('At most {0} rows are changed at once.', [count(Workspace.mostRows)]));
      return null;
    }
    final had = await w.cellsOf(run, from);
    if (!context.mounted) return null;
    final done = w.drawOn(run, from, to, had);
    if (done.say case final s?) say(context, s);
    return done.filled;
  } on CoreError catch (e) {
    if (context.mounted) fail(context, e.message);
    return null;
  }
}

/// A new row at the result's end, its first cells to be filled in.
void addRow(BuildContext context, Workspace w) {
  final run = w.run!;
  final why = w.cannotEdit(run);
  if (why != null) return fail(context, tr('No row can be added here: {0}', [why]));
  final row = w.addRow(run);
  final e = w.editsOf(run)!, columns = w.columnsOf(run);
  final given = [
    for (var c = 0; c < columns.length; c++)
      if (e.isGiven(row, c)) columns[c].name,
  ];
  if (given.isNotEmpty) say(context, tr('Filled in from the query’s WHERE: {0}', [given.join(', ')]));
}
