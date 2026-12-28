// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

/// A result's places on a map: the world's outlines are the app's own, so
/// that nobody is told what is looked at; streets come from OpenStreetMap
/// when the user asks for them.
library;

import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:math';
import 'dart:typed_data';
import 'dart:ui' as ui;

import 'package:flutter/foundation.dart';
import 'package:flutter/gestures.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import 'chart.dart';
import 'core.dart';
import 'files.dart';
import 'model.dart';
import 'status_bar.dart';
import 'ui.dart';
import 'words.dart';

/// Where [lon] and [lat] are on the square world of maps, both from 0 to 1.
Offset onMap(double lon, double lat) {
  final s = sin(lat.clamp(-85.0511, 85.0511) * pi / 180);
  return Offset((lon + 180) / 360, 0.5 - log((1 + s) / (1 - s)) / (4 * pi));
}

/// A line or an area, drawn from its own corner: near to it, numbers from the
/// world's would be too coarse.
class Drawn {
  Drawn._(this.box, this.path);

  factory Drawn(Iterable<List<Offset>> parts, {required bool closed}) {
    var (l, t, r, b) = (double.infinity, double.infinity, -double.infinity, -double.infinity);
    for (final p in parts.expand((x) => x)) {
      l = min(l, p.dx);
      t = min(t, p.dy);
      r = max(r, p.dx);
      b = max(b, p.dy);
    }
    final box = l > r ? Rect.zero : Rect.fromLTRB(l, t, r, b);
    final path = Path()..fillType = PathFillType.evenOdd;
    for (final part in parts) {
      path.addPolygon([for (final p in part) (p - box.topLeft) * unit], closed);
    }
    return Drawn._(box, path);
  }

  /// Of the path's own measure in the world.
  static const unit = 65536.0;
  final Rect box;
  final Path path;
}

/// The app's own world.
class World {
  World._(this.lands, this.lakes, this.towns);
  final List<Drawn> lands, lakes;
  final List<({Offset at, int zoom, String name})> towns;

  static Future<World>? _read;
  static Future<World> read() => _read ??= () async {
    final data = await rootBundle.load('assets/world.bin');
    final (rings, towns) = await compute(_parse, data);
    final (lands, lakes) = (<Drawn>[], <Drawn>[]);
    for (final (i, (lake, ring)) in rings.indexed) {
      (lake ? lakes : lands).add(Drawn([ring], closed: true));
      // The window goes on while they are made.
      if (i % 200 == 199) await Future<void>.delayed(Duration.zero);
    }
    return World._(lands, lakes, towns);
  }();

  static (List<(bool, List<Offset>)>, List<({Offset at, int zoom, String name})>) _parse(ByteData d) {
    var at = 4;
    Offset place() {
      final p = onMap(d.getInt16(at, Endian.little) / 100, d.getInt16(at + 2, Endian.little) / 100);
      at += 4;
      return p;
    }

    final rings = <(bool, List<Offset>)>[];
    for (var n = d.getUint32(0, Endian.little); n > 0; n--) {
      final (lake, corners) = (d.getUint8(at) == 1, d.getUint16(at + 1, Endian.little));
      at += 3;
      rings.add((lake, [for (var i = 0; i < corners; i++) place()]));
    }
    final towns = <({Offset at, int zoom, String name})>[];
    final n = d.getUint16(at, Endian.little);
    at += 2;
    for (var i = 0; i < n; i++) {
      final p = place();
      final (zoom, long) = (d.getUint8(at), d.getUint8(at + 1));
      final name = utf8.decode(Uint8List.sublistView(d, at + 2, at + 2 + long));
      at += 2 + long;
      towns.add((at: p, zoom: zoom, name: name));
    }
    return (rings, towns);
  }
}

/// Pieces of the street map, kept in memory only.
class Streets extends ChangeNotifier {
  /// Where they are asked for; another in tests.
  static String server = 'https://tile.openstreetmap.org';
  static const size = 256.0, deepest = 19;
  static const _most = 400;

  final _kept = <(int, int, int), ui.Image?>{};
  final _asked = <(int, int, int)>{};
  final _wanted = <(int, int, int)>[];
  final _http = HttpClient()
    ..userAgent = 'nucleus-workbench'
    ..maxConnectionsPerHost = 4
    ..connectionTimeout = const Duration(seconds: 15);
  bool _gone = false;

  /// Why none came.
  String? error;

  ui.Image? at(int z, int x, int y) {
    final k = (z, x, y);
    final had = _kept.remove(k);
    if (had != null) return _kept[k] = had;
    return null;
  }

  /// What is seen now: what was wished before it is not asked for any more.
  void want(List<(int, int, int)> all) {
    _wanted
      ..clear()
      ..addAll(all.where((k) => _kept[k] == null && !_asked.contains(k)));
    _next();
  }

  void _next() {
    while (!_gone && _asked.length < 4 && _wanted.isNotEmpty) {
      final k = _wanted.removeAt(0);
      _asked.add(k);
      unawaited(_get(k));
    }
  }

  Future<void> _get((int, int, int) k) async {
    try {
      final r = await (await _http.getUrl(Uri.parse('$server/${k.$1}/${k.$2}/${k.$3}.png')))
          .close()
          .timeout(const Duration(seconds: 20));
      if (r.statusCode != 200) {
        r.drain<void>().ignore();
        throw HttpException('${r.statusCode}');
      }
      final bytes = BytesBuilder(copy: false);
      await for (final part in r) {
        bytes.add(part);
        if (bytes.length > 1 << 20) throw const HttpException('too long');
      }
      final codec = await ui.instantiateImageCodec(bytes.takeBytes());
      final image = (await codec.getNextFrame()).image;
      codec.dispose();
      if (_gone) return image.dispose();
      error = null;
      _kept[k] = image;
      while (_kept.length > _most) {
        _kept.remove(_kept.keys.first)?.dispose();
      }
    } catch (_) {
      if (_gone) return;
      // Asked for again when the map is moved.
      error = tr('The street map cannot be reached.');
      _wanted.clear();
    } finally {
      _asked.remove(k);
      if (!_gone) {
        notifyListeners();
        _next();
      }
    }
  }

  @override
  void dispose() {
    _gone = true;
    _http.close(force: true);
    for (final i in _kept.values) {
      i?.dispose();
    }
    super.dispose();
  }
}

/// One of the result's places.
class _Place {
  _Place(this.row, this.at, this.drawn, {required this.area});
  final int row;

  /// Of a point; the middle of the others.
  final Offset at;
  final Drawn? drawn;
  final bool area;
}

/// Points so near to each other that one mark stands for them.
class _Heap {
  _Heap(this.at, this.first);
  Offset at;
  final _Place first;
  int n = 1;
}

/// How a result is looked at on a map.
class MapPlan {
  /// As the core tells it: `{"two": [1, 2]}`, `{"one": 3}`; null: the
  /// likeliest.
  Map<String, dynamic>? of;
  int? split;
}

class ResultMap extends StatefulWidget {
  const ResultMap(this.app, this.w, this.run, {super.key});
  final AppState app;
  final Workspace w;
  final int run;

  @override
  State<ResultMap> createState() => ResultMapState();
}

class ResultMapState extends State<ResultMap> {
  World? _world;
  Streets? streets;
  List<Map<String, dynamic>>? offered;
  List<_Place> _places = [];
  Map<String, dynamic>? _found;
  Job? _job;
  String? error;
  Object? _of;

  List<String> _kinds = [];
  Uint8List? _colours;

  Offset _middle = const Offset(0.5, 0.36);
  double zoom = 1;
  Size _size = Size.zero;
  bool _fitted = false;

  List<_Heap> _heaps = [];
  Object? _heapsOf;
  int? _over, chosen;
  Offset _pointer = Offset.zero;

  Workspace get w => widget.w;
  MapPlan get plan => w.mapOf(widget.run)!;

  /// It is still shown: the plan goes with the button, before the widget does.
  bool get _here => mounted && w.mapOf(widget.run) != null;
  int get places => _places.length;
  List<({Offset at, int n})> get marks => [for (final h in _heapsNow()) (at: _toScreen(h.at), n: h.n)];

  double get _scale => Streets.size * pow(2, zoom);
  double get _deepest => streets == null ? 13 : 19;

  @override
  void initState() {
    super.initState();
    unawaited(() async {
      final world = await World.read();
      if (mounted) setState(() => _world = world);
      final on = await Core.slow({'op': 'setting', 'name': _setting});
      if (mounted && on == true) _showStreets(true);
    }());
  }

  @override
  void dispose() {
    if (_job case final j?) Core.stopJob(j.id);
    streets?.dispose();
    super.dispose();
  }

  static const _setting = 'map-streets';

  // ------------------------------------------------------------ its places

  Future<void> _load() async {
    if (_job case final j?) Core.stopJob(j.id);
    final job = _job = Job(tr('Reading the places'));
    bool old() => !_here || _job != job;
    try {
      final all = ((await Core.slow({'op': 'places', 'run': widget.run})) as List).cast<Map<String, dynamic>>();
      if (old()) return;
      offered = all;
      final of = plan.of ??= all.firstOrNull;
      if (of == null || hidden) {
        return setState(() {
          _places = [];
          _found = null;
          _job = null;
        });
      }
      final f = await Core.slow({'op': 'places', 'run': widget.run, 'of': of, 'job': job.id}) as Map<String, dynamic>;
      if (old()) return;
      final made = <_Place>[];
      for (final (i, s) in (f['shapes'] as List).indexed) {
        final parts = [
          for (final part in s['parts'] as List)
            [for (final p in part as List) onMap((p[0] as num).toDouble(), (p[1] as num).toDouble())],
        ];
        final row = s['row'] as int;
        if (s['kind'] == 'point') {
          made.add(_Place(row, parts.first.first, null, area: false));
        } else if (parts.any((p) => p.isNotEmpty)) {
          final d = Drawn(parts, closed: s['kind'] == 'area');
          made.add(_Place(row, d.box.center, d, area: s['kind'] == 'area'));
        }
        if (i % 5000 == 4999) {
          await Future<void>.delayed(Duration.zero);
          if (old()) return;
        }
      }
      setState(() {
        _places = made;
        _found = f..remove('shapes');
        _job = null;
        _heapsOf = null;
        error = null;
        _over = chosen = null;
        if (!_fitted) fit();
      });
      await _colour();
    } on CoreError catch (e) {
      if (!old()) {
        setState(() {
          error = e.message;
          _job = null;
        });
      }
    }
  }

  /// Something of where they are is about people, and not shown now.
  bool get hidden => switch (plan.of) {
    {'one': final int c} => Core.isVeiled(widget.run, c),
    {'two': [final int a, final int b]} => Core.isVeiled(widget.run, a) || Core.isVeiled(widget.run, b),
    _ => false,
  };

  /// The colours by the values of a column: most rows' have one of their own.
  Future<void> colourBy(int? column) {
    plan.split = column;
    return _colour();
  }

  void choose(int row) => setState(() => chosen = row);

  Future<void> _colour() async {
    final split = plan.split, of = _of;
    if (split == null || _places.isEmpty) return setState(() => _colours = null);
    final values = List<String?>.filled(_places.length, null);
    final counts = <String, int>{};
    RowWindow? part;
    for (var i = 0; i < _places.length;) {
      final row = _places[i].row;
      if (part == null || row < part.first || row >= part.first + part.rows) {
        part = Core.window(widget.run, row, 2000, [split]);
        await Future<void>.delayed(Duration.zero);
        if (!_here || plan.split != split || _of != of) return;
        if (part == null || part.rows == 0) return;
      }
      if (part.isMissing(row - part.first, 0)) {
        // On its way from the disk.
        part = null;
        await Future<void>.delayed(const Duration(milliseconds: 20));
        if (!_here) return;
        continue;
      }
      final v = part.isNull(row - part.first, 0) ? 'NULL' : part.text(row - part.first, 0);
      values[i++] = v;
      counts.update(v, (n) => n + 1, ifAbsent: () => 1);
    }
    // Points of more colours than three are not told from each other.
    final most = _places.any((p) => p.drawn == null) ? 3 : mostSeries;
    final by = counts.keys.toList()..sort((a, b) => counts[b]!.compareTo(counts[a]!));
    final kinds = by.length <= most ? (by..sort()) : [...by.take(most - 1).toList()..sort(), tr('Others')];
    final slot = {for (final (i, k) in kinds.indexed) k: i};
    setState(() {
      _kinds = kinds;
      _colours = Uint8List.fromList([for (final v in values) slot[v] ?? kinds.length - 1]);
    });
  }

  // ---------------------------------------------------------------- moving

  Offset _toScreen(Offset p) => (p - _middle) * _scale + _size.center(Offset.zero);
  Offset _toMap(Offset p) => (p - _size.center(Offset.zero)) / _scale + _middle;

  void _moveTo(Offset middle, double z) {
    zoom = z.clamp(0, _deepest);
    // What is seen stays on the world.
    _middle = Offset(middle.dx.clamp(0, 1), middle.dy.clamp(0, 1));
    _wantStreets();
  }

  /// Nearer or farther, with what is at [at] staying there.
  void zoomBy(double by, [Offset? at]) => setState(() {
    final p = at ?? _size.center(Offset.zero), under = _toMap(p);
    final z = (zoom + by).clamp(0.0, _deepest);
    _moveTo(under - (p - _size.center(Offset.zero)) / (Streets.size * pow(2, z)), z);
  });

  /// All of the places, as near as they can be seen.
  void fit() {
    if (_places.isEmpty || _size.isEmpty) return;
    var box = _places.first.drawn?.box ?? _places.first.at & Size.zero;
    for (final p in _places) {
      box = box.expandToInclude(p.drawn?.box ?? p.at & Size.zero);
    }
    _fitted = true;
    final room = Size(max(40, _size.width - 80), max(40, _size.height - 80));
    final wide = max(box.width / room.width, box.height / room.height) * Streets.size;
    _moveTo(box.center, wide <= 0 ? 9 : min(-log(wide) / ln2, 12));
  }

  double _pinched = 1;

  // --------------------------------------------------------------- streets

  void _showStreets(bool on) => setState(() {
    streets?.dispose();
    streets = on ? (Streets()..addListener(() => mounted ? setState(() {}) : null)) : null;
    _moveTo(_middle, zoom);
  });

  Future<void> toggleStreets() async {
    final on = streets == null;
    if (on) {
      final sure = await widget.app.ask?.call(
        tr('Show streets?'),
        tr(
          'The pictures of the places you look at are asked for from OpenStreetMap: its servers see your address and which part of the world you look at, but nothing of your data. Without it the map is drawn by the app alone.',
        ),
        tr('Show streets'),
        false,
      );
      if (sure != true || !mounted) return;
    }
    _showStreets(on);
    await Core.slow({'op': 'set_setting', 'name': _setting, 'value': on});
  }

  int get _tiles => zoom.round().clamp(0, Streets.deepest);

  void _wantStreets() {
    final s = streets;
    if (s == null || _size.isEmpty) return;
    final z = _tiles, n = 1 << z;
    final a = _toMap(Offset.zero) * n.toDouble(), b = _toMap(_size.bottomRight(Offset.zero)) * n.toDouble();
    final m = _middle * n.toDouble();
    s.want(
      [
        for (var x = max(0, a.dx.floor()); x <= min(n - 1, b.dx.floor()); x++)
          for (var y = max(0, a.dy.floor()); y <= min(n - 1, b.dy.floor()); y++) (z, x, y),
      ]..sort(
        (p, q) => (Offset(p.$2 + 0.5, p.$3 + 0.5) - m).distanceSquared.compareTo(
          (Offset(q.$2 + 0.5, q.$3 + 0.5) - m).distanceSquared,
        ),
      ),
    );
  }

  // ------------------------------------------------------------ what is at

  /// The points as they are drawn: heaps, where they would cover each other.
  List<_Heap> _heapsNow() {
    final step = (zoom * 2).floor() / 2, key = (step, _places);
    if (_heapsOf == key) return _heaps;
    _heapsOf = key;
    final points = _places.where((p) => p.drawn == null);
    // A few are each drawn, however near.
    if (points.length <= 60) return _heaps = [for (final p in points) _Heap(p.at, p)];
    final cell = 44 / (Streets.size * pow(2, step));
    final all = <(int, int), _Heap>{};
    for (final p in points) {
      final k = (p.at.dx ~/ cell, p.at.dy ~/ cell), h = all[k];
      if (h == null) {
        all[k] = _Heap(p.at, p);
      } else {
        h.n++;
        h.at += (p.at - h.at) / h.n.toDouble();
      }
    }
    return _heaps = all.values.toList();
  }

  static double _radius(int n) => n == 1 ? 6 : 11 + min(13, log(n) / ln10 * 4);

  _Heap? _heapAt(Offset at) {
    _Heap? best;
    var near = double.infinity;
    for (final h in _heapsNow()) {
      final d = (_toScreen(h.at) - at).distance;
      if (d < near && d <= _radius(h.n) + 6) (best, near) = (h, d);
    }
    return best;
  }

  /// The place there: a point before a line, a line before an area, the
  /// smaller before the larger.
  _Place? _at(Offset at) {
    if (_heapAt(at) case final h?) return h.n == 1 ? h.first : null;
    final p = _toMap(at), reach = 6 / _scale;
    _Place? best;
    double size(_Place x) => (x.area ? 4 : 0) + x.drawn!.box.longestSide;
    for (final x in _places) {
      final d = x.drawn;
      if (d == null || !d.box.inflate(reach).contains(p)) continue;
      final on = (p - d.box.topLeft) * Drawn.unit;
      final hit = x.area ? d.path.contains(on) : _nearLine(d.path, on, reach * Drawn.unit);
      if (hit && (best == null || size(x) < size(best))) best = x;
    }
    return best;
  }

  static bool _nearLine(Path path, Offset p, double reach) {
    for (final m in path.computeMetrics()) {
      final step = max(reach / 2, m.length / 2000);
      for (var d = 0.0; d <= m.length; d += step) {
        if ((m.getTangentForOffset(d)!.position - p).distance <= max(reach, step)) return true;
      }
    }
    return false;
  }

  void _tap(Offset at) {
    final h = _heapAt(at);
    if (h != null && h.n > 1) return zoomBy(2, at);
    setState(() => chosen = _at(at)?.row);
  }

  // ---------------------------------------------------------------- shown

  Future<void> _save() {
    final look = Theme.of(context).brightness;
    return savePicture(context, widget.app, tr('map'), 'png', () async {
      final r = ui.PictureRecorder(), c = Canvas(r)..scale(2);
      _paint(look).paint(c, _size);
      final image = await r.endRecording().toImage((_size.width * 2).round(), (_size.height * 2).round());
      final bytes = await image.toByteData(format: ui.ImageByteFormat.png);
      image.dispose();
      return bytes!.buffer.asUint8List();
    });
  }

  _MapPainter _paint(Brightness b) => _MapPainter(this, b, _middle, zoom, _over, chosen);

  /// The values of [row]: a few of them beside the pointer, all in the card.
  List<(String, String)> _row(int row, {int most = 200}) {
    final columns = w.columnsOf(widget.run);
    final own = switch (plan.of) {
      {'one': final int c} => {c},
      {'two': final List<dynamic> l} => l.toSet(),
      _ => const <int>{},
    };
    final all = [
      for (var i = 0; i < columns.length; i++)
        if (!own.contains(i)) i,
    ].take(most).toList();
    final v = all.isEmpty ? null : Core.window(widget.run, row, 1, all);
    if (v == null || v.rows == 0) return const [];
    return [
      for (final (k, i) in all.indexed)
        (
          columns[i].name,
          v.isMissing(0, k)
              ? '…'
              : v.isNull(0, k)
              ? 'NULL'
              : v.text(0, k),
        ),
    ];
  }

  Widget _values(List<(String, String)> all, {required int lines}) => Column(
    mainAxisSize: MainAxisSize.min,
    crossAxisAlignment: CrossAxisAlignment.start,
    children: [
      for (final (name, value) in all)
        Text.rich(
          TextSpan(
            children: [
              TextSpan(
                text: '$name  ',
                style: TextStyle(color: Theme.of(context).colorScheme.onSurfaceVariant),
              ),
              TextSpan(text: value),
            ],
          ),
          maxLines: lines,
          overflow: TextOverflow.ellipsis,
          style: const TextStyle(fontSize: 12.5),
        ),
    ],
  );

  String _name(Map<String, dynamic> of) {
    final c = w.columnsOf(widget.run);
    String name(Object? i) => i is int && i < c.length ? c[i].name : '?';
    return of['one'] != null ? name(of['one']) : (of['two'] as List).map(name).join(', ');
  }

  Widget _controls() {
    final columns = w.columnsOf(widget.run), all = offered ?? const [];
    final chosen = all.indexWhere((x) => mapEquals(_flat(x), _flat(plan.of)));
    return Wrap(
      spacing: 8,
      runSpacing: 8,
      crossAxisAlignment: WrapCrossAlignment.center,
      children: [
        DropdownMenu<int>(
          key: ValueKey((all.length, chosen)),
          width: 190,
          menuHeight: 320,
          label: Text(tr('Where')),
          initialSelection: chosen,
          requestFocusOnTap: false,
          textStyle: const TextStyle(fontSize: 13),
          onSelected: (i) {
            if (i == null || i < 0) return;
            plan.of = all[i];
            _fitted = false;
            unawaited(_load());
          },
          dropdownMenuEntries: [for (final (i, x) in all.indexed) DropdownMenuEntry(value: i, label: _name(x))],
        ),
        DropdownMenu<int>(
          key: ValueKey((columns.length, plan.split)),
          width: 160,
          menuHeight: 320,
          label: Text(tr('Coloured by')),
          initialSelection: plan.split ?? -1,
          requestFocusOnTap: false,
          textStyle: const TextStyle(fontSize: 13),
          onSelected: (i) {
            unawaited(colourBy(i == null || i < 0 ? null : i));
          },
          dropdownMenuEntries: [
            DropdownMenuEntry(value: -1, label: tr('Nothing')),
            for (final (i, x) in columns.indexed) DropdownMenuEntry(value: i, label: x.name),
          ],
        ),
        IconButton(
          tooltip: streets == null ? tr('Show streets') : tr('Without streets'),
          isSelected: streets != null,
          icon: const Icon(Icons.signpost_outlined, size: 20),
          selectedIcon: const Icon(Icons.signpost, size: 20),
          onPressed: toggleStreets,
        ),
        IconButton(
          tooltip: tr('Save the picture'),
          icon: const Icon(Icons.save_alt, size: 20),
          onPressed: _places.isEmpty ? null : _save,
        ),
      ],
    );
  }

  static Map<String, String> _flat(Map<String, dynamic>? of) => {
    for (final e in (of ?? const {}).entries) e.key: '${e.value}',
  };

  List<String> get _notes {
    final f = _found;
    if (f == null) return const [];
    final (none, wrong, elsewhere) = (f['none'] as int, f['wrong'] as int, f['elsewhere'] as int?);
    return [
      if (f['more'] == true) tr('Only the places of the first {0} rows are drawn.', [count(f['read'] as int)]),
      if (none > 0) tr('{0} rows have no place.', [count(none)]),
      if (wrong > 0 && elsewhere == null) tr('{0} rows hold no place on the earth.', [count(wrong)]),
      if (elsewhere != null)
        tr(
          '{0} rows are measured in another way than in degrees (SRID {1}): ask for them with ST_Transform(…, 4326).',
          [count(wrong), elsewhere],
        ),
      ?streets?.error,
    ];
  }

  @override
  Widget build(BuildContext context) {
    final key = (w.rowsOf(widget.run), w.revisionOf(widget.run), hidden);
    if (_of != key) {
      _of = key;
      unawaited(_load());
    }
    final t = Theme.of(context), c = t.colorScheme, ink = ChartInk.of(t.brightness);
    if (error case final e?) return Wrong(e);
    if (hidden) return Nothing(tr('what is about people is hidden now.'));
    if (offered?.isEmpty ?? false) {
      return Nothing(
        tr(
          'There is no place in it: a column of points or areas is looked for, or one named latitude with one named longitude.',
        ),
      );
    }
    final notes = _notes;
    return LayoutBuilder(
      builder: (context, box) {
        final low = box.maxHeight < 380;
        final controls = Padding(padding: const EdgeInsets.fromLTRB(12, 8, 12, 6), child: _controls());
        return Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Material(
              color: c.surface,
              // Where there is little room, it is the map's.
              child: low || small(context)
                  ? SingleChildScrollView(scrollDirection: Axis.horizontal, child: controls)
                  : Align(alignment: Alignment.centerLeft, child: controls),
            ),
            Expanded(
              child: LayoutBuilder(
                builder: (context, room) {
                  _resized(room.biggest);
                  return _map(room.biggest, ink, c, notes);
                },
              ),
            ),
          ],
        );
      },
    );
  }

  void _resized(Size s) {
    if (s == _size) return;
    final first = _size.isEmpty;
    _size = s;
    if (first && !_fitted) fit();
    _wantStreets();
  }

  Widget _map(Size size, ChartInk ink, ColorScheme c, List<String> notes) {
    final over = _over, chosen = this.chosen, low = size.height < 130;
    Widget box(Widget child, {EdgeInsets pad = const EdgeInsets.all(8)}) => Material(
      color: c.surfaceContainerHigh,
      elevation: 2,
      borderRadius: BorderRadius.circular(8),
      child: Padding(padding: pad, child: child),
    );
    return ClipRect(
      child: Stack(
        children: [
          Positioned.fill(
            child: Semantics(
              label: tr('{0} places on a map', [count(_places.length)]),
              child: Listener(
                onPointerSignal: (e) {
                  if (e is PointerScrollEvent) {
                    GestureBinding.instance.pointerSignalResolver.register(
                      e,
                      (_) => zoomBy((-e.scrollDelta.dy / 200).clamp(-1, 1), e.localPosition),
                    );
                  }
                },
                child: MouseRegion(
                  onHover: (e) {
                    _pointer = e.localPosition;
                    final row = _at(_pointer)?.row;
                    if (row != null || _over != null) setState(() => _over = row);
                  },
                  onExit: (_) => setState(() => _over = null),
                  child: GestureDetector(
                    onScaleStart: (_) => _pinched = 1,
                    onScaleUpdate: (d) => setState(() {
                      _over = null;
                      _moveTo(_middle - d.focalPointDelta / _scale, zoom);
                      if (d.scale != _pinched && d.scale > 0) {
                        zoomBy(log(d.scale / _pinched) / ln2, d.localFocalPoint);
                        _pinched = d.scale;
                      }
                    }),
                    onTapUp: (d) => _tap(d.localPosition),
                    child: CustomPaint(
                      key: const ValueKey('map'),
                      size: size,
                      painter: _paint(Theme.of(context).brightness),
                    ),
                  ),
                ),
              ),
            ),
          ),
          if (_job != null) const Positioned(left: 0, right: 0, top: 0, child: LinearProgressIndicator()),
          Positioned(
            right: 8,
            top: 8,
            child: box(
              pad: EdgeInsets.zero,
              Flex(
                // Beside each other where there is no height for three.
                direction: low ? Axis.horizontal : Axis.vertical,
                mainAxisSize: MainAxisSize.min,
                children: [
                  for (final (icon, name, go) in [
                    (Icons.add, tr('Nearer'), () => zoomBy(1)),
                    (Icons.remove, tr('Farther'), () => zoomBy(-1)),
                    (Icons.fit_screen, tr('All of them'), () => setState(fit)),
                  ])
                    IconButton(
                      tooltip: name,
                      visualDensity: VisualDensity.compact,
                      icon: Icon(icon, size: 18),
                      onPressed: go,
                    ),
                ],
              ),
            ),
          ),
          if (_colours != null && _kinds.length > 1)
            Positioned(
              left: 8,
              top: 8,
              child: ConstrainedBox(
                constraints: BoxConstraints(
                  maxWidth: max(80, size.width - (low ? 140 : 70)),
                  maxHeight: max(40, size.height - 60),
                ),
                child: box(
                  SingleChildScrollView(
                    child: Wrap(
                      spacing: 12,
                      runSpacing: 4,
                      children: [
                        for (final (i, k) in _kinds.indexed)
                          Row(
                            mainAxisSize: MainAxisSize.min,
                            children: [
                              Container(
                                width: 10,
                                height: 10,
                                decoration: BoxDecoration(color: ink.series[i], shape: BoxShape.circle),
                              ),
                              const SizedBox(width: 5),
                              ConstrainedBox(
                                constraints: const BoxConstraints(maxWidth: 140),
                                child: Text(
                                  k,
                                  maxLines: 1,
                                  overflow: TextOverflow.ellipsis,
                                  style: const TextStyle(fontSize: 12.5),
                                ),
                              ),
                            ],
                          ),
                      ],
                    ),
                  ),
                ),
              ),
            ),
          if (notes.isNotEmpty)
            Positioned(
              left: 8,
              bottom: 8,
              child: ConstrainedBox(
                constraints: BoxConstraints(maxWidth: min(420, max(80, size.width - 16)), maxHeight: size.height / 2),
                child: box(
                  SingleChildScrollView(
                    child: Column(
                      mainAxisSize: MainAxisSize.min,
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [for (final n in notes) Hint(n)],
                    ),
                  ),
                ),
              ),
            ),
          if (chosen != null)
            Positioned(
              right: 8,
              bottom: streets == null ? 8 : 24,
              child: ConstrainedBox(
                constraints: BoxConstraints(
                  maxWidth: min(320, max(120, size.width - 16)),
                  maxHeight: max(60, size.height * 0.6),
                ),
                child: box(
                  Row(
                    mainAxisSize: MainAxisSize.min,
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Flexible(child: SingleChildScrollView(child: _values(_row(chosen), lines: 6))),
                      IconButton(
                        tooltip: tr('Close'),
                        visualDensity: VisualDensity.compact,
                        icon: const Icon(Icons.close, size: 16),
                        onPressed: () => setState(() => this.chosen = null),
                      ),
                    ],
                  ),
                ),
              ),
            ),
          if (over != null && over != chosen)
            Positioned(
              left: _pointer.dx > size.width / 2 ? null : _pointer.dx + 14,
              right: _pointer.dx > size.width / 2 ? size.width - _pointer.dx + 14 : null,
              top: _pointer.dy > size.height / 2 ? null : _pointer.dy + 14,
              bottom: _pointer.dy > size.height / 2 ? size.height - _pointer.dy + 14 : null,
              child: IgnorePointer(
                child: ConstrainedBox(
                  constraints: BoxConstraints(
                    maxWidth: max(60, min(280, size.width / 2 - 20)),
                    maxHeight: max(24, size.height / 2 - 16),
                  ),
                  child: box(SingleChildScrollView(child: _values(_row(over, most: 6), lines: 1))),
                ),
              ),
            ),
        ],
      ),
    );
  }
}

class _MapPainter extends CustomPainter {
  _MapPainter(this.s, this.look, this.middle, this.zoom, this.over, this.chosen);
  final ResultMapState s;
  final Brightness look;
  final Offset middle;
  final double zoom;
  final int? over, chosen;

  @override
  void paint(Canvas canvas, Size size) {
    final dark = look == Brightness.dark, ink = ChartInk.of(look);
    final sea = dark ? const Color(0xFF14191E) : const Color(0xFFDDE7EE);
    final land = dark ? const Color(0xFF2A2D2F) : const Color(0xFFF7F6F2);
    final edge = dark ? const Color(0xFF50565B) : const Color(0xFFBFC4C6);
    final scale = Streets.size * pow(2, zoom);
    Offset at(Offset p) => (p - middle) * scale + size.center(Offset.zero);
    final seen = Rect.fromCenter(center: middle, width: size.width / scale, height: size.height / scale);
    canvas
      ..save()
      ..clipRect(Offset.zero & size)
      ..drawRect(Offset.zero & size, Paint()..color = sea);

    void shape(Drawn d, Paint? fill, Paint? line) {
      if (!d.box.overlaps(seen) && !seen.contains(d.box.topLeft)) return;
      final o = at(d.box.topLeft), k = scale / Drawn.unit;
      canvas
        ..save()
        ..translate(o.dx, o.dy)
        ..scale(k);
      if (fill != null) canvas.drawPath(d.path, fill);
      if (line != null) {
        canvas.drawPath(
          d.path,
          Paint()
            ..style = PaintingStyle.stroke
            ..strokeJoin = StrokeJoin.round
            ..strokeCap = StrokeCap.round
            ..color = line.color
            ..strokeWidth = line.strokeWidth / k,
        );
      }
      canvas.restore();
    }

    if (s._world case final world?) {
      final fill = Paint()..color = land, line = Paint();
      line
        ..color = edge
        ..strokeWidth = 0.7;
      for (final d in world.lands) {
        shape(d, fill, line);
      }
      for (final d in world.lakes) {
        shape(d, Paint()..color = sea, null);
      }
    }
    if (s.streets case final streets?) {
      _streets(canvas, streets, at, seen);
    }

    final colours = s._colours, series = ink.series;
    Color colour(int i) => series[colours == null || i >= colours.length ? 0 : colours[i]];
    final byRow = <int, Color>{};
    for (final (i, p) in s._places.indexed) {
      final d = p.drawn;
      if (d == null) continue;
      final c = colour(i), meant = p.row == over || p.row == chosen;
      shape(
        d,
        p.area ? (Paint()..color = c.withValues(alpha: meant ? 0.5 : 0.28)) : null,
        Paint()
          ..color = c
          ..strokeWidth = meant
              ? 3
              : p.area
              ? 1.2
              : 2,
      );
    }
    if (colours != null) {
      for (final (i, p) in s._places.indexed) {
        if (p.drawn == null) byRow[p.row] = colour(i);
      }
    }

    final names = <Rect>[];
    final marks = <void Function()>[];
    for (final h in s._heapsNow()) {
      final o = at(h.at), r = ResultMapState._radius(h.n);
      if (!(Offset.zero & size).inflate(r).contains(o)) continue;
      names.add(Rect.fromCircle(center: o, radius: r));
      final meant = h.n == 1 && (h.first.row == over || h.first.row == chosen);
      marks.add(() {
        canvas
          ..drawCircle(o, r + (meant ? 4 : 2), Paint()..color = ink.surface)
          // A heap may be of several colours: it has none of them.
          ..drawCircle(
            o,
            r + (meant ? 2 : 0),
            Paint()
              ..color = h.n == 1
                  ? byRow[h.first.row] ?? series.first
                  : colours == null
                  ? series.first
                  : ink.quiet,
          );
        if (h.n > 1) {
          final t = _text(figure(h.n.toDouble()), Colors.white, 11, FontWeight.w600);
          t.paint(canvas, o - Offset(t.width / 2, t.height / 2));
        }
      });
    }

    // The towns keep out of the marks' way, and of each other's.
    if (s.streets == null && s._world != null) {
      for (final t in s._world!.towns) {
        if (t.zoom > zoom + 0.5) break;
        if (!seen.contains(t.at)) continue;
        final o = at(t.at), text = _text(t.name, ink.quiet, 11, FontWeight.w400);
        final box = Rect.fromLTWH(o.dx - 3, o.dy - text.height / 2, text.width + 10, text.height);
        if (names.any((n) => n.overlaps(box))) continue;
        names.add(box);
        canvas.drawCircle(o, 1.8, Paint()..color = ink.quiet);
        text.paint(canvas, o + Offset(5, -text.height / 2));
      }
    }
    for (final m in marks) {
      m();
    }
    if (s.streets != null) {
      final t = _text('© OpenStreetMap contributors', const Color(0xFF333333), 10.5, FontWeight.w400);
      final o = Offset(size.width - t.width - 6, size.height - t.height - 3);
      canvas.drawRect(
        o - const Offset(4, 2) & Size(t.width + 8, t.height + 4),
        Paint()..color = const Color(0xCCFFFFFF),
      );
      t.paint(canvas, o);
    }
    canvas.restore();
  }

  void _streets(Canvas canvas, Streets streets, Offset Function(Offset) at, Rect seen) {
    final z = s._tiles, n = 1 << z;
    final paint = Paint()..filterQuality = FilterQuality.medium;
    for (var x = max(0, (seen.left * n).floor()); x <= min(n - 1, (seen.right * n).floor()); x++) {
      for (var y = max(0, (seen.top * n).floor()); y <= min(n - 1, (seen.bottom * n).floor()); y++) {
        final to = Rect.fromPoints(at(Offset(x / n, y / n)), at(Offset((x + 1) / n, (y + 1) / n)));
        // Until it is here, a part of a coarser one.
        for (var up = 0; up <= min(z, 5); up++) {
          final i = streets.at(z - up, x >> up, y >> up);
          if (i == null) continue;
          final part = i.width / (1 << up);
          final from = Rect.fromLTWH((x & ((1 << up) - 1)) * part, (y & ((1 << up) - 1)) * part, part, part);
          canvas.drawImageRect(i, from, to, paint);
          break;
        }
      }
    }
  }

  static TextPainter _text(String s, Color c, double size, FontWeight w) => TextPainter(
    text: TextSpan(
      text: s,
      style: TextStyle(color: c, fontSize: size, fontWeight: w),
    ),
    textDirection: TextDirection.ltr,
    maxLines: 1,
  )..layout(maxWidth: 160);

  // What is drawn is the state's: whoever changes it builds anew.
  @override
  bool shouldRepaint(_MapPainter old) => true;
}
