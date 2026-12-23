// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

import 'dart:async';
import 'dart:io';

import 'package:flutter/foundation.dart';

import 'core.dart';

/// Memory a result may take before its rows go to a file.
final int resultMemory = (Platform.isAndroid || Platform.isIOS) ? 24 << 20 : 96 << 20;

class DbTable {
  DbTable(Map<String, dynamic> j)
    : name = j['name'] as String,
      columns = [
        for (final c in j['columns'] as List)
          (name: (c as Map)['name'] as String, type: c['type_name'] as String, key: c['primary_key'] as bool),
      ];
  final String name;
  final List<({String name, String type, bool key})> columns;
}

/// One connection and its latest statement, as the UI shows them. The core
/// is asked for news while there may be some: ten times a second at work,
/// once a second at rest.
class Workspace extends ChangeNotifier {
  int? conn;
  String title = '';
  Map<String, dynamic>? link;
  List<DbTable> tables = [];
  int? run;
  Map<String, dynamic>? status;
  List<ResultColumn> columns = [];
  Timer? _timer;
  int _catalog = 0;

  int get rows => ((status?['usage'] as Map?)?['rows'] as int?) ?? 0;
  String get linkState => (link?['link'] as String?) ?? 'none';
  String get phase => (status?['phase'] as String?) ?? 'none';
  bool get running => const {'queued', 'waiting', 'receiving'}.contains(phase);
  bool get stalled => link?['stalled'] == true || status?['stalled'] == true;
  Map<String, dynamic>? get error => status?['error'] as Map<String, dynamic>?;

  void connect(String title, Map<String, Object?> target) {
    disconnect();
    this.title = title;
    conn = Core.connect(target, temp: Directory.systemTemp.path, memory: resultMemory);
    poll();
  }

  void disconnect() {
    if (run case final r?) Core.forget(r);
    if (conn case final c?) Core.disconnect(c);
    _timer?.cancel();
    conn = run = link = status = null;
    tables = [];
    columns = [];
    _catalog = 0;
    notifyListeners();
  }

  void execute(String sql) {
    final c = conn;
    if (c == null || running || sql.trim().isEmpty) return;
    if (run case final r?) Core.forget(r);
    columns = [];
    run = Core.run(c, sql);
    poll();
  }

  void stop() {
    if (run case final r? when running) Core.cancel(r);
    poll();
  }

  void poll() {
    _timer?.cancel();
    final c = conn;
    if (c == null) return;
    link = Core.connection(c);
    if (run case final r?) {
      status = Core.status(r);
      if (columns.isEmpty && status!['columns'] is List) {
        columns = [for (final j in status!['columns'] as List) ResultColumn(j as Map<String, dynamic>)];
      }
    }
    final version = link!['catalog_version'] as int;
    if (version != _catalog) {
      _catalog = version;
      tables = [for (final t in Core.catalog(c)['tables'] as List) DbTable(t as Map<String, dynamic>)];
    }
    notifyListeners();
    final busy = running || linkState == 'connecting' || linkState == 'busy';
    _timer = Timer(Duration(milliseconds: busy ? 100 : 1000), poll);
  }

  @override
  void dispose() {
    _timer?.cancel();
    if (run case final r?) Core.forget(r);
    if (conn case final c?) Core.disconnect(c);
    super.dispose();
  }
}
