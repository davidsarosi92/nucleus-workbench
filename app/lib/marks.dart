// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

/// The databases' marks.
library;

import 'package:flutter_svg/flutter_svg.dart';
import 'package:material_ui/material_ui.dart';

/// The mark of the database a connection leads to. One more: a file of its
/// JDBC name in `assets/logos`, and that name here.
class DbMark extends StatelessWidget {
  const DbMark(this.target, {super.key, this.size = 16});
  final Map<String, Object?>? target;
  final double size;

  static const _known = {'postgresql', 'mysql', 'mariadb', 'sqlite'};

  static String? of(Map<String, Object?>? target) {
    if (target == null) return null;
    if (target['driver'] != 'jdbc') return 'nucleus';
    final name = RegExp(r'^jdbc:(\w+):').firstMatch('${target['url']}')?[1]?.toLowerCase();
    return _known.contains(name) ? name : null;
  }

  @override
  Widget build(BuildContext context) {
    final color = Theme.of(context).colorScheme.onSurfaceVariant;
    final name = of(target);
    if (name == null) return Icon(Icons.storage_outlined, size: size, color: color);
    return SvgPicture.asset(
      'assets/logos/$name.svg',
      width: size,
      height: size,
      semanticsLabel: name,
      // Ours keeps its colours; the others' are drawn in one that is seen
      // on light and on dark.
      colorFilter: name == 'nucleus' ? null : ColorFilter.mode(color, BlendMode.srcIn),
    );
  }
}
