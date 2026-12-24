// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

/// Changes to a result's rows that are not in the database yet.
library;

class Edits {
  /// [source]: what each column of the result is in the table; null: computed.
  Edits(this.table, this.source, this.rows);
  final String table;
  final List<Map<String, dynamic>?> source;

  /// As many the result has; those added come after them.
  final int rows;
  final _changed = <int, Map<int, String?>>{};
  final _deleted = <int>{};
  final _added = <Map<int, String?>>[];

  /// Grows with each change.
  int revision = 0;

  int get added => _added.length;
  int get count => _added.length + {..._changed.keys, ..._deleted}.length;
  bool get isEmpty => count == 0;

  bool canChange(int column) => source[column] != null;
  bool isAdded(int row) => row >= rows;
  bool isDeleted(int row) => _deleted.contains(row);
  Map<int, String?>? _of(int row) => row >= rows ? _added.elementAtOrNull(row - rows) : _changed[row];

  /// A value was given to it here.
  bool has(int row, int column) => _of(row)?.containsKey(column) ?? false;
  String? value(int row, int column) => _of(row)?[column];

  void set(int row, int column, String? value) {
    (_of(row) ?? (_changed[row] = {}))[column] = value;
    revision++;
  }

  /// As it was, or for a new row its default.
  void unset(int row, int column) {
    final of = _of(row);
    if (of == null) return;
    of.remove(column);
    if (of.isEmpty && !isAdded(row)) _changed.remove(row);
    revision++;
  }

  /// The new row's number.
  int add() {
    _added.add({});
    revision++;
    return rows + _added.length - 1;
  }

  /// Marks a row to be deleted, or not any more; a new one is just left out.
  void toggleDeleted(int row) {
    if (isAdded(row)) {
      _added.removeAt(row - rows);
    } else if (!_deleted.remove(row)) {
      _deleted.add(row);
    }
    revision++;
  }

  /// As the core takes them. Those deleted first: a new row may have the key
  /// of one.
  List<Map<String, Object?>> get json {
    List<List<Object?>> values(Map<int, String?> of) => [
      for (final v in of.entries) [v.key, v.value],
    ];
    return [
      for (final r in _deleted) {'op': 'delete', 'row': r},
      for (final c in _changed.entries)
        if (!_deleted.contains(c.key)) {'op': 'update', 'row': c.key, 'values': values(c.value)},
      for (final a in _added) {'op': 'insert', 'values': values(a)},
    ];
  }
}
