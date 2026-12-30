// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

/// The databases' marks.
library;

import 'dart:ui' as ui;

import 'package:flutter_svg/flutter_svg.dart';
import 'package:material_ui/material_ui.dart';

import 'assets.dart';

/// The mark of the database a connection leads to. One more: a file of its
/// JDBC name in `assets/logos`, and that name here.
class DbMark extends StatelessWidget {
  const DbMark(this.target, {super.key, this.size = 16});
  final Map<String, Object?>? target;
  final double size;

  static const _known = {'postgresql', 'mysql', 'mariadb', 'sqlite', 'duckdb', 'clickhouse', 'trino'};

  static String? of(Map<String, Object?>? target) {
    if (target == null) return null;
    if (target['driver'] != 'jdbc') return 'nucleus';
    final name = RegExp(r'^jdbc:(\w+):').firstMatch('${target['url']}')?[1]?.toLowerCase();
    return _known.contains(name) ? name : null;
  }

  static final _drawn = <String, ({ui.Picture picture, Size size})>{};

  /// Reads the marks that [paint] draws; they are kept.
  static Future<void> ready() async {
    for (final name in _known) {
      if (_drawn.containsKey(name)) continue;
      final got = await vg.loadPicture(SvgAssetLoader('assets/logos/$name.svg', assetBundle: ours), null);
      _drawn[name] = (picture: got.picture, size: got.size);
    }
  }

  /// Draws the mark of [name] in one colour; false: there is none.
  static bool paint(Canvas canvas, String name, Offset middle, double size, Color color) {
    final mark = _drawn[name];
    if (mark == null) return false;
    canvas
      ..saveLayer(
        Rect.fromCircle(center: middle, radius: size),
        Paint()..colorFilter = ColorFilter.mode(color, BlendMode.srcIn),
      )
      ..translate(middle.dx - size / 2, middle.dy - size / 2)
      ..scale(size / mark.size.longestSide)
      ..drawPicture(mark.picture)
      ..restore();
    return true;
  }

  @override
  Widget build(BuildContext context) {
    final color = Theme.of(context).colorScheme.onSurfaceVariant;
    final name = of(target);
    if (name == null) return Icon(Icons.storage_outlined, size: size, color: color);
    return SvgPicture.asset(
      'assets/logos/$name.svg',
      bundle: ours,
      width: size,
      height: size,
      semanticsLabel: name,
      // Ours keeps its colours; the others' are drawn in one that is seen
      // on light and on dark.
      colorFilter: name == 'nucleus' ? null : ColorFilter.mode(color, BlendMode.srcIn),
    );
  }
}
