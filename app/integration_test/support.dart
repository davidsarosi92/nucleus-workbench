// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:workbench/core.dart';
import 'package:workbench/main.dart';
import 'package:workbench/model.dart';
import 'package:workbench/status_bar.dart';

/// The app's folder for a test: never the user's own.
void useOwnFolder() => Core.init(data: Directory.systemTemp.createTempSync('wb-test').path);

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
