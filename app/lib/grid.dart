// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

/// A grid that paints what is visible and holds little more, whatever the
/// result's size.
library;

import 'dart:collection';
import 'dart:math' as math;
import 'dart:ui' as ui;

import 'package:flutter/gestures.dart';
import 'package:flutter/rendering.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import 'core.dart';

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
  (int, int)? _tapped;
  Duration _tappedAt = Duration.zero;

  double get _rowHeight => widget.touch ? 40 : 26;

  List<double> _initialWidths() => [
    for (final c in widget.columns) (math.max(c.name.length, c.numeric ? 9 : 16) * 8.0 + 24).clamp(72.0, 320.0),
  ];

  @override
  void didUpdateWidget(DataGrid old) {
    super.didUpdateWidget(old);
    if (!identical(old.columns, widget.columns)) {
      _widths = _initialWidths();
      _selected = null;
      if (_vertical.hasClients) _vertical.jumpTo(0);
      if (_horizontal.hasClients) _horizontal.jumpTo(0);
    } else if (old.revision != widget.revision) {
      _selected = null;
      if (_vertical.hasClients) _vertical.jumpTo(0);
    }
  }

  @override
  void dispose() {
    _vertical.dispose();
    _horizontal.dispose();
    _focus.dispose();
    super.dispose();
  }

  void _move(int rows, int columns) {
    if (widget.rows == 0 || widget.columns.isEmpty) return;
    final (r, c) = _selected ?? (0, 0);
    final row = (r + rows).clamp(0, widget.rows - 1);
    setState(() => _selected = (row, (c + columns).clamp(0, widget.columns.length - 1)));
    final p = _vertical.position;
    final top = row * _rowHeight;
    if (top < p.pixels) {
      _vertical.jumpTo(top);
    } else if (top + _rowHeight * 2 > p.pixels + p.viewportDimension) {
      _vertical.jumpTo(math.min(top + _rowHeight * 2 - p.viewportDimension, p.maxScrollExtent));
    }
  }

  KeyEventResult _key(FocusNode _, KeyEvent e) {
    if (e is KeyUpEvent) return KeyEventResult.ignored;
    final page = _vertical.hasClients ? _vertical.position.viewportDimension ~/ _rowHeight - 2 : 20;
    final k = e.logicalKey;
    final keys = HardwareKeyboard.instance;
    if (k == LogicalKeyboardKey.keyC && (keys.isMetaPressed || keys.isControlPressed)) {
      if (_selected case (final r, final c)) {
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
      _move(step.$1, step.$2);
      return KeyEventResult.handled;
    }
    if (k == LogicalKeyboardKey.enter && _selected != null) {
      widget.onOpen(_selected!.$1, _selected!.$2);
      return KeyEventResult.handled;
    }
    return KeyEventResult.ignored;
  }

  void _tap(PointerUpEvent? _, Offset at, _RenderGrid grid) {
    _focus.requestFocus();
    if (grid.headAt(at) case final column?) return widget.onSort?.call(column);
    final cell = grid.cellAt(at);
    final now = Duration(microseconds: DateTime.now().microsecondsSinceEpoch);
    if (cell != null && cell == _tapped && now - _tappedAt < kDoubleTapTimeout) {
      widget.onOpen(cell.$1, cell.$2);
    }
    _tapped = cell;
    _tappedAt = now;
    setState(() => _selected = cell);
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final key = GlobalObjectKey(this);
    return Focus(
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
                onLongPressStart: (d) {
                  final cell = (key.currentContext!.findRenderObject()! as _RenderGrid).cellAt(d.localPosition);
                  if (cell != null) widget.onOpen(cell.$1, cell.$2);
                },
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
                  order: widget.order,
                  revision: widget.revision,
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
    );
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
    required this.order,
    required this.revision,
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
  final (int, bool)? order;
  final int revision;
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

  /// Reads the rows of [from, to) not held yet.
  void _fetch(int from, int to) {
    while (from < to && _rows.containsKey(from)) {
      from++;
    }
    while (to > from && _rows.containsKey(to - 1)) {
      to--;
    }
    if (from == to) return;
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
          w.isNull(r, c)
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
    final frozen = math.min(_w.frozen, _w.columns.length);

    void columns(int from, int to) {
      for (var i = from; i < to; i++) {
        final x = _left(i);
        final width = _w.widths[i];
        if (x + width < _gutter || x > size.width) continue;
        for (var r = first; r < last; r++) {
          final y = _headHeight + r * h - top;
          if (_w.selected == (r, i)) {
            canvas.drawRect(Rect.fromLTWH(x, y, width, h), Paint()..color = c.primaryContainer);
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
