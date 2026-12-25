// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

/// Changes to a result's rows that are not in the database yet.
library;

/// What cells are emptied to: `NULL`, a text of no letters, or not at all.
enum Emptied { nothing, text, asWas }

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

  /// Of the rows added, what is there by the query's WHERE and not by hand.
  final _given = Map<Map<int, String?>, Set<int>>.identity();
  bool isGiven(int row, int column) => isAdded(row) && (_given[_of(row)]?.contains(column) ?? false);

  /// Grows with each change.
  int revision = 0;

  /// How to take back each step, the last one last.
  final _back = <List<void Function()>>[];
  bool _within = false;
  bool get canUndo => _back.isNotEmpty;

  /// What [f] changes is one step.
  void step(void Function() f) {
    if (_within) return f();
    _back.add([]);
    _within = true;
    try {
      f();
    } finally {
      _within = false;
      if (_back.last.isEmpty) _back.removeLast();
      if (_back.length > 100) _back.removeAt(0);
    }
  }

  void _did(void Function() back) => _within ? _back.last.add(back) : step(() => _back.last.add(back));

  void undo() {
    if (_back.isEmpty) return;
    for (final f in _back.removeLast().reversed) {
      f();
    }
    revision++;
  }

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

  void set(int row, int column, String? value) => step(() => _set(row, column, value));
  void _set(int row, int column, String? value) {
    _taken(row, column);
    final had = has(row, column), was = this.value(row, column);
    _put(row, column, value);
    _did(() => had ? _put(row, column, was) : _take(row, column));
    revision++;
  }

  /// As it was, or for a new row its default.
  void unset(int row, int column) {
    if (has(row, column)) step(() => _unset(row, column));
  }

  void _unset(int row, int column) {
    _taken(row, column);
    final was = value(row, column);
    _take(row, column);
    _did(() => _put(row, column, was));
    revision++;
  }

  /// It is the user's own from here on.
  void _taken(int row, int column) {
    final of = _given[_of(row)];
    if (of != null && of.remove(column)) _did(() => of.add(column));
  }

  void _put(int row, int column, String? value) => (_of(row) ?? (_changed[row] = {}))[column] = value;

  void _take(int row, int column) {
    final of = _of(row);
    of?.remove(column);
    if (of != null && of.isEmpty && !isAdded(row)) _changed.remove(row);
  }

  /// The new row's number; [given]: what it starts with.
  int add([Map<int, String?> given = const {}]) {
    final row = {...given};
    if (row.isNotEmpty) _given[row] = {...row.keys};
    _added.add(row);
    _did(_added.removeLast);
    revision++;
    return rows + _added.length - 1;
  }

  /// Marks a row to be deleted, or not any more; a new one is just left out.
  void toggleDeleted(int row) {
    if (isAdded(row)) {
      final was = _added.removeAt(row - rows);
      _did(() => _added.insert(row - rows, was));
    } else if (_deleted.remove(row)) {
      _did(() => _deleted.add(row));
    } else {
      _deleted.add(row);
      _did(() => _deleted.remove(row));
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
