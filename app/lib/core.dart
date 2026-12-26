// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

/// The Rust core. Every call returns at once but [Core.value], which runs
/// on an isolate of its own.
library;

import 'dart:convert';
import 'dart:ffi';
import 'dart:isolate';
import 'dart:typed_data';

import 'package:ffi/ffi.dart';

const _asset = 'package:workbench/core';

@Native<Pointer<Uint8> Function(Pointer<Uint8>, Size, Pointer<Size>)>(assetId: _asset, symbol: 'wb_call')
external Pointer<Uint8> _call(Pointer<Uint8> request, int length, Pointer<Size> out);

@Native<Pointer<Uint8> Function(Uint64, Uint64, Uint32, Pointer<Uint32>, Size, Pointer<Size>)>(
  assetId: _asset,
  symbol: 'wb_window',
)
external Pointer<Uint8> _window(int run, int first, int count, Pointer<Uint32> columns, int n, Pointer<Size> out);

@Native<Void Function(Pointer<Uint8>, Size)>(assetId: _asset, symbol: 'wb_free')
external void _free(Pointer<Uint8> data, int length);

class CoreError implements Exception {
  CoreError(this.message);
  final String message;
  @override
  String toString() => message;
}

dynamic _ask(Map<String, Object?> request) => using((arena) {
  final bytes = utf8.encode(jsonEncode(request));
  final q = arena<Uint8>(bytes.length)..asTypedList(bytes.length).setAll(0, bytes);
  final length = arena<Size>();
  final a = _call(q, bytes.length, length);
  final Map<String, dynamic> answer;
  try {
    answer = jsonDecode(utf8.decode(a.asTypedList(length.value))) as Map<String, dynamic>;
  } finally {
    _free(a, length.value);
  }
  if (answer['error'] case final String e) throw CoreError(e);
  return answer['ok'];
});

/// A column of a result.
class ResultColumn {
  ResultColumn(Map<String, dynamic> j)
    : name = j['name'] as String,
      type = j['type_name'] as String,
      numeric = j['numeric'] as bool;
  final String name;
  final String type;
  final bool numeric;
}

/// Rows of a result, as text; the texts are made when asked for.
class RowWindow {
  RowWindow(this.first, Uint8List bytes, [bool Function(int column)? veiled])
    : _veiled = veiled ?? _none,
      _bytes = bytes,
      _data = ByteData.sublistView(bytes),
      rows = ByteData.sublistView(bytes).getUint32(0, Endian.little),
      columns = ByteData.sublistView(bytes).getUint32(4, Endian.little);

  static bool _none(int column) => false;
  final bool Function(int column) _veiled;
  final int first;
  final Uint8List _bytes;
  final ByteData _data;
  final int rows;
  final int columns;

  int get _offsets => 8 + ((rows * columns + 3) & ~3);
  int _flags(int row, int column) => _bytes[8 + row * columns + column];
  bool isNull(int row, int column) => _flags(row, column) & 1 != 0;
  bool isCut(int row, int column) => !_veiled(column) && _flags(row, column) & 2 != 0;
  bool isMissing(int row, int column) => _flags(row, column) & 4 != 0;

  String text(int row, int column) {
    if (_veiled(column)) return Core.veil;
    final i = row * columns + column;
    final base = _offsets + (rows * columns + 1) * 4;
    final from = base + _data.getUint32(_offsets + i * 4, Endian.little);
    final to = base + _data.getUint32(_offsets + i * 4 + 4, Endian.little);
    return utf8.decode(Uint8List.sublistView(_bytes, from, to));
  }
}

class CompletionItem {
  CompletionItem(Map<String, dynamic> j)
    : label = j['label'] as String,
      insert = j['insert'] as String,
      kind = j['kind'] as String,
      detail = j['detail'] as String;
  final String label;
  final String insert;
  final String kind;
  final String detail;
}

abstract final class Core {
  /// Shown instead of what is about people.
  static const veil = '••••••';

  /// The results of which something is not shown, and which columns; null:
  /// not known yet, so none is.
  static final veiled = <int, Set<int>?>{};
  static bool isVeiled(int run, int column) => veiled.containsKey(run) && (veiled[run]?.contains(column) ?? true);

  /// Another folder than the user's own, passwords kept in memory: for tests.
  static void init({required String data}) => _ask({'op': 'init', 'data': data, 'forgetful': true});

  /// [target] or the [saved] connection's id; [branch]: of its database;
  /// [later]: when it is first needed.
  static int connect({
    Map<String, Object?>? target,
    String? saved,
    String? branch,
    String? database,
    bool readOnly = false,
    bool later = false,
    required String temp,
    required int memory,
  }) => _ask({
    'op': 'connect',
    'target': target,
    'saved': saved,
    'branch': branch,
    'database': database,
    'read_only': readOnly,
    'later': later,
    'temp': temp,
    'memory': memory,
  }) as int;

  /// Whether [sql] `writes`, and which of its statements are `dangers`.
  static Map<String, dynamic> check(int conn, String sql) =>
      _ask({'op': 'check', 'conn': conn, 'sql': sql}) as Map<String, dynamic>;

  /// Of which table, and of which of its columns, a result is; throws why
  /// it cannot be changed.
  static Map<String, dynamic> source(int run, String sql) =>
      _ask({'op': 'source', 'run': run, 'sql': sql}) as Map<String, dynamic>;

  /// What a new row must have to be among those [sql] selects.
  static Map<int, String?> given(int run, String sql) => {
    for (final v in _ask({'op': 'given', 'run': run, 'sql': sql}) as List) (v as List)[0] as int: v[1] as String?,
  };
  static Map<String, dynamic> connection(int conn) => _ask({'op': 'conn', 'conn': conn}) as Map<String, dynamic>;
  static Map<String, dynamic> catalog(int conn) => _ask({'op': 'catalog', 'conn': conn}) as Map<String, dynamic>;
  static void refresh(int conn) => _ask({'op': 'refresh', 'conn': conn});
  static void chooseSchema(int conn, String name) => _ask({'op': 'schema', 'conn': conn, 'name': name});

  /// Hands an entry to the log; its statement as the log keeps it, without
  /// secrets.
  static String log(Map<String, Object?> entry) => _ask({'op': 'log', 'entry': entry}) as String;

  /// A call that is quick.
  static dynamic ask(Map<String, Object?> request) => _ask(request);

  /// A call that may use the disk, on an isolate of its own.
  static Future<dynamic> slow(Map<String, Object?> request) => Isolate.run(() => _ask(request));

  /// How far a [slow] work given this number is: done, of how many, at what.
  static (int, int, String)? progress(int job) {
    final p = _ask({'op': 'progress', 'job': job}) as List?;
    return p == null ? null : (p[0] as int, p[1] as int, p[2] as String);
  }

  static void stopJob(int job) => _ask({'op': 'stop', 'job': job});

  static void disconnect(int conn) => _ask({'op': 'disconnect', 'conn': conn});

  /// With [live] the result is kept up to date until cancelled.
  static int run(int conn, String sql, {int limit = 0, bool live = false}) =>
      _ask({'op': 'run', 'conn': conn, 'sql': sql, 'limit': limit, 'live': live}) as int;

  /// The statements of a text.
  static List<String> statements(int conn, String sql) =>
      (_ask({'op': 'statements', 'conn': conn, 'sql': sql}) as List).cast<String>();

  /// The parameters of a text, of the types their use tells.
  static List<Map<String, dynamic>> params(int conn, String sql) =>
      (_ask({'op': 'params', 'conn': conn, 'sql': sql}) as List).cast<Map<String, dynamic>>();

  /// `sql`: with the values in their places; or `wrong`: which cannot be, and why.
  static Map<String, dynamic> fill(int conn, String sql, List<Map<String, Object?>> given) =>
      _ask({'op': 'fill', 'conn': conn, 'sql': sql, 'given': given}) as Map<String, dynamic>;
  static Map<String, dynamic> status(int run) => _ask({'op': 'status', 'run': run}) as Map<String, dynamic>;
  static void cancel(int run) => _ask({'op': 'cancel', 'run': run});
  static void forget(int run) => _ask({'op': 'forget', 'run': run});

  /// A value whole; `null` for NULL. May read the disk.
  static Future<String?> value(int run, int row, int column) => isVeiled(run, column)
      ? Future.value(veil)
      : Isolate.run(() => _ask({'op': 'value', 'run': run, 'row': row, 'column': column}) as String?);

  static ({int from, List<CompletionItem> items}) complete(int conn, String sql, int caret) {
    final a = _ask({'op': 'complete', 'conn': conn, 'sql': sql, 'caret': caret}) as Map<String, dynamic>;
    return (
      from: a['from'] as int,
      items: [for (final i in a['items'] as List) CompletionItem(i as Map<String, dynamic>)],
    );
  }

  /// The statement at the caret, or null in an empty text.
  static ({int start, int end})? statementAt(int conn, String sql, int caret) {
    final a = _ask({'op': 'statement', 'conn': conn, 'sql': sql, 'caret': caret}) as Map<String, dynamic>?;
    return a == null ? null : (start: a['start'] as int, end: a['end'] as int);
  }

  /// Kind, start and end of each token.
  static String format(int conn, String sql) => _ask({'op': 'format', 'conn': conn, 'sql': sql}) as String;

  /// The rows elsewhere a cell leads to, each with the query that shows them.
  static List<({String label, String sql})> related(int run, String sql, int row, int column) => [
    for (final r in _ask({'op': 'related', 'run': run, 'sql': sql, 'row': row, 'column': column}) as List)
      (label: (r as Map)['label'] as String, sql: r['sql'] as String),
  ];

  static List<int> tokens(int? conn, String sql) =>
      (_ask({'op': 'tokens', 'conn': conn, 'sql': sql}) as List).cast<int>();

  static RowWindow? window(int run, int first, int count, List<int> columns) => using((arena) {
    final c = arena<Uint32>(columns.length);
    for (var i = 0; i < columns.length; i++) {
      c[i] = columns[i];
    }
    final length = arena<Size>();
    final a = _window(run, first, count, c, columns.length, length);
    if (a == nullptr) return null;
    try {
      return RowWindow(
        first,
        Uint8List.fromList(a.asTypedList(length.value)),
        veiled.containsKey(run) ? (c) => isVeiled(run, columns[c]) : null,
      );
    } finally {
      _free(a, length.value);
    }
  });
}
