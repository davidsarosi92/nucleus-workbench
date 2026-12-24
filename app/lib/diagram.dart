// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

/// The schema as a picture: its tables and what refers to what. The core
/// places the tables; they can be moved, and the places are kept. Saved as
/// SVG or PNG.
library;

import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:math';
import 'dart:ui' as ui;

import 'package:file_selector/file_selector.dart';
import 'package:flutter/foundation.dart';
import 'package:flutter/gestures.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import 'compare.dart';
import 'core.dart';
import 'design.dart';
import 'export.dart';
import 'model.dart';
import 'status_bar.dart';
import 'words.dart';

part 'designer.dart';

const _head = 30.0;
const _line = 20.0;

class DiagramTable {
  DiagramTable(this.table, this.columns);
  final DbTable table;

  /// Those shown.
  final List<({String name, String type, bool key, bool refers})> columns;
  Offset place = Offset.zero;
  Size size = Size.zero;
  Rect get rect => place & size;
  List<TextPainter>? _texts;

  /// The middle of a column's line; of the head where it is not shown.
  double lineOf(String column) {
    final i = columns.indexWhere((c) => c.name == column);
    return place.dy + (i < 0 ? _head / 2 : _head + 4 + (i + 0.5) * _line);
  }
}

/// [one]: a row there is referred to by one here at most.
typedef Relation = ({int from, int to, List<String> columns, List<String> toColumns, bool one});

/// The colours of a picture.
class DiagramColors {
  DiagramColors(ColorScheme c)
    : paper = c.surface,
      box = c.surfaceContainerLow,
      head = c.secondaryContainer,
      onHead = c.onSecondaryContainer,
      text = c.onSurface,
      faint = c.outline,
      line = c.outline,
      strong = c.primary;
  final Color paper, box, head, onHead, text, faint, line, strong;
}

/// The tables in their places: drawn on the screen, and into files.
class Drawing {
  Drawing(this.tables, this.relations);
  final List<DiagramTable> tables;
  final List<Relation> relations;

  static const _font = TextStyle(fontSize: 12, height: 1.2);

  static TextPainter _text(String s, TextStyle style, {double width = double.infinity, int lines = 1}) => TextPainter(
    text: TextSpan(text: s, style: style),
    textDirection: TextDirection.ltr,
    maxLines: lines,
    ellipsis: '…',
  )..layout(maxWidth: width);

  /// As large as what is in them.
  void measure() {
    for (final t in tables) {
      var w = _text(t.table.name, _font.copyWith(fontWeight: FontWeight.w600)).width + 24;
      for (final c in t.columns) {
        w = max(w, _text(c.name, _font).width + min(_text(c.type, _font).width, 120) + 52);
      }
      t.size = Size(w.clamp(110, 340).ceilToDouble(), _head + (t.columns.isEmpty ? 0 : t.columns.length * _line + 8));
    }
  }

  Rect get bounds =>
      tables.isEmpty ? Rect.zero : tables.map((t) => t.rect).reduce((a, b) => a.expandToInclude(b)).inflate(24);

  /// From the column that refers to the one referred to: start, end, and
  /// to which side the line leaves each.
  (Offset, Offset, double, double) ends(Relation r) {
    final a = tables[r.from], b = tables[r.to];
    final ay = a.lineOf(r.columns.first), by = b.lineOf(r.toColumns.first);
    if (r.from != r.to && b.rect.right + 24 <= a.rect.left) {
      return (Offset(a.rect.left, ay), Offset(b.rect.right, by), -1, 1);
    }
    if (r.from != r.to && a.rect.right + 24 <= b.rect.left) {
      return (Offset(a.rect.right, ay), Offset(b.rect.left, by), 1, -1);
    }
    return (Offset(a.rect.right, ay), Offset(b.rect.right, by), 1, 1);
  }

  /// How far the curve's handles stand out.
  static double _reach(Offset a, Offset b, double sa, double sb) =>
      sa == sb ? 40 + (a.dy - b.dy).abs() * 0.15 : max(30, (a.dx - b.dx).abs() / 2);

  void paint(Canvas canvas, DiagramColors c, {Rect? seen, double scale = 1, int? chosen}) {
    final near = {
      if (chosen != null) ...{
        chosen,
        for (final r in relations)
          if (r.from == chosen) r.to else if (r.to == chosen) r.from,
      },
    };
    final pen = Paint()..style = PaintingStyle.stroke;
    for (final strong in [false, true]) {
      for (final r in relations) {
        if ((r.from == chosen || r.to == chosen) != strong) continue;
        final (a, b, sa, sb) = ends(r);
        final reach = _reach(a, b, sa, sb);
        if (seen != null && !seen.overlaps(Rect.fromPoints(a, b).inflate(reach + 2))) continue;
        pen
          ..color = strong ? c.strong : c.line.withValues(alpha: chosen == null ? 0.8 : 0.25)
          ..strokeWidth = (strong ? 2 : 1.2) / min(scale, 1);
        canvas.drawPath(
          Path()
            ..moveTo(a.dx, a.dy)
            ..cubicTo(a.dx + sa * reach, a.dy, b.dx + sb * reach, b.dy, b.dx, b.dy),
          pen,
        );
        if (scale < 0.4) continue;
        // Many here or one, one there.
        final foot = a.translate(sa * 9, 0);
        if (r.one) {
          canvas.drawLine(a.translate(sa * 7, -5), a.translate(sa * 7, 5), pen);
        } else {
          canvas
            ..drawLine(foot, a.translate(0, -5), pen)
            ..drawLine(foot, a.translate(0, 5), pen);
        }
        canvas.drawLine(b.translate(sb * 7, -5), b.translate(sb * 7, 5), pen);
      }
    }
    for (final (i, t) in tables.indexed) {
      if (seen != null && !seen.overlaps(t.rect)) continue;
      final faded = chosen != null && !near.contains(i);
      if (faded) canvas.saveLayer(t.rect.inflate(2), Paint()..color = const Color(0x66000000));
      _table(canvas, t, c, scale, strong: i == chosen);
      if (faded) canvas.restore();
    }
  }

  void _table(Canvas canvas, DiagramTable t, DiagramColors c, double scale, {required bool strong}) {
    final box = RRect.fromRectAndRadius(t.rect, const Radius.circular(6));
    canvas.drawRRect(box, Paint()..color = c.box);
    if (scale < 0.4) {
      // From afar: only the name, as large as it can be read.
      canvas.drawRRect(box, Paint()..color = c.head);
      final large = min(11 / scale, 44.0);
      final full = _text(t.table.name, TextStyle(fontSize: large));
      // On one line, smaller where it has to be.
      final fits = (t.size.width - 10) / full.width;
      full.dispose();
      final name = _text(
        t.table.name,
        TextStyle(fontSize: large * fits.clamp(0.55, 1.0), color: c.onHead, height: 1.1),
        width: t.size.width - 8,
      );
      name.paint(canvas, t.rect.center - Offset(name.width / 2, name.height / 2));
      name.dispose();
    } else {
      final texts = t._texts ??= [
        _text(
          t.table.name,
          _font.copyWith(fontWeight: FontWeight.w600, color: c.onHead),
          width: t.size.width - 20,
        ),
        for (final l in t.columns) ...[
          _text(l.name, _font.copyWith(color: c.text, fontWeight: l.key ? FontWeight.w600 : null), width: 250),
          _text(l.type, _font.copyWith(color: c.faint, fontSize: 11), width: 120),
        ],
      ];
      canvas
        ..save()
        ..clipRRect(box)
        ..drawRect(Rect.fromLTWH(t.place.dx, t.place.dy, t.size.width, _head), Paint()..color = c.head);
      texts[0].paint(canvas, t.place + const Offset(10, 8));
      for (final (i, l) in t.columns.indexed) {
        final y = t.place.dy + _head + 4 + i * _line;
        if (l.key || l.refers) {
          canvas.drawCircle(
            Offset(t.place.dx + 12, y + _line / 2),
            3.2,
            Paint()
              ..color = c.strong
              ..strokeWidth = 1.4
              ..style = l.key ? PaintingStyle.fill : PaintingStyle.stroke,
          );
        }
        texts[1 + i * 2].paint(canvas, Offset(t.place.dx + 22, y + 3));
        final type = texts[2 + i * 2];
        type.paint(canvas, Offset(t.rect.right - 10 - type.width, y + 3));
      }
      canvas.restore();
    }
    canvas.drawRRect(
      box,
      Paint()
        ..style = PaintingStyle.stroke
        ..color = strong ? c.strong : c.line.withValues(alpha: 0.6)
        ..strokeWidth = (strong ? 2.5 : 1) / min(scale, 1),
    );
  }

  /// Texts are made for one set of colours and columns.
  void forget() {
    for (final t in tables) {
      t._texts?.forEach((p) => p.dispose());
      t._texts = null;
    }
  }

  String svg(DiagramColors c) {
    String hex(Color c) => '#${(c.toARGB32() & 0xFFFFFF).toRadixString(16).padLeft(6, '0')}';
    String plain(String s) =>
        s.replaceAll('&', '&amp;').replaceAll('<', '&lt;').replaceAll('>', '&gt;').replaceAll('"', '&quot;');
    String n(double v) => v.toStringAsFixed(1);
    final b = bounds, out = StringBuffer();
    out
      ..writeln('<?xml version="1.0" encoding="UTF-8"?>')
      ..writeln(
        '<svg xmlns="http://www.w3.org/2000/svg" width="${n(b.width)}" height="${n(b.height)}" '
        'viewBox="${n(b.left)} ${n(b.top)} ${n(b.width)} ${n(b.height)}" '
        'font-family="system-ui, -apple-system, Segoe UI, Roboto, sans-serif" font-size="12">',
      )
      ..writeln('<rect x="${n(b.left)}" y="${n(b.top)}" width="100%" height="100%" fill="${hex(c.paper)}"/>')
      ..writeln('<g fill="none" stroke="${hex(c.line)}" stroke-width="1.2">');
    for (final r in relations) {
      final (p, q, sp, sq) = ends(r);
      final reach = _reach(p, q, sp, sq);
      final title =
          '${tables[r.from].table.name}.${r.columns.join(', ')} → ${tables[r.to].table.name}.${r.toColumns.join(', ')}';
      out.writeln(
        '<path d="M${n(p.dx)} ${n(p.dy)}C${n(p.dx + sp * reach)} ${n(p.dy)} ${n(q.dx + sq * reach)} ${n(q.dy)} '
        '${n(q.dx)} ${n(q.dy)}'
        '${r.one ? 'M${n(p.dx + sp * 7)} ${n(p.dy - 5)}v10' : 'M${n(p.dx)} ${n(p.dy - 5)}L${n(p.dx + sp * 9)} ${n(p.dy)}L${n(p.dx)} ${n(p.dy + 5)}'}'
        'M${n(q.dx + sq * 7)} ${n(q.dy - 5)}v10"><title>${plain(title)}</title></path>',
      );
    }
    out.writeln('</g>');
    for (final (i, t) in tables.indexed) {
      final x = t.place.dx, y = t.place.dy, w = t.size.width;
      out
        ..writeln(
          '<g><clipPath id="t$i"><rect x="${n(x)}" y="${n(y)}" width="${n(w)}" height="${n(t.size.height)}" rx="6"/></clipPath>',
        )
        ..writeln(
          '<g clip-path="url(#t$i)"><rect x="${n(x)}" y="${n(y)}" width="${n(w)}" height="${n(t.size.height)}" fill="${hex(c.box)}"/>',
        )
        ..writeln('<rect x="${n(x)}" y="${n(y)}" width="${n(w)}" height="$_head" fill="${hex(c.head)}"/>')
        ..writeln(
          '<text x="${n(x + 10)}" y="${n(y + 19)}" font-weight="600" fill="${hex(c.onHead)}">${plain(t.table.name)}</text>',
        );
      for (final (k, l) in t.columns.indexed) {
        final m = y + _head + 4 + (k + 0.5) * _line;
        if (l.key || l.refers) {
          out.writeln(
            '<circle cx="${n(x + 12)}" cy="${n(m)}" r="3.2" fill="${l.key ? hex(c.strong) : 'none'}" stroke="${hex(c.strong)}"/>',
          );
        }
        out
          ..writeln(
            '<text x="${n(x + 22)}" y="${n(m + 4)}"${l.key ? ' font-weight="600"' : ''} fill="${hex(c.text)}">${plain(l.name)}</text>',
          )
          ..writeln(
            '<text x="${n(x + w - 10)}" y="${n(m + 4)}" text-anchor="end" font-size="11" fill="${hex(c.faint)}">${plain(l.type)}</text>',
          );
      }
      out.writeln(
        '</g><rect x="${n(x)}" y="${n(y)}" width="${n(w)}" height="${n(t.size.height)}" rx="6" fill="none" stroke="${hex(c.line)}" stroke-opacity="0.6"/></g>',
      );
    }
    out.writeln('</svg>');
    return out.toString();
  }

  /// Twice as fine as on the screen, or as fine as an image can be.
  Future<List<int>> png(DiagramColors c) async {
    final b = bounds;
    final scale = [2.0, 12000 / b.width, 12000 / b.height, sqrt(60e6 / (b.width * b.height))].reduce(min);
    final recorder = ui.PictureRecorder();
    final canvas = Canvas(recorder)
      ..scale(scale)
      ..translate(-b.left, -b.top)
      ..drawRect(b, Paint()..color = c.paper);
    // In full, however small it gets.
    paint(canvas, c);
    final picture = recorder.endRecording();
    final image = await picture.toImage((b.width * scale).ceil(), (b.height * scale).ceil());
    final bytes = await image.toByteData(format: ui.ImageByteFormat.png);
    picture.dispose();
    image.dispose();
    return bytes!.buffer.asUint8List();
  }
}

/// Paper that is moved and drawn nearer, with a [Drawing] on it.
mixin _Paper<T extends StatefulWidget> on State<T> {
  Drawing? drawing;
  int? _chosen;
  Offset _origin = Offset.zero;
  double _scale = 1;
  Size _view = Size.zero;
  Brightness? _light;
  bool _fit = true;

  /// The table under the finger, and where the gesture was.
  DiagramTable? _held;
  Offset _last = Offset.zero;
  double _from = 1;

  void _whole() {
    final b = drawing!.bounds;
    if (b.isEmpty || _view.isEmpty) return;
    _scale = min(_view.width / b.width, _view.height / b.height).clamp(0.03, 1.2);
    _origin = b.center - _view.center(Offset.zero) / _scale;
  }

  void _zoom(double by, [Offset? at]) => setState(() {
    final p = at ?? _view.center(Offset.zero);
    final under = _origin + p / _scale;
    _scale = (_scale * by).clamp(0.03, 4);
    _origin = under - p / _scale;
  });

  int? _hit(Offset p) {
    final at = _origin + p / _scale;
    final i = drawing!.tables.lastIndexWhere((t) => t.rect.contains(at));
    return i < 0 ? null : i;
  }

  /// The colours are others: so are the texts.
  void _lit(Brightness b) {
    if (_light == b) return;
    _light = b;
    drawing?.forget();
  }

  void _seen(Size view) {
    _view = view;
    if (!_fit) return;
    _fit = false;
    _whole();
  }

  void _wheel(PointerSignalEvent e) {
    if (e is PointerScrollEvent) _zoom(exp(-e.scrollDelta.dy / 400), e.localPosition);
  }

  /// Moves the table held, or else the paper.
  void _slide(ScaleUpdateDetails e) => setState(() {
    final moved = e.localFocalPoint - _last;
    _last = e.localFocalPoint;
    if (_held case final h? when e.pointerCount == 1) {
      h.place += moved / _scale;
      return;
    }
    _held = null;
    final under = _origin + (e.localFocalPoint - moved) / _scale;
    _scale = (_from * e.scale).clamp(0.03, 4);
    _origin = under - e.localFocalPoint / _scale;
  });

  Widget _zooms() => Card(
    child: Row(
      mainAxisSize: MainAxisSize.min,
      children: [
        IconButton(tooltip: tr('Smaller'), icon: const Icon(Icons.remove, size: 18), onPressed: () => _zoom(1 / 1.3)),
        IconButton(
          tooltip: tr('All of it'),
          icon: const Icon(Icons.fit_screen, size: 18),
          onPressed: () => setState(_whole),
        ),
        IconButton(tooltip: tr('Larger'), icon: const Icon(Icons.add, size: 18), onPressed: () => _zoom(1.3)),
      ],
    ),
  );

  Future<void> _picture(AppState app, String title, String kind) async {
    final c = DiagramColors(Theme.of(context).colorScheme);
    final name = title.replaceAll(RegExp(r'[<>:"/\\|?*]+'), '-');
    final place = await getSaveLocation(
      initialDirectory: app.export.folder,
      suggestedName: '$name.$kind',
      acceptedTypeGroups: [
        XTypeGroup(label: kind.toUpperCase(), extensions: [kind]),
      ],
    );
    if (place == null) return;
    try {
      final d = drawing!;
      kind == 'svg'
          ? await File(place.path).writeAsString(d.svg(c))
          : await File(place.path).writeAsBytes(await d.png(c));
      if (mounted) say(context, tr('Saved: {0}', [place.path]));
    } on FileSystemException catch (e) {
      if (mounted) say(context, tr('It could not be saved: {0}', [e.message]));
    }
  }
}

enum Detail { all, keys, names }

class DiagramPage extends StatefulWidget {
  const DiagramPage(this.app, this.w, {super.key});
  final AppState app;
  final Workspace w;

  static Future<void> show(BuildContext context, AppState app, Workspace w) =>
      Navigator.of(context).push(MaterialPageRoute<void>(builder: (_) => DiagramPage(app, w)));

  @override
  State<DiagramPage> createState() => DiagramPageState();
}

class DiagramPageState extends State<DiagramPage> with _Paper {
  Detail _detail = Detail.all;

  /// Shown alone with its neighbours.
  String? _only;
  Object? _of;
  int _asked = 0;

  Workspace get w => widget.w;
  String get _title => tr('{0} diagram', [w.schema.isEmpty ? w.title : w.schema]);
  String get _key => 'diagram:${w.address}:${w.branch}:${w.schema}';

  @override
  void initState() {
    super.initState();
    w.addListener(_look);
    _look();
  }

  @override
  void dispose() {
    w.removeListener(_look);
    drawing?.forget();
    super.dispose();
  }

  /// The schema was read anew: drawn anew.
  void _look() {
    if (identical(_of, w.tables)) return;
    _of = w.tables;
    unawaited(_draw());
  }

  Future<void> _draw({bool anew = false}) async {
    final n = ++_asked;
    // As the list of tables: the chosen schema's.
    var shown = [
      for (final t in w.tables)
        if (w.schemas.isEmpty || t.schema.isEmpty) t,
    ];
    final links = w.foreignKeys;
    if (_only case final only?) {
      final near = {
        only,
        for (final k in links)
          if (k.table == only) k.references else if (k.references == only) k.table,
      };
      shown = shown.where((t) => near.contains(t.name)).toList();
    }
    final refers = {
      for (final k in links)
        for (final c in k.columns) (k.table, c),
    };
    final tables = [
      for (final t in shown)
        DiagramTable(t, [
          if (_detail != Detail.names)
            for (final c in t.columns)
              if (_detail == Detail.all || c.key || refers.contains((t.name, c.name)))
                (name: c.name, type: c.type, key: c.key, refers: refers.contains((t.name, c.name))),
        ]),
    ];
    final places = {for (final (i, t) in tables.indexed) t.table.name: i};
    final d = Drawing(tables, [
      for (final k in links)
        if ((places[k.table], places[k.references]) case (final a?, final b?))
          (
            from: a,
            to: b,
            columns: k.columns,
            toColumns: k.toColumns,
            one: setEquals(
              {...k.columns},
              {
                for (final c in tables[a].table.columns)
                  if (c.key) c.name,
              },
            ),
          ),
    ])..measure();
    try {
      final kept = anew || _only != null ? null : await Core.slow({'op': 'setting', 'name': _key});
      final places = await Core.slow({
        'op': 'layout',
        'sizes': [
          for (final t in tables) [t.size.width, t.size.height],
        ],
        'links': [
          for (final r in d.relations) [r.from, r.to],
        ],
      }) as List;
      if (!mounted || n != _asked) return;
      final old = kept is Map && tables.any((t) => kept[t.table.name] is List) ? kept : null;
      // Those that are new stand under the rest.
      var below = 0.0;
      if (old != null) {
        for (final t in tables) {
          if (old[t.table.name] case [final num x, final num y]) {
            t.place = Offset(x.toDouble(), y.toDouble());
            below = max(below, t.rect.bottom + 60);
          }
        }
      }
      for (final (i, t) in tables.indexed) {
        if (old?[t.table.name] is List) continue;
        final p = places[i] as List;
        t.place = Offset((p[0] as num).toDouble(), (p[1] as num).toDouble() + below);
      }
    } on CoreError catch (e) {
      if (mounted) say(context, e.message);
      return;
    }
    setState(() {
      final chosen = _chosen == null ? null : drawing?.tables[_chosen!].table.name;
      drawing?.forget();
      drawing = d;
      _chosen = chosen == null ? null : places[chosen];
      if (anew || _view.isEmpty) _fit = true;
    });
  }

  void _keep() {
    if (_only != null) return;
    unawaited(
      Core.slow({
        'op': 'set_setting',
        'name': _key,
        'value': {
          for (final t in drawing!.tables) t.table.name: [t.place.dx.round(), t.place.dy.round()],
        },
      }).then<void>((_) {}, onError: (_) {}),
    );
  }

  /// The same tables where they stand, to be changed beside the database.
  Future<void> _plan() async {
    try {
      final all = await readDesign(w);
      if (!mounted) return;
      final places = {for (final t in drawing!.tables) t.table.name: t.place};
      final plan = Plan(w.design!['kind'] as String, [
        for (final t in all)
          if (_only == null || places.containsKey(t['name'])) PlanTable(t, places[t['name']] ?? Offset.zero),
      ]);
      await DesignerPage.show(context, widget.app, w, plan: plan);
    } on CoreError catch (e) {
      if (mounted) say(context, e.message);
    }
  }

  /// Brings a table to the middle.
  void go(String name) {
    final i = drawing!.tables.indexWhere((t) => t.table.name == name);
    if (i < 0) return;
    setState(() {
      _chosen = i;
      _scale = max(_scale, 0.8);
      _origin = drawing!.tables[i].rect.center - _view.center(Offset.zero) / _scale;
    });
  }

  @override
  Widget build(BuildContext context) {
    final t = Theme.of(context);
    final d = drawing;
    final narrow = MediaQuery.sizeOf(context).width < 700;
    _lit(t.brightness);
    final names = [for (final n in d?.tables ?? const <DiagramTable>[]) n.table.name];
    final search = SizedBox(
      width: narrow ? 150 : 240,
      child: Autocomplete<String>(
        optionsBuilder: (v) =>
            v.text.isEmpty ? const <String>[] : names.where((n) => n.toLowerCase().contains(v.text.toLowerCase())),
        onSelected: go,
        fieldViewBuilder: (context, text, focus, submit) => TextField(
          controller: text,
          focusNode: focus,
          autocorrect: false,
          style: const TextStyle(fontSize: 14),
          decoration: InputDecoration(
            hintText: tr('Find a table'),
            isDense: true,
            prefixIcon: Icon(Icons.search, size: 18),
            border: OutlineInputBorder(),
          ),
          onSubmitted: (_) => submit(),
        ),
      ),
    );
    return Scaffold(
      appBar: AppBar(
        title: Text(narrow ? tr('Diagram') : tr('Diagram · {0}', [w.schema.isEmpty ? w.title : w.schema])),
        actions: [
          search,
          PopupMenuButton<VoidCallback>(
            tooltip: tr('More'),
            onSelected: (f) => f(),
            itemBuilder: (_) => [
              for (final (v, name) in [
                (Detail.all, tr('All columns')),
                (Detail.keys, tr('Keys only')),
                (Detail.names, tr('Names only')),
              ])
                CheckedPopupMenuItem(
                  checked: _detail == v,
                  value: () {
                    _detail = v;
                    unawaited(_draw(anew: true));
                  },
                  child: Text(name),
                ),
              const PopupMenuDivider(),
              if (w.design != null) PopupMenuItem(value: _plan, child: Text(tr('Change it on paper…'))),
              PopupMenuItem(
                value: () async {
                  await _draw(anew: true);
                  if (mounted) _keep();
                },
                child: Text(tr('Arrange again')),
              ),
              if (hasFiles && names.isNotEmpty) ...[
                const PopupMenuDivider(),
                PopupMenuItem(value: () => _picture(widget.app, _title, 'svg'), child: Text(tr('Save as SVG…'))),
                PopupMenuItem(value: () => _picture(widget.app, _title, 'png'), child: Text(tr('Save as PNG…'))),
              ],
            ],
          ),
        ],
      ),
      body: d == null
          ? const Center(child: CircularProgressIndicator())
          : names.isEmpty
          ? Center(child: Text(tr('There are no tables to draw yet.')))
          : LayoutBuilder(
              builder: (context, box) {
                _seen(box.biggest);
                return Stack(
                  children: [
                    Positioned.fill(
                      child: Listener(
                        onPointerSignal: _wheel,
                        child: GestureDetector(
                          behavior: HitTestBehavior.opaque,
                          onTapUp: (e) => setState(() => _chosen = _hit(e.localPosition)),
                          onScaleStart: (e) {
                            _last = e.localFocalPoint;
                            _from = _scale;
                            final i = e.pointerCount == 1 && e.kind != PointerDeviceKind.trackpad
                                ? _hit(e.localFocalPoint)
                                : null;
                            _held = i == null ? null : d.tables[i];
                          },
                          onScaleUpdate: _slide,
                          onScaleEnd: (_) {
                            if (_held != null) _keep();
                            _held = null;
                          },
                          child: ClipRect(
                            child: CustomPaint(
                              painter: _Painter(d, DiagramColors(t.colorScheme), _origin, _scale, _chosen),
                            ),
                          ),
                        ),
                      ),
                    ),
                    Positioned(right: 12, top: 12, child: _zooms()),
                    if (_only != null)
                      Positioned(
                        left: 12,
                        top: 12,
                        child: ActionChip(
                          avatar: const Icon(Icons.close, size: 16),
                          label: Text(tr('Around {0}', [_only]), overflow: TextOverflow.ellipsis),
                          onPressed: () {
                            _only = null;
                            _fit = true;
                            unawaited(_draw());
                          },
                        ),
                      ),
                    if (_chosen case final i?)
                      Positioned(left: 12, right: 12, bottom: 12, child: Center(child: _about(d, i))),
                  ],
                );
              },
            ),
    );
  }

  /// What the chosen table is, and what can be done with it.
  Widget _about(Drawing d, int i) {
    final table = d.tables[i].table;
    final to = d.relations.where((r) => r.from == i).length;
    final from = d.relations.where((r) => r.to == i).length;
    return Card(
      elevation: 4,
      child: Padding(
        padding: const EdgeInsets.fromLTRB(16, 8, 8, 8),
        child: Wrap(
          spacing: 8,
          crossAxisAlignment: WrapCrossAlignment.center,
          children: [
            Text(table.name, style: const TextStyle(fontWeight: FontWeight.w600)),
            Text(
              tr('{0} columns · refers to {1} · referred to by {2}', [table.columns.length, to, from]),
              style: TextStyle(fontSize: 13, color: Theme.of(context).colorScheme.outline),
            ),
            TextButton(
              onPressed: w.running
                  ? null
                  : () {
                      Navigator.pop(context);
                      w.execute('SELECT * FROM ${table.sql}');
                    },
              child: Text(tr('Show rows')),
            ),
            if (w.design != null)
              TextButton(
                onPressed: () => DesignPage.show(context, widget.app, w, table: table.name),
                child: Text(tr('Change…')),
              ),
            if (_only == null && to + from > 0)
              TextButton(
                onPressed: () {
                  _only = table.name;
                  _fit = true;
                  unawaited(_draw());
                },
                child: Text(tr('Only its relations')),
              ),
          ],
        ),
      ),
    );
  }
}

class _Painter extends CustomPainter {
  _Painter(this.drawing, this.colors, this.origin, this.scale, this.chosen, {this.field, this.line, this.pulled});
  final Drawing drawing;
  final DiagramColors colors;
  final Offset origin;
  final double scale;
  final int? chosen;

  /// Of the chosen table; a relation; and one being drawn: from which field
  /// of which table, to where.
  final String? field;
  final int? line;
  final (int, String, Offset)? pulled;

  @override
  void paint(Canvas canvas, Size size) {
    canvas
      ..drawRect(Offset.zero & size, Paint()..color = colors.paper)
      ..scale(scale)
      ..translate(-origin.dx, -origin.dy);
    drawing.paint(canvas, colors, seen: origin & size / scale, scale: scale, chosen: chosen);
    final pen = Paint()
      ..style = PaintingStyle.stroke
      ..color = colors.strong
      ..strokeWidth = 2.5 / min(scale, 1);
    if (line case final n? when n < drawing.relations.length) {
      final (a, b, sa, sb) = drawing.ends(drawing.relations[n]);
      final reach = Drawing._reach(a, b, sa, sb);
      canvas.drawPath(
        Path()
          ..moveTo(a.dx, a.dy)
          ..cubicTo(a.dx + sa * reach, a.dy, b.dx + sb * reach, b.dy, b.dx, b.dy),
        pen,
      );
    }
    if ((chosen, field) case (final i?, final f?) when i < drawing.tables.length && scale >= 0.4) {
      final t = drawing.tables[i];
      canvas.drawRRect(
        RRect.fromRectAndRadius(
          Rect.fromLTWH(t.place.dx + 3, t.lineOf(f) - _line / 2, t.size.width - 6, _line),
          const Radius.circular(4),
        ),
        pen..strokeWidth = 1.5,
      );
    }
    if (pulled case (final i, final column, final to)) {
      final t = drawing.tables[i], y = t.lineOf(column);
      final from = Offset(to.dx < t.rect.center.dx ? t.rect.left : t.rect.right, y);
      canvas
        ..drawLine(from, to, pen..strokeWidth = 2)
        ..drawCircle(to, 4, Paint()..color = colors.strong);
    }
  }

  /// Tables move without the drawing being another.
  @override
  bool shouldRepaint(_Painter old) => true;
}
