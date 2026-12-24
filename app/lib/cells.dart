// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

/// Cells as spreadsheets pass them on: as text by the clipboard, and drawn
/// further.
library;

/// Rows and columns, both ends within.
class CellRange {
  CellRange((int, int) a, (int, int) b)
    : top = a.$1 < b.$1 ? a.$1 : b.$1,
      bottom = a.$1 < b.$1 ? b.$1 : a.$1,
      left = a.$2 < b.$2 ? a.$2 : b.$2,
      right = a.$2 < b.$2 ? b.$2 : a.$2;
  final int top, bottom, left, right;

  int get rows => bottom - top + 1;
  int get columns => right - left + 1;
  bool get single => rows == 1 && columns == 1;
  bool has(int row, int column) => row >= top && row <= bottom && column >= left && column <= right;

  @override
  bool operator ==(Object other) =>
      other is CellRange && other.top == top && other.bottom == bottom && other.left == left && other.right == right;
  @override
  int get hashCode => Object.hash(top, bottom, left, right);
}

/// The clipboard's rows: tabs between cells, quotes around one with a tab, a
/// quote or a line's end in it. An empty cell is null, a quoted one `''`.
List<List<String?>> parseCells(String text) {
  final rows = <List<String?>>[];
  var row = <String?>[];
  var i = 0;
  while (true) {
    // A quote within a cell is only a quote, and so is one never closed.
    String? cell;
    final end = i < text.length && text[i] == '"' ? _closing(text, i) : -1;
    if (end >= 0) {
      cell = text.substring(i + 1, end).replaceAll('""', '"').replaceAll('\r\n', '\n');
      i = end + 1;
    } else {
      final from = i;
      while (i < text.length && !'\t\r\n'.contains(text[i])) {
        i++;
      }
      cell = i == from ? null : text.substring(from, i);
    }
    row.add(cell);
    if (i < text.length && text[i] == '\t') {
      i++;
      continue;
    }
    rows.add(row);
    row = [];
    if (i < text.length && text[i] == '\r') i++;
    if (i < text.length && text[i] == '\n') i++;
    // The last line's end does not begin another.
    if (i >= text.length) break;
  }
  // Every row as wide as the widest.
  final width = rows.fold(0, (n, r) => r.length > n ? r.length : n);
  for (final r in rows) {
    while (r.length < width) {
      r.add(null);
    }
  }
  return rows;
}

/// Where the quote at [from] is closed, right before a cell's end; or -1.
int _closing(String s, int from) {
  for (var i = from + 1; i < s.length; i++) {
    if (s[i] != '"') continue;
    if (i + 1 < s.length && s[i + 1] == '"') {
      i++;
      continue;
    }
    return i + 1 == s.length || '\t\r\n'.contains(s[i + 1]) ? i : -1;
  }
  return -1;
}

String writeCells(List<List<String?>> rows) => rows
    .map(
      (r) => r
          .map(
            (v) => v == null
                ? ''
                : v.isEmpty || v.startsWith('"') || v.contains(RegExp('[\t\r\n]'))
                ? '"${v.replaceAll('"', '""')}"'
                : v,
          )
          .join('\t'),
    )
    .join('\n');

final _grouped = RegExp(r'^[+-]?\d{1,3}([,.])\d{3}(\1\d{3})+$');
final _both = RegExp(r'^[+-]?\d{1,3}(?:([,.])\d{3})+([,.])\d*$');
final _spaces = RegExp('(?<=[0-9])[ \u00a0\u2009\u202f\'’](?=[0-9])');

/// The numbers of one paste as SQL has them: `1 234,50` and `1.234,50` as
/// `1234.50`. What the comma is, is told by all of them together; where it
/// is not certain (`1,234`), they stay as they are, and are refused later
/// rather than taken for another number.
List<String?> plainNumbers(List<String?> all) {
  final bare = [for (final v in all) v?.trim().replaceAll(_spaces, '').replaceFirst('\u2212', '-')];
  var comma = false, point = false; // seen between the whole and its parts
  for (final v in bare) {
    if (v == null) continue;
    if (_grouped.firstMatch(v) case final m?) {
      m[1] == ',' ? point = true : comma = true;
    } else if (_both.firstMatch(v) case final m? when m[1] != m[2]) {
      m[2] == ',' ? comma = true : point = true;
    } else if (RegExp(r'^[+-]?(\d*,(\d{0,2}|\d{4,})|0,\d+|\d{4,},\d+)$').hasMatch(v)) {
      comma = true;
    } else if (RegExp(r'^[+-]?(\d*\.(\d{0,2}|\d{4,})|0\.\d+|\d{4,}\.\d+)$').hasMatch(v)) {
      point = true;
    }
  }
  if (comma && point) return bare;
  final numeric = RegExp(r'^[+-]?[\d.,]*\d[\d.,]*$');
  return [
    for (final v in bare)
      v == null || !numeric.hasMatch(v)
          ? v
          : comma
          ? v.replaceAll('.', '').replaceAll(',', '.')
          : point
          ? v.replaceAll(',', '')
          : v,
  ];
}

final _number = RegExp(r'^-?\d+(\.\d+)?$');
final _date = RegExp(r'^\d{4}-\d{2}-\d{2}$');

/// [from] drawn on by [n] cells: numbers and days with an even step go on by
/// it, anything else is repeated. [back]: upwards or to the left, nearest
/// first.
List<String?> drawnOn(List<String?> from, int n, {bool back = false, bool steps = true}) {
  final all = back ? from.reversed.toList() : from;
  if (steps && all.length > 1) {
    if (all.every((v) => v != null && _number.hasMatch(v))) {
      final parts = all.fold(0, (m, v) => v!.contains('.') ? _max(m, v.length - v.indexOf('.') - 1) : m);
      BigInt whole(String v) {
        final dot = v.indexOf('.');
        final after = dot < 0 ? '' : v.substring(dot + 1);
        return BigInt.parse((dot < 0 ? v : v.substring(0, dot)) + after.padRight(parts, '0'));
      }

      String text(BigInt v) {
        if (parts == 0) return '$v';
        final s = '${v.abs()}'.padLeft(parts + 1, '0');
        return '${v.isNegative ? '-' : ''}${s.substring(0, s.length - parts)}.${s.substring(s.length - parts)}';
      }

      final v = [for (final x in all) whole(x!)];
      final step = v[1] - v[0];
      if (_even(v.length, (i) => v[i] - v[i - 1] == step)) {
        return [for (var i = 1; i <= n; i++) text(v.last + step * BigInt.from(i))];
      }
    } else if (all.every((v) => v != null && _date.hasMatch(v))) {
      final v = [for (final x in all) DateTime.parse('${x}T00:00:00Z')];
      final step = v[1].difference(v[0]).inDays;
      if (_even(v.length, (i) => v[i].difference(v[i - 1]).inDays == step)) {
        return [for (var i = 1; i <= n; i++) v.last.add(Duration(days: step * i)).toIso8601String().substring(0, 10)];
      }
    }
  }
  return [for (var i = 0; i < n; i++) all[i % all.length]];
}

int _max(int a, int b) => a > b ? a : b;
bool _even(int n, bool Function(int) f) {
  for (var i = 2; i < n; i++) {
    if (!f(i)) return false;
  }
  return true;
}
