// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:workbench/agents.dart';
import 'package:workbench/core.dart';
import 'package:workbench/main.dart';
import 'package:workbench/model.dart';
import 'package:workbench/status_bar.dart';
import 'package:workbench/watch.dart';

/// The app's folder for a test: never the user's own.
void useOwnFolder() {
  Watches.tellsSystem = false;
  Core.init(data: Directory.systemTemp.createTempSync('wb-test').path);
}

/// So that a test does not begin with the pages of the one before.
void forgetPages() => Core.ask({'op': 'set_setting', 'name': 'pages', 'value': null});

extension Driving on WidgetTester {
  AppState get app => state<HomeState>(find.byType(Home, skipOffstage: false)).app;
  Workspace get workspace => app.active!;
  WorkspaceViewState get part => state(find.byType(WorkspaceView));

  Future<void> until(String what, bool Function() f, {String Function()? told}) async {
    final from = DateTime.now();
    while (!f()) {
      if (DateTime.now().difference(from).inSeconds > 50) {
        fail(
          'never: $what (${[for (final w in app.open) StatusBar.describe(w)]}, ${app.trouble}, ${told?.call()}, in ${view.physicalSize / view.devicePixelRatio})',
        );
      }
      await pump(const Duration(milliseconds: 20));
    }
  }

  /// Pumps for as long as a dialog takes to come or go: what is at work
  /// never settles.
  Future<void> pumpUntilSettled() async {
    for (var i = 0; i < 10; i++) {
      await pump(const Duration(milliseconds: 50));
    }
  }

  /// Brings [f] to the middle of what it scrolls in, and taps it there.
  Future<void> reach(Finder f) async {
    await pumpUntilSettled();
    await Scrollable.ensureVisible(element(f), alignment: 0.5);
    await pump();
    await tap(f);
    await pumpUntilSettled();
  }

  /// Runs [sql] from the editor to its end.
  Future<void> run(String sql, {String phase = 'done'}) async {
    final w = workspace;
    w.sql.value = TextEditingValue(
      text: sql,
      selection: TextSelection.collapsed(offset: sql.length),
    );
    w.executeEditor();
    if (!w.running) {
      await pumpUntilSettled();
      final go = find.text('Run it');
      if (go.evaluate().isNotEmpty) await tap(go);
      await pumpUntilSettled();
    }
    await until('the end of $sql', () => !w.running);
    expect(w.phase, phase, reason: '${w.error}');
    await pump();
  }
}

/// An AI agent, as it reaches the gate: the text of a tool's answer.
Future<String> agent(Agents gate, String tool, Map<String, Object?> arguments, {String? key}) async {
  final client = HttpClient();
  try {
    final q = await client.postUrl(Uri.parse(gate.url));
    final body = utf8.encode(
      jsonEncode({
        'jsonrpc': '2.0',
        'id': 1,
        'method': 'tools/call',
        'params': {
          'name': tool,
          'arguments': arguments,
          '_meta': {
            'io.modelcontextprotocol/protocolVersion': '2026-07-28',
            'io.modelcontextprotocol/clientInfo': {'name': 'Claude Code'},
          },
        },
      }),
    );
    q.headers
      ..set('Authorization', 'Bearer ${key ?? gate.token}')
      ..set('MCP-Protocol-Version', '2026-07-28')
      ..set('Mcp-Method', 'tools/call')
      ..set('Mcp-Name', tool)
      ..contentType = ContentType.json
      ..contentLength = body.length;
    q.add(body);
    final a = await q.close();
    final text = await utf8.decodeStream(a);
    if (a.statusCode != 200) return '${a.statusCode}';
    return (((jsonDecode(text) as Map)['result'] as Map)['content'] as List).first['text'] as String;
  } finally {
    client.close(force: true);
  }
}
