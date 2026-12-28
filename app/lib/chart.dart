// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

/// Charts: drawn once, onto the screen, into a picture or as SVG.
library;

import 'dart:convert';
import 'dart:math';
import 'dart:typed_data';
import 'dart:ui' as ui;

import 'package:material_ui/material_ui.dart';

/// What is compared, followed or related.
enum ChartKind {
  /// Side by side, the longest names: one lying bar each.
  bars,

  /// In their order: one standing bar each.
  columns,

  /// How it went.
  line,

  /// How two figures go together, a third as the dots' size.
  dots,
}

class ChartSeries {
  const ChartSeries(this.name, this.values);
  final String name;
  final List<double?> values;
}

class ChartSpec {
  const ChartSpec({
    required this.kind,
    required this.labels,
    required this.series,
    this.title = '',
    this.xs,
    this.sizes,
    this.xName = '',
    this.yName = '',
    this.log = false,
    this.told,
    this.marked,
    this.slots,
  });
  final ChartKind kind;
  final String title;

  /// Of each place along the first axis.
  final List<String> labels;
  final List<ChartSeries> series;

  /// Where each is along the first axis, for dots.
  final List<double?>? xs;
  final List<double?>? sizes;
  final String xName, yName;

  /// Both axes by powers of ten: dots only.
  final bool log;

  /// What the pointer is told of a place, instead of its values.
  final String Function(int i)? told;

  /// The one that is meant; the others step back.
  final int? marked;

  /// The series' colours by their place in the order: one keeps its own
  /// when others come and go.
  final List<int>? slots;

  int slot(int k) => (slots?[k] ?? k) % mostSeries;
}

/// The order keeps neighbours apart for the colour-blind too; a ninth hue is
/// not made up.
const _light = [0xFF257DE0, 0xFFF47230, 0xFF00B894, 0xFFF2A600, 0xFFEE7FAC, 0xFF008A17, 0xFF6A4CE2, 0xFFEC4647];
const _dark = [0xFF338CED, 0xFFE76624, 0xFF00A888, 0xFFD28E05, 0xFFE24D8B, 0xFF0AAC23, 0xFF9887EF, 0xFFEB6263];
const mostSeries = 8;

class ChartInk {
  const ChartInk(this.series, this.surface, this.text, this.quiet, this.grid, this.axis);
  final List<Color> series;
  final Color surface, text, quiet, grid, axis;

  static ChartInk of(Brightness b) => b == Brightness.dark
      ? ChartInk(
          [for (final c in _dark) Color(c)],
          const Color(0xFF191919),
          const Color(0xFFEFEFEF),
          const Color(0xFF9C9C9C),
          const Color(0xFF303030),
          const Color(0xFF474747),
        )
      : ChartInk(
          [for (final c in _light) Color(c)],
          const Color(0xFFFFFFFF),
          const Color(0xFF191919),
          const Color(0xFF666666),
          const Color(0xFFE7E7E7),
          const Color(0xFFC2C2C2),
        );
}

/// 1,284 as it is; 12.9K, 4.2M; small ones to three digits.
String figure(double v) {
  final a = v.abs();
  if (a == 0) return '0';
  for (final (n, s) in const [(1e12, 'T'), (1e9, 'G'), (1e6, 'M'), (1e4, 'K')]) {
    if (a >= n) {
      final d = v / (s == 'K' ? 1e3 : n);
      return '${_trim(d, d.abs() < 100 ? 1 : 0)}$s';
    }
  }
  if (a >= 100) return _trim(v, 0);
  if (a >= 1) return _trim(v, 2);
  if (a < 0.0001) return v.toStringAsExponential(1);
  return _trim(v, min(6, 2 - (log(a) / ln10).floor()));
}

String _trim(double v, int digits) {
  final s = v.toStringAsFixed(digits);
  return s.contains('.') ? s.replaceFirst(RegExp(r'\.?0+$'), '') : s;
}

/// Clean numbers from [from] to beyond [to], about [n] of them.
List<double> ticksOf(double from, double to, int n) {
  if (!(to > from)) (from, to) = (min(from, 0), max(max(to, 0), min(from, 0) + 1));
  final raw = (to - from) / max(1, n);
  final power = pow(10, (log(raw) / ln10).floor()).toDouble();
  final step = [1.0, 2.0, 2.5, 5.0, 10.0].map((s) => s * power).firstWhere((s) => s >= raw * 0.999);
  final first = (from / step).floor(), last = (to / step - 1e-9).ceil();
  return [for (var i = first; i <= last; i++) i * step];
}

/// Where the drawing goes: a canvas, SVG, or a page of a report.
abstract class ChartPen {
  void line(Offset a, Offset b, Color c, {double width = 1, bool dashed = false});
  void trace(List<Offset> points, Color c);
  void bar(Rect r, Color c, {required bool lying, required bool negative});
  void dot(Offset at, double r, Color c, Color ring, {double opacity = 1});
  void text(Offset at, String s, Color c, double size, {double align = 0, bool strong = false});
}

TextPainter _set(String s, Color c, double size, {bool strong = false, double? width}) => TextPainter(
  text: TextSpan(
    text: s,
    style: TextStyle(fontSize: size, color: c, fontWeight: strong ? FontWeight.w600 : FontWeight.w400, height: 1.2),
  ),
  textDirection: TextDirection.ltr,
  maxLines: 1,
  ellipsis: '…',
)..layout(maxWidth: width ?? double.infinity);

double _wide(String s, double size) {
  final p = _set(s, Colors.black, size);
  final w = p.width;
  p.dispose();
  return w;
}

/// [s] cut so that it is no wider than [most].
String _cut(String s, double size, double most) {
  if (_wide(s, size) <= most) return s;
  var (lo, hi) = (0, s.length);
  while (lo < hi) {
    final mid = (lo + hi + 1) ~/ 2;
    _wide('${s.substring(0, mid)}…', size) <= most ? lo = mid : hi = mid - 1;
  }
  return lo == 0 ? '' : '${s.substring(0, lo).trimRight()}…';
}

class _CanvasPen implements ChartPen {
  _CanvasPen(this.canvas);
  final Canvas canvas;

  @override
  void line(Offset a, Offset b, Color c, {double width = 1, bool dashed = false}) {
    final p = Paint()
      ..color = c
      ..strokeWidth = width;
    if (!dashed) return canvas.drawLine(a, b, p);
    final way = (b - a).distance, step = (b - a) / max(1, way);
    for (var d = 0.0; d < way; d += 10) {
      canvas.drawLine(a + step * d, a + step * min(way, d + 6), p);
    }
  }

  @override
  void trace(List<Offset> points, Color c) {
    if (points.isEmpty) return;
    canvas.drawPath(
      Path()..addPolygon(points, false),
      Paint()
        ..color = c
        ..style = PaintingStyle.stroke
        ..strokeWidth = 2
        ..strokeJoin = StrokeJoin.round
        ..strokeCap = StrokeCap.round,
    );
  }

  @override
  void bar(Rect r, Color c, {required bool lying, required bool negative}) {
    final e = Radius.circular(min(4, min(r.width, r.height) / 2));
    final end = switch ((lying, negative)) {
      (true, false) => BorderRadius.only(topRight: e, bottomRight: e),
      (true, true) => BorderRadius.only(topLeft: e, bottomLeft: e),
      (false, false) => BorderRadius.only(topLeft: e, topRight: e),
      (false, true) => BorderRadius.only(bottomLeft: e, bottomRight: e),
    };
    canvas.drawRRect(end.toRRect(r), Paint()..color = c);
  }

  @override
  void dot(Offset at, double r, Color c, Color ring, {double opacity = 1}) => canvas
    ..drawCircle(at, r + 2, Paint()..color = ring)
    ..drawCircle(at, r, Paint()..color = c.withValues(alpha: opacity));

  @override
  void text(Offset at, String s, Color c, double size, {double align = 0, bool strong = false}) {
    final p = _set(s, c, size, strong: strong);
    p.paint(canvas, at - Offset(p.width * align, 0));
    p.dispose();
  }
}

class _SvgPen implements ChartPen {
  final out = StringBuffer();

  static String _n(double v) => _trim(v, 2);
  static String _c(Color c) => '#${(c.toARGB32() & 0xFFFFFF).toRadixString(16).padLeft(6, '0')}';

  @override
  void line(Offset a, Offset b, Color c, {double width = 1, bool dashed = false}) => out.writeln(
    '<line x1="${_n(a.dx)}" y1="${_n(a.dy)}" x2="${_n(b.dx)}" y2="${_n(b.dy)}" stroke="${_c(c)}" '
    'stroke-width="${_n(width)}"${dashed ? ' stroke-dasharray="6 4"' : ''}/>',
  );

  @override
  void trace(List<Offset> points, Color c) => out.writeln(
    '<polyline points="${points.map((p) => '${_n(p.dx)},${_n(p.dy)}').join(' ')}" fill="none" '
    'stroke="${_c(c)}" stroke-width="2" stroke-linejoin="round" stroke-linecap="round"/>',
  );

  @override
  void bar(Rect r, Color c, {required bool lying, required bool negative}) {
    final e = min(4.0, min(r.width, r.height) / 2);
    // From the base, around the far end, and back.
    String at(double x, double y) => '${_n(x)} ${_n(y)}';
    final d = switch ((lying, negative)) {
      (true, false) =>
        'M${at(r.left, r.top)} L${at(r.right - e, r.top)} Q${at(r.right, r.top)} ${at(r.right, r.top + e)} '
            'L${at(r.right, r.bottom - e)} Q${at(r.right, r.bottom)} ${at(r.right - e, r.bottom)} L${at(r.left, r.bottom)}Z',
      (true, true) =>
        'M${at(r.right, r.top)} L${at(r.left + e, r.top)} Q${at(r.left, r.top)} ${at(r.left, r.top + e)} '
            'L${at(r.left, r.bottom - e)} Q${at(r.left, r.bottom)} ${at(r.left + e, r.bottom)} L${at(r.right, r.bottom)}Z',
      (false, false) =>
        'M${at(r.left, r.bottom)} L${at(r.left, r.top + e)} Q${at(r.left, r.top)} ${at(r.left + e, r.top)} '
            'L${at(r.right - e, r.top)} Q${at(r.right, r.top)} ${at(r.right, r.top + e)} L${at(r.right, r.bottom)}Z',
      (false, true) =>
        'M${at(r.left, r.top)} L${at(r.left, r.bottom - e)} Q${at(r.left, r.bottom)} ${at(r.left + e, r.bottom)} '
            'L${at(r.right - e, r.bottom)} Q${at(r.right, r.bottom)} ${at(r.right, r.bottom - e)} L${at(r.right, r.top)}Z',
    };
    out.writeln('<path d="$d" fill="${_c(c)}"/>');
  }

  @override
  void dot(Offset at, double r, Color c, Color ring, {double opacity = 1}) => out.writeln(
    '<circle cx="${_n(at.dx)}" cy="${_n(at.dy)}" r="${_n(r)}" fill="${_c(c)}" fill-opacity="${_n(opacity)}" '
    'stroke="${_c(ring)}" stroke-width="2"/>',
  );

  @override
  void text(Offset at, String s, Color c, double size, {double align = 0, bool strong = false}) => out.writeln(
    '<text x="${_n(at.dx)}" y="${_n(at.dy + size)}" fill="${_c(c)}" font-size="${_n(size)}"'
    '${strong ? ' font-weight="600"' : ''}${align == 0
        ? ''
        : align == 1
        ? ' text-anchor="end"'
        : ' text-anchor="middle"'}>'
    '${const HtmlEscape(HtmlEscapeMode.element).convert(s)}</text>',
  );
}

typedef Stroke = void Function(ChartPen pen);

/// Keeps the strokes, to be made with another pen: also where letters cannot
/// be measured.
class _Tape implements ChartPen {
  final strokes = <Stroke>[];

  @override
  void line(Offset a, Offset b, Color c, {double width = 1, bool dashed = false}) =>
      strokes.add((p) => p.line(a, b, c, width: width, dashed: dashed));

  @override
  void trace(List<Offset> points, Color c) => strokes.add((p) => p.trace(points, c));

  @override
  void bar(Rect r, Color c, {required bool lying, required bool negative}) =>
      strokes.add((p) => p.bar(r, c, lying: lying, negative: negative));

  @override
  void dot(Offset at, double r, Color c, Color ring, {double opacity = 1}) =>
      strokes.add((p) => p.dot(at, r, c, ring, opacity: opacity));

  @override
  void text(Offset at, String s, Color c, double size, {double align = 0, bool strong = false}) =>
      strokes.add((p) => p.text(at, s, c, size, align: align, strong: strong));
}

/// A mark, for the pointer: where, of which place and series.
typedef ChartMark = ({Rect at, int i, int series});

const _small = 11.0;

/// Draws [s] into [size]; its marks.
List<ChartMark> _draw(ChartPen pen, Size size, ChartSpec s, ChartInk ink, {int? over}) {
  final marks = <ChartMark>[];
  final n = s.labels.length;
  if (n == 0 || s.series.isEmpty || size.width < 80 || size.height < 60) return marks;
  var top = 8.0;
  if (s.title.isNotEmpty) {
    pen.text(Offset(12, top), _cut(s.title, 14, size.width - 24), ink.text, 14, strong: true);
    top += 24;
  }
  Color of(int k) => ink.series[s.slot(k)];
  if (s.series.length > 1) {
    var x = 12.0;
    for (final (k, one) in s.series.indexed) {
      final name = _cut(one.name, _small, size.width - 48);
      final w = _wide(name, _small) + 34;
      if (x > 12 && x + w > size.width) {
        x = 12;
        top += 18;
      }
      s.kind == ChartKind.line
          ? pen.line(Offset(x, top + 7), Offset(x + 12, top + 7), of(k), width: 2)
          : pen.bar(Rect.fromLTWH(x, top + 2, 10, 10), of(k), lying: false, negative: false);
      pen.text(Offset(x + 17, top), name, ink.quiet, _small);
      x += w;
    }
    top += 22;
  }
  final values = [
    for (final one in s.series)
      for (final v in one.values)
        if (v != null && v.isFinite) v,
  ];
  if (values.isEmpty) return marks;
  final low = values.reduce(min), high = values.reduce(max);
  Color toned(int k, int i) => s.marked != null && s.marked != i ? ink.axis : of(k);

  if (s.kind == ChartKind.bars) {
    final names = min(size.width * 0.38, s.labels.fold<double>(0, (w, l) => max(w, _wide(l, _small + 1))) + 12);
    final room = 12 + figureRoom(values);
    final ticks = ticksOf(min(0, low), max(0, high), 4);
    final left = 12 + names, width = max(10.0, size.width - left - room);
    double x(double v) => left + (v - ticks.first) / (ticks.last - ticks.first) * width;
    final slot = min(34.0 * s.series.length, (size.height - top - 8) / n);
    final gap = min(8.0, slot * 0.3), thick = min(24.0, (slot - gap) / s.series.length);
    for (var i = 0; i < n; i++) {
      final y = top + i * slot;
      if (slot >= 12) {
        final label = _cut(s.labels[i], _small + 1, names - 10);
        pen.text(Offset(left - 10, y + slot / 2 - 8), label, ink.text, _small + 1, align: 1);
      }
      for (final (k, one) in s.series.indexed) {
        final v = one.values[i];
        if (v == null || !v.isFinite) continue;
        final from = x(0), to = x(v), at = y + gap / 2 + k * thick;
        final r = Rect.fromLTRB(min(from, to), at, max(max(from, to), min(from, to) + 1), at + max(1, thick - 2));
        pen.bar(r, over == i ? Color.lerp(toned(k, i), ink.text, 0.2)! : toned(k, i), lying: true, negative: v < 0);
        if (thick >= 12) {
          pen.text(Offset(r.right + 5, at + (thick - 2) / 2 - 7), figure(v), ink.quiet, _small);
        }
        marks.add((at: Rect.fromLTRB(0, at, size.width, at + thick), i: i, series: k));
      }
    }
    pen.line(Offset(x(0), top), Offset(x(0), top + n * slot), ink.axis);
    return marks;
  }

  final dots = s.kind == ChartKind.dots;
  double lg(double v) => log(max(v, 1e-6)) / ln10;
  double inner(double v) => s.log ? lg(v) : v;
  final List<double> ticks;
  if (s.log) {
    final positive = values.where((v) => v > 0);
    final (a, b) = positive.isEmpty ? (0.1, 1.0) : (positive.reduce(min), positive.reduce(max));
    ticks = [for (var p = lg(a).floor(); p <= max(lg(b).ceil(), lg(a).floor() + 1); p++) p.toDouble()];
  } else {
    // Bars stand on zero; a line may leave it, when it is far from it.
    final near = low <= 0 || !(s.kind == ChartKind.line || dots) || low < (high - low) * 2;
    ticks = ticksOf(near ? min(0, low) : low, max(near ? 0 : low, high), max(2, (size.height / 60).floor()));
  }
  String tick(double t) => figure(s.log ? pow(10, t).toDouble() : t);
  final left = 14 + ticks.fold<double>(0, (w, t) => max(w, _wide(tick(t), _small)));
  final right = size.width - 16;
  if (s.yName.isNotEmpty) {
    pen.text(Offset(12, top), _cut(s.yName, _small, size.width - 24), ink.quiet, _small);
    top += 18;
  }
  top += 6;
  final bottom = size.height - 26 - (s.xName.isEmpty ? 0 : 16);
  if (bottom - top < 20) return marks;
  double y(double v) => bottom - (inner(v) - ticks.first) / (ticks.last - ticks.first) * (bottom - top);
  for (final t in ticks) {
    final at = bottom - (t - ticks.first) / (ticks.last - ticks.first) * (bottom - top);
    pen.line(Offset(left, at), Offset(right, at), t == 0 && !s.log ? ink.axis : ink.grid);
    pen.text(Offset(left - 6, at - 7), tick(t), ink.quiet, _small, align: 1);
  }
  if (s.xName.isNotEmpty) {
    final name = _cut(s.xName, _small, right - left);
    pen.text(Offset((left + right) / 2, size.height - 17), name, ink.quiet, _small, align: 0.5);
  }

  if (dots) {
    final xs = [
      for (final v in s.xs!)
        if (v != null && v.isFinite && (!s.log || v > 0)) v,
    ];
    if (xs.isEmpty) return marks;
    final (a, b) = (xs.reduce(min), xs.reduce(max));
    final along = s.log
        ? [for (var p = lg(a).floor(); p <= max(lg(b).ceil(), lg(a).floor() + 1); p++) p.toDouble()]
        : ticksOf(a > 0 && a < (b - a) * 2 ? 0 : a, b, max(2, (size.width / 110).floor()));
    double x(double v) => left + 8 + (inner(v) - along.first) / (along.last - along.first) * (right - left - 24);
    var free = double.negativeInfinity;
    for (final t in along) {
      final at = left + 8 + (t - along.first) / (along.last - along.first) * (right - left - 24);
      final half = _wide(tick(t), _small) / 2;
      if (at - half < free) continue;
      free = at + half + 8;
      pen.text(Offset(at, bottom + 6), tick(t), ink.quiet, _small, align: 0.5);
    }
    final largest = (s.sizes ?? const []).fold(0.0, (m, v) => max(m, v ?? 0));
    final all = <(double, Offset, int, int)>[];
    for (final (k, one) in s.series.indexed) {
      for (var i = 0; i < n; i++) {
        final (vx, vy) = (s.xs![i], one.values[i]);
        if (vx == null || vy == null || s.log && (vx <= 0 || vy <= 0)) continue;
        // By area: twice as much looks twice as much.
        final r = largest <= 0 ? 4.0 : 4 + 18 * sqrt(max(0, s.sizes![i] ?? 0) / largest);
        all.add((r, Offset(x(vx), y(vy)), i, k));
      }
    }
    // The large ones below, so that none is hidden.
    all.sort((a, b) => b.$1.compareTo(a.$1));
    for (final (r, at, i, k) in all) {
      pen.dot(at, over == i ? r + 1 : r, toned(k, i), ink.surface, opacity: over == i ? 1 : 0.85);
      marks.add((at: Rect.fromCircle(center: at, radius: max(12, r + 2)), i: i, series: k));
    }
    return marks;
  }

  final slot = (right - left) / n;
  double middle(int i) =>
      s.kind == ChartKind.line && n > 1 ? left + 4 + i * (right - left - 8) / (n - 1) : left + (i + 0.5) * slot;
  // As many names as fit without touching.
  var free = double.negativeInfinity;
  for (var i = 0; i < n; i++) {
    final name = _cut(s.labels[i], _small, max(70, slot - 6));
    final w = _wide(name, _small);
    final at = middle(i).clamp(w / 2 + 2, max(w / 2 + 2, size.width - w / 2 - 2)).toDouble();
    if (at - w / 2 < free) continue;
    free = at + w / 2 + 10;
    pen.text(Offset(at, bottom + 6), name, ink.quiet, _small, align: 0.5);
  }
  if (s.kind == ChartKind.columns) {
    final group = min(slot * 0.75, 24.0 * s.series.length), thick = group / s.series.length;
    for (var i = 0; i < n; i++) {
      for (final (k, one) in s.series.indexed) {
        final v = one.values[i];
        if (v == null || !v.isFinite) continue;
        final from = middle(i) - group / 2 + k * thick, zero = y(0.0.clamp(ticks.first, ticks.last)), to = y(v);
        final w = max(1.0, thick > 5 && s.series.length > 1 ? thick - 2 : thick);
        final r = Rect.fromLTRB(from, min(zero, to), from + w, max(max(zero, to), min(zero, to) + 1));
        pen.bar(r, over == i ? Color.lerp(toned(k, i), ink.text, 0.2)! : toned(k, i), lying: false, negative: v < 0);
      }
      marks.add((at: Rect.fromLTRB(middle(i) - slot / 2, top, middle(i) + slot / 2, bottom), i: i, series: 0));
    }
    return marks;
  }
  if (over != null) pen.line(Offset(middle(over), top), Offset(middle(over), bottom), ink.axis);
  for (final (k, one) in s.series.indexed) {
    var part = <Offset>[];
    void end() {
      part.length == 1 ? pen.dot(part.single, 3, of(k), ink.surface) : pen.trace(part, of(k));
      part = [];
    }

    for (var i = 0; i < n; i++) {
      final v = one.values[i];
      if (v == null || !v.isFinite) {
        if (part.isNotEmpty) end();
      } else {
        part.add(Offset(middle(i), y(v)));
      }
    }
    if (part.isNotEmpty) end();
    if (over case final i? when one.values[i] != null) {
      pen.dot(Offset(middle(i), y(one.values[i]!)), 4, of(k), ink.surface);
    }
  }
  final half = n > 1 ? (right - left) / (n - 1) / 2 : (right - left) / 2;
  for (var i = 0; i < n; i++) {
    marks.add((at: Rect.fromLTRB(middle(i) - half, top, middle(i) + half, bottom), i: i, series: 0));
  }
  return marks;
}

/// The room the figures at the ends of the bars take.
double figureRoom(Iterable<double> values) => values.fold(0.0, (w, v) => max(w, _wide(figure(v), _small))) + 4;

List<Stroke> chartStrokes(ChartSpec s, Size size) {
  final tape = _Tape();
  _draw(tape, size, s, ChartInk.of(Brightness.light));
  return tape.strokes;
}

String chartSvg(ChartSpec s, Size size, {Brightness brightness = Brightness.light}) {
  final (pen, ink) = (_SvgPen(), ChartInk.of(brightness));
  _draw(pen, size, s, ink);
  final (w, h) = (size.width.round(), size.height.round());
  return '<svg xmlns="http://www.w3.org/2000/svg" width="$w" height="$h" viewBox="0 0 $w $h" '
      'font-family="system-ui, -apple-system, Segoe UI, sans-serif">\n'
      '<rect width="$w" height="$h" fill="${_SvgPen._c(ink.surface)}"/>\n${pen.out}</svg>\n';
}

/// [scale] times as many dots as [size] has.
Future<Uint8List> chartPng(ChartSpec s, Size size, {Brightness brightness = Brightness.light, double scale = 2}) async {
  final (r, ink) = (ui.PictureRecorder(), ChartInk.of(brightness));
  final canvas = Canvas(r)
    ..scale(scale)
    ..drawRect(Offset.zero & size, Paint()..color = ink.surface);
  _draw(_CanvasPen(canvas), size, s, ink);
  final picture = r.endRecording();
  final image = await picture.toImage((size.width * scale).round(), (size.height * scale).round());
  final bytes = await image.toByteData(format: ui.ImageByteFormat.png);
  picture.dispose();
  image.dispose();
  return bytes!.buffer.asUint8List();
}

class Chart extends StatefulWidget {
  const Chart(this.spec, {super.key, this.onTap});
  final ChartSpec spec;

  /// Of the place tapped.
  final void Function(int i)? onTap;

  @override
  State<Chart> createState() => _ChartState();
}

class _ChartState extends State<Chart> {
  List<ChartMark> _marks = [];
  int? _over;
  Offset _at = Offset.zero;

  ChartMark? _find(Offset p) {
    final near = [
      for (final m in _marks)
        if (m.at.contains(p)) m,
    ];
    if (near.isEmpty) return null;
    return near.reduce((a, b) => (a.at.center - p).distance <= (b.at.center - p).distance ? a : b);
  }

  void _point(Offset p) {
    final i = _find(p)?.i;
    if (i == null && _over == null) return;
    setState(() {
      _over = i;
      _at = p;
    });
  }

  Widget _told(ChartInk ink, int i) {
    final s = widget.spec;
    return Column(
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        if (s.told case final f?)
          Text(
            f(i),
            maxLines: 8,
            overflow: TextOverflow.ellipsis,
            style: TextStyle(fontSize: 12, color: ink.text),
          )
        else ...[
          Text(
            s.labels[i],
            maxLines: 2,
            overflow: TextOverflow.ellipsis,
            style: TextStyle(fontSize: 11, color: ink.quiet),
          ),
          if (s.xs?[i] case final x?) Text('${s.xName}: ${figure(x)}', style: TextStyle(fontSize: 12, color: ink.text)),
          for (final (k, one) in s.series.indexed)
            if (one.values[i] case final v?)
              Row(
                mainAxisSize: MainAxisSize.min,
                children: [
                  Container(width: 10, height: 2, color: ink.series[s.slot(k)]),
                  const SizedBox(width: 6),
                  Text(
                    figure(v),
                    style: TextStyle(fontSize: 12, fontWeight: FontWeight.w600, color: ink.text),
                  ),
                  const SizedBox(width: 6),
                  Flexible(
                    child: Text(
                      one.name,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: TextStyle(fontSize: 12, color: ink.quiet),
                    ),
                  ),
                ],
              ),
        ],
      ],
    );
  }

  @override
  Widget build(BuildContext context) {
    final ink = ChartInk.of(Theme.of(context).brightness);
    final s = widget.spec;
    if (_over != null && _over! >= s.labels.length) _over = null;
    return LayoutBuilder(
      builder: (context, box) => MouseRegion(
        cursor: widget.onTap != null && _over != null ? SystemMouseCursors.click : MouseCursor.defer,
        onHover: (e) => _point(e.localPosition),
        onExit: (_) => setState(() => _over = null),
        child: GestureDetector(
          behavior: HitTestBehavior.opaque,
          onTapDown: (d) => _point(d.localPosition),
          onTap: () => _over == null ? null : widget.onTap?.call(_over!),
          child: Stack(
            clipBehavior: Clip.hardEdge,
            children: [
              Positioned.fill(
                child: Semantics(
                  label: '${s.title} ${s.series.map((x) => x.name).join(', ')}',
                  child: CustomPaint(painter: _ChartPainter(s, ink, _over, (m) => _marks = m)),
                ),
              ),
              if (_over case final i?)
                Positioned(
                  left: _at.dx < box.maxWidth / 2 ? _at.dx + 14 : null,
                  right: _at.dx < box.maxWidth / 2 ? null : box.maxWidth - _at.dx + 14,
                  top: _at.dy < box.maxHeight / 2 ? _at.dy + 10 : null,
                  bottom: _at.dy < box.maxHeight / 2 ? null : box.maxHeight - _at.dy + 10,
                  child: IgnorePointer(
                    child: ConstrainedBox(
                      constraints: BoxConstraints(maxWidth: max(60, min(320, max(_at.dx, box.maxWidth - _at.dx) - 18))),
                      child: Material(
                        elevation: 3,
                        color: ink.surface,
                        borderRadius: BorderRadius.circular(6),
                        child: Padding(
                          padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 7),
                          child: _told(ink, i),
                        ),
                      ),
                    ),
                  ),
                ),
            ],
          ),
        ),
      ),
    );
  }
}

class _ChartPainter extends CustomPainter {
  _ChartPainter(this.spec, this.ink, this.over, this.drawn);
  final ChartSpec spec;
  final ChartInk ink;
  final int? over;
  final void Function(List<ChartMark>) drawn;

  @override
  void paint(Canvas canvas, Size size) => drawn(_draw(_CanvasPen(canvas), size, spec, ink, over: over));

  @override
  bool shouldRepaint(_ChartPainter old) => old.spec != spec || old.over != over || old.ink.surface != ink.surface;
}
