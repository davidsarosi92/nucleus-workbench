// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

/// A grid that paints what is visible and holds little more, whatever the
/// result's size.
library;

import 'dart:async';
import 'dart:collection';
import 'dart:math' as math;
import 'dart:ui' as ui;

import 'package:flutter/gestures.dart';
import 'package:flutter/rendering.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import 'cells.dart';
import 'core.dart';
import 'edits.dart';

typedef WindowReader = RowWindow? Function(int first, int count);

class DataGrid extends StatefulWidget {
  const DataGrid({
    super.key,
    required this.columns,
    required this.rows,
    required this.read,
    required this.onOpen,
    this.order,
    this.revision = 0,
    this.onSort,
    this.touch = false,
    this.edits,
    this.editRevision = 0,
    this.onEdit,
    this.onChange,
    this.onDelete,
    this.onEmpty,
    this.onMenu,
    this.onCopy,
    this.onPaste,
    this.onDraw,
    this.onUndo,
  });

  final List<ResultColumn> columns;
  final int rows;
  final WindowReader read;

  /// A cell's whole value is wanted.
  final void Function(int row, int column) onOpen;

  /// The column the rows are ordered by, and whether downwards.
  final (int, bool)? order;

  /// Another number: the rows are others, though as many.
  final int revision;

  /// A column's head was tapped.
  final void Function(int column)? onSort;

  /// What was changed and is not saved; rows added are in [rows] too.
  final Edits? edits;
  final int editRevision;

  /// A cell is about to be changed in its place: false, and it is not.
  /// [typed]: by typing over it.
  final bool Function(int row, int column, {required bool typed})? onEdit;
  final void Function(int row, int column, String? value)? onChange;

  /// The delete key was pressed on rows.
  final void Function(CellRange)? onDelete;

  /// Cells are to be NULL, or an empty text.
  final void Function(CellRange, Emptied)? onEmpty;

  /// The menu of what is selected is wanted at a place on the screen.
  final void Function(Offset, int row, int column, CellRange)? onMenu;

  /// Several cells are to be copied; one alone is copied here.
  final void Function(CellRange)? onCopy;

  /// The clipboard is to be put here; gives where it went.
  final Future<CellRange?> Function(CellRange)? onPaste;

  /// The first cells are drawn on into the second, by the corner.
  final Future<CellRange?> Function(CellRange from, CellRange to)? onDraw;
  final VoidCallback? onUndo;

  /// Taller rows, and the first column stays in view.
  final bool touch;

  @override
  State<DataGrid> createState() => _DataGridState();
}

class _DataGridState extends State<DataGrid> {
  final _vertical = ScrollController();
  final _horizontal = ScrollController();
  final _focus = FocusNode();
  late List<double> _widths = _initialWidths();
  (int, int)? _selected;

  /// The other corner of what is selected; null: only the one cell is.
  (int, int)? _corner;
  CellRange? get _range => _selected == null ? null : CellRange(_selected!, _corner ?? _selected!);

  /// While the mouse draws: where to, or what is selected.
  bool _drawing = false, _selecting = false;
  CellRange? _drawn;
  Offset _mouse = Offset.zero;
  Timer? _along;
  bool _atCorner = false;

  (int, int)? _tapped;
  Duration _tappedAt = Duration.zero;

  double get _rowHeight => widget.touch ? 40 : 26;

  /// The cell being changed in its place, and what it had.
  (int, int)? _editing;
  String? _had;
  bool _typedOver = false;
  Rect _at = Rect.zero;
  final _field = TextEditingController();
  final _fieldFocus = FocusNode();
  final _body = GlobalKey();
  _RenderGrid? get _grid => _body.currentContext?.findRenderObject() as _RenderGrid?;

  @override
  void initState() {
    super.initState();
    _fieldFocus.addListener(() {
      if (!_fieldFocus.hasFocus) _finish();
    });
    _vertical.addListener(_finish);
    _horizontal.addListener(_finish);
  }

  /// Changes a cell where it is, starting with [typed]; one that does not
  /// fit there is opened.
  void _edit(int row, int column, {String? typed}) {
    if (widget.touch || widget.onEdit == null) return widget.onOpen(row, column);
    final e = widget.edits;
    String? had;
    if (e != null && (e.isAdded(row) || e.has(row, column))) {
      had = e.value(row, column);
    } else {
      final w = widget.read(row, 1);
      if (w == null || w.rows == 0 || w.isMissing(0, column) || w.isCut(0, column)) return widget.onOpen(row, column);
      had = w.isNull(0, column) ? null : w.text(0, column);
    }
    if (had?.contains('\n') ?? false) return widget.onOpen(row, column);
    if (!widget.onEdit!(row, column, typed: typed != null)) return;
    _select(row, column);
    final text = typed ?? had ?? '';
    _field.value = TextEditingValue(
      text: text,
      selection: typed != null
          ? TextSelection.collapsed(offset: text.length)
          : TextSelection(baseOffset: 0, extentOffset: text.length),
    );
    setState(() {
      _had = had;
      _typedOver = typed != null;
      _editing = (row, column);
      _at = _grid!.cellRect(row, column);
    });
    _fieldFocus.requestFocus();
  }

  /// Takes over what was typed, or leaves the cell as it was.
  void _finish({bool keep = true}) {
    if (_editing == null) return;
    final (row, column) = _editing!;
    _editing = null;
    final text = _field.text;
    if (keep && (_had == null ? text.isNotEmpty || _typedOver : text != _had)) {
      // A number cannot be an empty text.
      widget.onChange?.call(row, column, text.isEmpty && widget.columns[column].numeric ? null : text);
    }
    if (mounted) setState(() {});
  }

  void _pick((int, int)? cell) {
    _selected = cell;
    _corner = null;
  }

  void _select(int row, int column) {
    _selected = (row, column);
    _corner = null;
    _move(0, 0);
  }

  List<double> _initialWidths() => [
    for (final c in widget.columns) (math.max(c.name.length, c.numeric ? 9 : 16) * 8.0 + 24).clamp(72.0, 320.0),
  ];

  @override
  void didUpdateWidget(DataGrid old) {
    super.didUpdateWidget(old);
    final (now, before) = (widget.edits?.added ?? 0, old.edits?.added ?? 0);
    if (now > before && identical(old.columns, widget.columns)) {
      // A row was added: to it.
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (!mounted) return;
        final e = widget.edits;
        if (e != null) _select(widget.rows - 1, math.max(0, e.source.indexWhere((s) => s != null)));
      });
    }
    if (!identical(old.columns, widget.columns)) {
      _widths = _initialWidths();
      _selected = _corner = _editing = null;
      _toStart(_vertical);
      _toStart(_horizontal);
    } else if (old.revision != widget.revision) {
      _selected = _corner = _editing = null;
      _toStart(_vertical);
    }
  }

  /// After the build: whoever hears of it, as a page's bar, may be built anew.
  void _toStart(ScrollController c) => WidgetsBinding.instance.addPostFrameCallback((_) {
    if (mounted && c.hasClients) c.jumpTo(0);
  });

  @override
  void dispose() {
    _along?.cancel();
    _field.dispose();
    _fieldFocus.dispose();
    _vertical.dispose();
    _horizontal.dispose();
    _focus.dispose();
    super.dispose();
  }

  /// [extend]: the first cell stays, and all up to there is selected.
  void _move(int rows, int columns, {bool extend = false}) {
    if (widget.rows == 0 || widget.columns.isEmpty) return;
    final (r, c) = (extend ? _corner : null) ?? _selected ?? (0, 0);
    final row = (r + rows).clamp(0, widget.rows - 1);
    final to = (row, (c + columns).clamp(0, widget.columns.length - 1));
    setState(() => extend && _selected != null ? _corner = to : _pick(to));
    final p = _vertical.position;
    final top = row * _rowHeight;
    if (top < p.pixels) {
      _vertical.jumpTo(top);
    } else if (top + _rowHeight * 2 > p.pixels + p.viewportDimension) {
      _vertical.jumpTo(math.min(top + _rowHeight * 2 - p.viewportDimension, p.maxScrollExtent));
    }
    final at = to.$2, h = _horizontal.position;
    final left = _widths.take(at).fold(0.0, (a, b) => a + b);
    if (widget.touch && at == 0) return;
    if (left < h.pixels) {
      _horizontal.jumpTo(left);
    } else if (left + _widths[at] > h.pixels + h.viewportDimension) {
      _horizontal.jumpTo(math.min(left, left + _widths[at] - h.viewportDimension).clamp(0, h.maxScrollExtent));
    }
  }

  KeyEventResult _key(FocusNode _, KeyEvent e) {
    if (e is KeyUpEvent) return KeyEventResult.ignored;
    final page = _vertical.hasClients ? _vertical.position.viewportDimension ~/ _rowHeight - 2 : 20;
    final k = e.logicalKey;
    final keys = HardwareKeyboard.instance;
    final command = keys.isMetaPressed || keys.isControlPressed;
    if (k == LogicalKeyboardKey.keyV && command && widget.onPaste != null) {
      if (_range case final at? when e is KeyDownEvent) _take(widget.onPaste!(at));
      return KeyEventResult.handled;
    }
    if (k == LogicalKeyboardKey.keyZ && command && !keys.isShiftPressed && widget.edits != null) {
      widget.onUndo?.call();
      return KeyEventResult.handled;
    }
    if (k == LogicalKeyboardKey.digit0 && command && widget.onEmpty != null) {
      if (_range case final at?) widget.onEmpty!(at, Emptied.nothing);
      return KeyEventResult.handled;
    }
    if ((k == LogicalKeyboardKey.delete || k == LogicalKeyboardKey.backspace) && command && widget.onEmpty != null) {
      if (_range case final at?) widget.onEmpty!(at, Emptied.text);
      return KeyEventResult.handled;
    }
    if (k == LogicalKeyboardKey.keyC && command) {
      final range = _range;
      if (range != null && !range.single && widget.onCopy != null) {
        widget.onCopy!(range);
      } else if (_selected case (final r, final c)) {
        final e = widget.edits;
        if (e != null && (e.isAdded(r) || e.has(r, c))) {
          Clipboard.setData(ClipboardData(text: e.value(r, c) ?? ''));
          return KeyEventResult.handled;
        }
        final w = widget.read(r, 1);
        if (w != null && w.rows == 1 && !w.isCut(0, c) && !w.isMissing(0, c)) {
          Clipboard.setData(ClipboardData(text: w.text(0, c)));
        } else {
          widget.onOpen(r, c);
        }
      }
      return KeyEventResult.handled;
    }
    final (int, int)? step = switch (k) {
      LogicalKeyboardKey.arrowDown => (1, 0),
      LogicalKeyboardKey.arrowUp => (-1, 0),
      LogicalKeyboardKey.arrowLeft => (0, -1),
      LogicalKeyboardKey.arrowRight => (0, 1),
      LogicalKeyboardKey.pageDown => (page, 0),
      LogicalKeyboardKey.pageUp => (-page, 0),
      LogicalKeyboardKey.home => (-widget.rows, 0),
      LogicalKeyboardKey.end => (widget.rows, 0),
      _ => null,
    };
    if (step != null) {
      _move(step.$1, step.$2, extend: keys.isShiftPressed);
      return KeyEventResult.handled;
    }
    final (row, column) = _selected ?? (-1, -1);
    if (row < 0) return KeyEventResult.ignored;
    if (k == LogicalKeyboardKey.enter && keys.isShiftPressed) {
      widget.onOpen(row, column);
      return KeyEventResult.handled;
    }
    if (k == LogicalKeyboardKey.enter || k == LogicalKeyboardKey.f2) {
      _edit(row, column);
      return KeyEventResult.handled;
    }
    if (widget.onDelete != null && (k == LogicalKeyboardKey.delete || k == LogicalKeyboardKey.backspace)) {
      widget.onDelete!(_range!);
      return KeyEventResult.handled;
    }
    final typed = e.character;
    if (widget.onEdit != null &&
        !widget.touch &&
        e is KeyDownEvent &&
        typed != null &&
        typed.isNotEmpty &&
        typed.codeUnitAt(0) > 32 &&
        !keys.isMetaPressed &&
        !keys.isControlPressed &&
        !keys.isAltPressed) {
      _edit(row, column, typed: typed);
      return KeyEventResult.handled;
    }
    return KeyEventResult.ignored;
  }

  void _tap(PointerUpEvent? _, Offset at, _RenderGrid grid) {
    _focus.requestFocus();
    if (grid.headAt(at) case final column?) return widget.onSort?.call(column);
    final cell = grid.cellAt(at);
    if (cell != null && _selected != null && !widget.touch && HardwareKeyboard.instance.isShiftPressed) {
      setState(() => _corner = cell);
      return;
    }
    final now = Duration(microseconds: DateTime.now().microsecondsSinceEpoch);
    if (cell != null && cell == _tapped && now - _tappedAt < kDoubleTapTimeout) {
      _edit(cell.$1, cell.$2);
      return;
    }
    _tapped = cell;
    _tappedAt = now;
    setState(() => _pick(cell));
  }

  /// Selects what was filled, when it is known.
  Future<void> _take(Future<CellRange?> filled) async {
    final at = await filled;
    if (!mounted || at == null) return;
    // Rows added are there after the next build.
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (!mounted || at.bottom >= widget.rows) return;
      setState(() {
        _selected = (at.top, at.left);
        _corner = at.single ? null : (at.bottom, at.right);
      });
    });
  }

  bool get _drawable => widget.onDraw != null && !widget.touch && _editing == null;

  void _dragFrom(DragStartDetails d) {
    final grid = _grid!;
    _mouse = d.localPosition;
    _focus.requestFocus();
    if (_drawable && grid.onCorner(_mouse)) {
      _drawing = true;
    } else if (grid.cellAt(_mouse) case final cell?) {
      _finish();
      _selecting = true;
      setState(() => _pick(cell));
    }
  }

  void _dragTo(DragUpdateDetails d) {
    if (!_drawing && !_selecting) return;
    _mouse = d.localPosition;
    _reach();
    // Past the edge it goes on by itself.
    _along ??= Timer.periodic(const Duration(milliseconds: 50), (_) {
      final grid = _grid;
      if (grid == null) return;
      final (x, y) = grid.beyond(_mouse);
      if (x == 0 && y == 0) return;
      final (h, v) = (_horizontal.position, _vertical.position);
      if (y != 0) _vertical.jumpTo((v.pixels + y).clamp(0, v.maxScrollExtent));
      if (x != 0) _horizontal.jumpTo((h.pixels + x).clamp(0, h.maxScrollExtent));
      _reach();
    });
  }

  void _reach() {
    final cell = _grid?.nearest(_mouse);
    if (cell == null) return;
    if (_selecting) {
      if (cell != (_corner ?? _selected)) setState(() => _corner = cell);
      return;
    }
    // In one direction: the one it was drawn further in.
    final r = _range!;
    final down = cell.$1 > r.bottom ? cell.$1 - r.bottom : math.min(0, cell.$1 - r.top);
    final right = cell.$2 > r.right ? cell.$2 - r.right : math.min(0, cell.$2 - r.left);
    final to = down.abs() >= right.abs()
        ? CellRange((math.min(r.top, cell.$1), r.left), (math.max(r.bottom, cell.$1), r.right))
        : CellRange((r.top, math.min(r.left, cell.$2)), (r.bottom, math.max(r.right, cell.$2)));
    if (to != _drawn) setState(() => _drawn = to);
  }

  void _dragEnd({bool keep = true}) {
    _along?.cancel();
    _along = null;
    final (from, to) = (_range, _drawn);
    final drew = _drawing;
    setState(() {
      _drawing = _selecting = false;
      _drawn = null;
    });
    if (keep && drew && from != null && to != null && to != from) _take(widget.onDraw!(from, to));
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final key = _body;
    final grid = Focus(
      focusNode: _focus,
      onKeyEvent: _key,
      child: Scrollbar(
        controller: _vertical,
        thumbVisibility: !widget.touch,
        interactive: true,
        child: Scrollbar(
          controller: _horizontal,
          thumbVisibility: !widget.touch,
          notificationPredicate: (n) => n.metrics.axis == Axis.horizontal,
          child: Scrollable(
            controller: _vertical,
            viewportBuilder: (context, vertical) => Scrollable(
              controller: _horizontal,
              axisDirection: AxisDirection.right,
              viewportBuilder: (context, horizontal) => GestureDetector(
                onTapUp: (d) => _tap(null, d.localPosition, key.currentContext!.findRenderObject()! as _RenderGrid),
                onSecondaryTapUp: (d) {
                  final cell = (key.currentContext!.findRenderObject()! as _RenderGrid).cellAt(d.localPosition);
                  if (cell == null) return;
                  _focus.requestFocus();
                  // On one of those selected: it is about all of them.
                  if (!(_range?.has(cell.$1, cell.$2) ?? false)) setState(() => _pick(cell));
                  if (widget.onMenu == null) return widget.onOpen(cell.$1, cell.$2);
                  widget.onMenu!(d.globalPosition, cell.$1, cell.$2, _range!);
                },
                onLongPressStart: (d) {
                  final cell = (key.currentContext!.findRenderObject()! as _RenderGrid).cellAt(d.localPosition);
                  if (cell != null) widget.onOpen(cell.$1, cell.$2);
                },
                child: MouseRegion(
                  cursor: _atCorner || _drawing ? SystemMouseCursors.precise : MouseCursor.defer,
                  onHover: (e) {
                    final now = _drawable && (_grid?.onCorner(e.localPosition) ?? false);
                    if (now != _atCorner) setState(() => _atCorner = now);
                  },
                  child: GestureDetector(
                    supportedDevices: const {PointerDeviceKind.mouse},
                    dragStartBehavior: DragStartBehavior.down,
                    onPanStart: widget.touch ? null : _dragFrom,
                    onPanUpdate: widget.touch ? null : _dragTo,
                    onPanEnd: widget.touch ? null : (_) => _dragEnd(),
                    onPanCancel: widget.touch ? null : () => _dragEnd(keep: false),
                    child: _GridBody(
                      key: key,
                      vertical: vertical,
                      horizontal: horizontal,
                      columns: widget.columns,
                      widths: _widths,
                      rows: widget.rows,
                      rowHeight: _rowHeight,
                      frozen: widget.touch ? 1 : 0,
                      read: widget.read,
                      selected: _selected,
                      range: _range,
                      drawn: _drawn,
                      corner: _drawable,
                      order: widget.order,
                      revision: widget.revision,
                      edits: widget.edits,
                      editRevision: widget.editRevision,
                      colors: theme.colorScheme,
                      onWiden: (w) {
                        if (mounted) setState(() => _widths = w);
                      },
                    ),
                  ),
                ),
              ),
            ),
          ),
        ),
      ),
    );
    return Stack(
      children: [
        Positioned.fill(child: grid),
        if (_editing case (final row, final column))
          Positioned.fromRect(
            rect: _at,
            child: CallbackShortcuts(
              bindings: {
                const SingleActivator(LogicalKeyboardKey.escape): () {
                  _finish(keep: false);
                  _focus.requestFocus();
                },
                for (final (meta, control) in const [(true, false), (false, true)])
                  SingleActivator(LogicalKeyboardKey.digit0, meta: meta, control: control): () {
                    _finish(keep: false);
                    _focus.requestFocus();
                    if (_range case final at?) widget.onEmpty?.call(at, Emptied.nothing);
                  },
                const SingleActivator(LogicalKeyboardKey.tab): () => _next(0, 1),
                const SingleActivator(LogicalKeyboardKey.tab, shift: true): () => _next(0, -1),
              },
              child: Material(
                color: theme.colorScheme.surface,
                shape: Border.all(color: theme.colorScheme.primary, width: 2),
                child: TextField(
                  key: ValueKey((row, column)),
                  controller: _field,
                  focusNode: _fieldFocus,
                  autocorrect: false,
                  enableSuggestions: false,
                  textAlignVertical: TextAlignVertical.center,
                  textAlign: widget.columns[column].numeric ? TextAlign.right : TextAlign.left,
                  style: const TextStyle(fontSize: 12.5),
                  decoration: InputDecoration(
                    isCollapsed: true,
                    border: InputBorder.none,
                    hintText: _had == null ? 'NULL' : null,
                    contentPadding: const EdgeInsets.symmetric(horizontal: 6),
                  ),
                  onSubmitted: (_) => _next(1, 0),
                ),
              ),
            ),
          ),
      ],
    );
  }

  /// Keeps what was typed and goes on to the cell beside it.
  void _next(int rows, int columns) {
    _finish();
    _focus.requestFocus();
    _move(rows, columns);
  }
}

class _GridBody extends LeafRenderObjectWidget {
  const _GridBody({
    super.key,
    required this.vertical,
    required this.horizontal,
    required this.columns,
    required this.widths,
    required this.rows,
    required this.rowHeight,
    required this.frozen,
    required this.read,
    required this.selected,
    required this.range,
    required this.drawn,
    required this.corner,
    required this.order,
    required this.revision,
    required this.edits,
    required this.editRevision,
    required this.colors,
    required this.onWiden,
  });

  final ViewportOffset vertical;
  final ViewportOffset horizontal;
  final List<ResultColumn> columns;
  final List<double> widths;
  final int rows;
  final double rowHeight;
  final int frozen;
  final WindowReader read;
  final (int, int)? selected;
  final CellRange? range;

  /// Up to where it is being drawn.
  final CellRange? drawn;

  /// Whether it has a corner to draw it by.
  final bool corner;
  final (int, bool)? order;
  final int revision;
  final Edits? edits;
  final int editRevision;
  final ColorScheme colors;

  /// The widths the contents need.
  final void Function(List<double>) onWiden;

  @override
  RenderObject createRenderObject(BuildContext context) => _RenderGrid(this);

  @override
  void updateRenderObject(BuildContext context, _RenderGrid renderObject) => renderObject.update(this);
}

/// A row ready to paint: a paragraph a cell, `null` for NULL.
class _Row {
  _Row(this.cells);
  final List<ui.Paragraph?> cells;
  void dispose() {
    for (final c in cells) {
      c?.dispose();
    }
  }
}

class _RenderGrid extends RenderBox {
  _RenderGrid(this._w);

  _GridBody _w;
  final _rows = SplayTreeMap<int, _Row>();
  List<ui.Paragraph> _heads = [];
  bool _again = false;

  /// Whether the widths fit the first rows.
  bool _measured = false;

  double get _headHeight => _w.rowHeight + 4;
  double get _gutter => math.max(44, '${_w.rows}'.length * 8.0 + 16);

  void update(_GridBody w) {
    final old = _w;
    _w = w;
    if (attached && (old.vertical != w.vertical || old.horizontal != w.horizontal)) {
      old.vertical.removeListener(markNeedsPaint);
      old.horizontal.removeListener(markNeedsPaint);
      w.vertical.addListener(markNeedsPaint);
      w.horizontal.addListener(markNeedsPaint);
    }
    if (!identical(old.columns, w.columns)) _measured = false;
    if (!identical(old.columns, w.columns) ||
        !identical(old.widths, w.widths) ||
        old.colors != w.colors ||
        old.revision != w.revision ||
        old.edits != w.edits ||
        old.editRevision != w.editRevision ||
        old.order != w.order ||
        w.rows < old.rows) {
      _clear();
    }
    if (old.rows != w.rows || !identical(old.widths, w.widths) || old.rowHeight != w.rowHeight) {
      markNeedsLayout();
    }
    markNeedsPaint();
  }

  void _clear() {
    for (final r in _rows.values) {
      r.dispose();
    }
    _rows.clear();
    for (final h in _heads) {
      h.dispose();
    }
    _heads = [];
  }

  @override
  void attach(PipelineOwner owner) {
    super.attach(owner);
    _w.vertical.addListener(markNeedsPaint);
    _w.horizontal.addListener(markNeedsPaint);
  }

  @override
  void detach() {
    _w.vertical.removeListener(markNeedsPaint);
    _w.horizontal.removeListener(markNeedsPaint);
    super.detach();
  }

  @override
  void dispose() {
    _clear();
    super.dispose();
  }

  @override
  bool hitTestSelf(Offset position) => true;

  @override
  bool get isRepaintBoundary => true;

  @override
  void performLayout() {
    size = constraints.biggest;
    final height = math.max(0.0, size.height - _headHeight);
    _w.vertical.applyViewportDimension(height);
    _w.vertical.applyContentDimensions(0, math.max(0, _w.rows * _w.rowHeight - height));
    final width = math.max(0.0, size.width - _gutter);
    _w.horizontal.applyViewportDimension(width);
    _w.horizontal.applyContentDimensions(0, math.max(0, _w.widths.fold(0.0, (a, b) => a + b) - width));
  }

  double _left(int column) {
    var x = _gutter;
    for (var i = 0; i < column; i++) {
      x += _w.widths[i];
    }
    return column < _w.frozen ? x : x - _w.horizontal.pixels;
  }

  /// Where a cell is, wide enough to type in and never outside the grid.
  Rect cellRect(int row, int column) {
    final width = math.min(math.max(_w.widths[column] + 1, 120.0), math.max(0.0, size.width - _gutter));
    final x = _left(column).clamp(_gutter, math.max(_gutter, size.width - width)).toDouble();
    return Rect.fromLTWH(x, _headHeight + row * _w.rowHeight - _w.vertical.pixels, width, _w.rowHeight + 1);
  }

  /// Where cells are, as far as they are in view.
  Rect rangeRect(CellRange r) {
    final y = _headHeight - _w.vertical.pixels;
    return Rect.fromLTRB(
      _left(r.left),
      y + r.top * _w.rowHeight,
      _left(r.right) + _w.widths[r.right],
      y + (r.bottom + 1) * _w.rowHeight,
    );
  }

  bool onCorner(Offset p) {
    final r = _w.range;
    if (!_w.corner || r == null || r.right >= _w.widths.length) return false;
    final at = rangeRect(r).bottomRight;
    return p.dx >= _gutter && p.dy >= _headHeight && (p.dx - at.dx).abs() <= 6 && (p.dy - at.dy).abs() <= 6;
  }

  /// How far to go on when the mouse is past the edge.
  (double, double) beyond(Offset p) {
    double past(double v, double from, double to) => v < from
        ? math.max(-60, v - from)
        : v > to
        ? math.min(60, v - to)
        : 0;
    return (past(p.dx, _gutter, size.width - 2), past(p.dy, _headHeight, size.height - 2));
  }

  /// The cell there, or the last one in that direction.
  (int, int)? nearest(Offset p) {
    if (_w.rows == 0 || _w.columns.isEmpty) return null;
    final x = p.dx.clamp(_gutter, size.width - 1), y = p.dy.clamp(_headHeight, size.height - 1);
    final row = ((y - _headHeight + _w.vertical.pixels) ~/ _w.rowHeight).clamp(0, _w.rows - 1);
    var column = 0;
    for (var i = 0; i < _w.columns.length; i++) {
      if (x >= _left(i)) column = i;
    }
    return (row, column);
  }

  int? headAt(Offset p) {
    if (p.dy >= _headHeight || p.dx < _gutter) return null;
    for (var i = 0; i < _w.columns.length; i++) {
      final x = _left(i);
      if (p.dx >= x && p.dx < x + _w.widths[i]) return i;
    }
    return null;
  }

  (int, int)? cellAt(Offset p) {
    if (p.dy < _headHeight || p.dx < _gutter) return null;
    final row = (p.dy - _headHeight + _w.vertical.pixels) ~/ _w.rowHeight;
    if (row >= _w.rows) return null;
    for (var i = 0; i < _w.columns.length; i++) {
      final x = _left(i);
      if (p.dx >= x && p.dx < x + _w.widths[i]) return (row, i);
    }
    return null;
  }

  ui.Paragraph _text(String s, double width, Color color, {bool right = false, bool strong = false}) {
    final b =
        ui.ParagraphBuilder(
            ui.ParagraphStyle(
              maxLines: 1,
              ellipsis: '…',
              fontSize: _w.rowHeight > 30 ? 14 : 12.5,
              fontWeight: strong ? FontWeight.w600 : FontWeight.w400,
              textAlign: right ? TextAlign.right : TextAlign.left,
            ),
          )
          ..pushStyle(ui.TextStyle(color: color, fontFeatures: const [ui.FontFeature.tabularFigures()]))
          ..addText(s);
    return b.build()..layout(ui.ParagraphConstraints(width: math.max(0, width - 16)));
  }

  /// Asks for wider columns: all by the first rows, those of numbers
  /// whenever one does not fit, as a number cut short reads as another.
  void _measure(RowWindow w) {
    List<double>? wider;
    for (var c = 0; c < w.columns; c++) {
      final numeric = _w.columns[c].numeric;
      if (_measured && !numeric) continue;
      var longest = _measured ? '' : _w.columns[c].name;
      for (var r = 0; r < w.rows; r++) {
        if (w.isMissing(r, c) || w.isNull(r, c)) continue;
        final t = w.text(r, c);
        if (t.length > longest.length) longest = t;
      }
      // Digits are equally wide; for texts the longest is close enough.
      if (longest.length * 6 < _w.widths[c] - 24) continue;
      final p = _text(longest, double.maxFinite, _w.colors.onSurface, strong: !_measured);
      final needed = math.min(p.maxIntrinsicWidth + 20, numeric ? 900.0 : 420.0);
      p.dispose();
      if (needed > _w.widths[c]) (wider ??= [..._w.widths])[c] = needed;
    }
    if (w.rows > 0) _measured = true;
    if (wider case final widths?) {
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (attached) _w.onWiden(widths);
      });
    }
  }

  ui.Paragraph? _changed(String? v, int c) => v == null
      ? null
      : _text(v.replaceAll('\n', '↵'), _w.widths[c], _w.colors.onTertiaryContainer, right: _w.columns[c].numeric);

  /// Reads the rows of [from, to) not held yet.
  void _fetch(int from, int to) {
    while (from < to && _rows.containsKey(from)) {
      from++;
    }
    while (to > from && _rows.containsKey(to - 1)) {
      to--;
    }
    if (from == to) return;
    final e = _w.edits;
    final received = e?.rows ?? _w.rows;
    if (e != null) {
      for (var r = math.max(from, received); r < to; r++) {
        _rows[r] = _Row([
          for (var c = 0; c < _w.columns.length; c++)
            !e.has(r, c)
                ? _text(e.canChange(c) ? 'default' : '', _w.widths[c], _w.colors.outline)
                : _changed(e.value(r, c), c),
        ]);
      }
      to = math.min(to, received);
      if (from >= to) return;
    }
    final w = _w.read(from, to - from);
    if (w == null) return;
    _measure(w);
    for (var r = 0; r < w.rows; r++) {
      if (_rows.containsKey(from + r)) continue;
      if (w.isMissing(r, 0)) {
        _again = true; // on its way from the disk
        continue;
      }
      _rows[from + r] = _Row([
        for (var c = 0; c < w.columns; c++)
          e != null && e.has(from + r, c)
              ? _changed(e.value(from + r, c), c)
              : w.isNull(r, c)
              ? null
              : _text(
                  // A grid's row is one line.
                  w.text(r, c).replaceAll('\n', '↵') + (w.isCut(r, c) ? '…' : ''),
                  _w.widths[c],
                  _w.colors.onSurface,
                  right: _w.columns[c].numeric,
                ),
      ]);
    }
    // Two screens around stay.
    final keep = (to - from) * 2 + 100;
    while (_rows.isNotEmpty && _rows.firstKey()! < from - keep) {
      _rows.remove(_rows.firstKey())!.dispose();
    }
    while (_rows.isNotEmpty && _rows.lastKey()! > to + keep) {
      _rows.remove(_rows.lastKey())!.dispose();
    }
  }

  @override
  void paint(PaintingContext context, Offset offset) {
    final canvas = context.canvas;
    final c = _w.colors;
    final h = _w.rowHeight;
    canvas.save();
    canvas.clipRect(offset & size);
    canvas.translate(offset.dx, offset.dy);
    canvas.drawRect(Offset.zero & size, Paint()..color = c.surface);
    final top = _w.vertical.pixels;
    final first = math.max(0, top ~/ h);
    final last = math.min(_w.rows, ((top + size.height - _headHeight) / h).ceil());
    _again = false;
    if (first < last && _w.columns.isNotEmpty) _fetch(first, last);
    final line = Paint()
      ..color = c.outlineVariant.withValues(alpha: 0.5)
      ..strokeWidth = 1;
    final wait = Paint()..color = c.onSurface.withValues(alpha: 0.08);
    final chosen = Paint()..color = c.primary.withValues(alpha: 0.14);
    final frozen = math.min(_w.frozen, _w.columns.length);

    void columns(int from, int to) {
      for (var i = from; i < to; i++) {
        final x = _left(i);
        final width = _w.widths[i];
        if (x + width < _gutter || x > size.width) continue;
        for (var r = first; r < last; r++) {
          final y = _headHeight + r * h - top;
          if (_w.edits case final e?) {
            final Color? back = e.isDeleted(r)
                ? c.errorContainer
                : e.isAdded(r) || e.has(r, i)
                ? c.tertiaryContainer
                : null;
            if (back != null) canvas.drawRect(Rect.fromLTWH(x, y, width, h), Paint()..color = back);
            if (e.isGiven(r, i)) {
              // By the query, not by hand: a corner turned down.
              final corner = Path()
                ..moveTo(x + width - 8, y)
                ..lineTo(x + width, y)
                ..lineTo(x + width, y + 8)
                ..close();
              canvas.drawPath(corner, Paint()..color = c.tertiary.withValues(alpha: 0.7));
            }
          }
          if (_w.selected == (r, i)) {
            canvas.drawRect(Rect.fromLTWH(x, y, width, h), Paint()..color = c.primaryContainer);
          } else if (_w.range?.has(r, i) ?? false) {
            canvas.drawRect(Rect.fromLTWH(x, y, width, h), chosen);
          }
          final row = _rows[r];
          if (row == null) {
            canvas.drawRRect(
              RRect.fromLTRBR(x + 8, y + h * 0.3, x + width * 0.7, y + h * 0.7, const Radius.circular(3)),
              wait,
            );
            continue;
          }
          final p = row.cells[i];
          if (p == null) {
            _null ??= _text('NULL', 80, c.outline);
            canvas.drawParagraph(_null!, Offset(x + 8, y + (h - _null!.height) / 2));
          } else {
            canvas.drawParagraph(p, Offset(x + 8, y + (h - p.height) / 2));
          }
        }
        canvas.drawLine(Offset(x + width, _headHeight), Offset(x + width, size.height), line);
      }
      if (_w.edits case final e?) {
        final strike = Paint()..color = c.error;
        for (var r = first; r < last; r++) {
          if (!e.isDeleted(r)) continue;
          final y = _headHeight + (r + 0.5) * h - top;
          canvas.drawLine(Offset(_gutter, y), Offset(size.width, y), strike);
        }
      }
    }

    void heads(int from, int to) {
      if (_heads.length != _w.columns.length) {
        _heads = [
          for (final (i, col) in _w.columns.indexed)
            _text(
              switch (_w.order) {
                (final at, final down) when at == i => '${down ? '▼' : '▲'} ${col.name}',
                _ => col.name,
              },
              _w.widths[i],
              c.onSurface,
              right: col.numeric,
              strong: true,
            ),
        ];
      }
      for (var i = from; i < to; i++) {
        final x = _left(i);
        if (x + _w.widths[i] < _gutter || x > size.width) continue;
        canvas.drawParagraph(_heads[i], Offset(x + 8, (_headHeight - _heads[i].height) / 2));
        canvas.drawLine(Offset(x + _w.widths[i], 0), Offset(x + _w.widths[i], _headHeight), line);
      }
    }

    columns(frozen, _w.columns.length);
    if (_w.range case final r? when r.right < _w.widths.length && (_w.corner || !r.single)) {
      final edge = Paint()
        ..color = c.primary
        ..style = PaintingStyle.stroke
        ..strokeWidth = 1.5;
      if (!r.single) canvas.drawRect(rangeRect(r), edge);
      if (_w.drawn case final d?) canvas.drawRect(rangeRect(d), edge);
      if (_w.corner) {
        final at = Rect.fromCenter(center: rangeRect(r).bottomRight, width: 7, height: 7);
        canvas.drawRect(at.inflate(1), Paint()..color = c.surface);
        canvas.drawRect(at, Paint()..color = c.primary);
      }
    }
    final head = Paint()..color = c.surfaceContainerHigh;
    canvas.drawRect(Rect.fromLTWH(0, 0, size.width, _headHeight), head);
    heads(frozen, _w.columns.length);
    if (frozen > 0) {
      final right = _left(frozen - 1) + _w.widths[frozen - 1];
      canvas.drawRect(Rect.fromLTRB(_gutter, _headHeight, right, size.height), Paint()..color = c.surface);
      canvas.drawRect(Rect.fromLTRB(_gutter, 0, right, _headHeight), head);
      columns(0, frozen);
      heads(0, frozen);
    }
    canvas.drawRect(Rect.fromLTWH(0, 0, _gutter, size.height), Paint()..color = c.surfaceContainer);
    for (var r = first; r < last; r++) {
      final y = _headHeight + r * h - top;
      if (y < _headHeight - h) continue;
      final p = _text('${r + 1}', _gutter, c.outline, right: true);
      canvas.save();
      canvas.clipRect(Rect.fromLTRB(0, _headHeight, _gutter, size.height));
      canvas.drawParagraph(p, Offset(8, y + (h - p.height) / 2));
      canvas.restore();
      p.dispose();
      canvas.drawLine(Offset(0, y + h), Offset(size.width, y + h), line);
    }
    canvas.drawRect(Rect.fromLTWH(0, 0, _gutter, _headHeight), head);
    canvas.restore();
    if (_again) {
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (attached) markNeedsPaint();
      });
      WidgetsBinding.instance.scheduleFrame();
    }
  }

  ui.Paragraph? _null;
}
