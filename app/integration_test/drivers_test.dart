// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

/// A driver chosen, downloaded and connected with, as a user does it. With
/// `--dart-define=DRIVERS=fetch`: it asks Maven Central. With `SHOTS`, a
/// folder, pictures of it are kept there.
library;

import 'dart:io';
import 'dart:ui' as ui;

import 'package:flutter/rendering.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:integration_test/integration_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:workbench/connections.dart';
import 'package:workbench/core.dart';
import 'package:workbench/main.dart';

import 'support.dart';

const _fetch = String.fromEnvironment('DRIVERS'), _shots = String.fromEnvironment('SHOTS');
const _sizes = [Size(320, 568), Size(390, 780), Size(480, 420), Size(700, 480), Size(1240, 820)];

void main() {
  IntegrationTestWidgetsFlutterBinding.ensureInitialized();
  setUpAll(useOwnFolder);

  testWidgets('a driver is found, downloaded and used', (t) async {
    addTearDown(t.view.reset);
    t.view
      ..devicePixelRatio = 1
      ..physicalSize = const Size(1240, 820);
    forgetPages();
    final paper = GlobalKey();
    await t.pumpWidget(RepaintBoundary(key: paper, child: const WorkbenchApp()));
    await t.pumpUntilSettled();

    Future<void> fits(String what) async {
      final wrong = <String>{};
      var at = '';
      final before = FlutterError.onError;
      FlutterError.onError = (e) => wrong.add('$at: ${e.exceptionAsString().split('\n').first}');
      for (final lang in ['hu', 'de', 'fr', 'es', 'it', 'en']) {
        await t.app.setLanguage(lang);
        for (final size in _sizes) {
          at = '$what, $lang, $size';
          t.view.physicalSize = size;
          await t.pump();
          await t.pump(const Duration(milliseconds: 20));
        }
      }
      FlutterError.onError = before;
      expect(wrong, isEmpty);
      await t.pumpUntilSettled();
    }

    Future<void> shot(String name) async {
      if (_shots.isEmpty) return;
      await t.pumpUntilSettled();
      final image = await (paper.currentContext!.findRenderObject()! as RenderRepaintBoundary).toImage(pixelRatio: 1.5);
      final bytes = await image.toByteData(format: ui.ImageByteFormat.png);
      File('$_shots/$name.png').writeAsBytesSync(bytes!.buffer.asUint8List());
    }

    showConnectionForm(t.element(find.byType(Scaffold).first), t.app).ignore();
    await t.pumpUntilSettled();
    await t.tap(find.text('Other database'));
    await t.pumpUntilSettled();
    await t.reach(find.text('Add driver…'));
    await t.until('the known ones', () => find.text('PostgreSQL').evaluate().isNotEmpty);
    await fits('the choice of drivers');
    await shot('desktop-drivers');

    final search = find.widgetWithText(TextField, 'Database');
    await t.enterText(search, 'firebird');
    await t.pump();
    expect(find.text('Firebird'), findsOneWidget);
    expect(find.text('PostgreSQL'), findsNothing);
    if (_fetch.isEmpty) return;

    // One that no list has: found, and told what would come.
    await t.enterText(search, 'calcite-core');
    await t.pump();
    await t.tap(find.text('Search Maven Central'));
    await t.until('what Maven Central has', () => find.textContaining('org.apache.calcite ·').evaluate().isNotEmpty);
    await fits('what was found');
    await shot('desktop-drivers-search');
    await t.tap(find.textContaining('org.apache.calcite ·').first);
    await t.until('what it needs', () => find.textContaining('Its licence:').evaluate().isNotEmpty);
    await fits('what would come');
    await shot('desktop-drivers-plan');
    await t.tap(find.text('Cancel').last);
    await t.pumpUntilSettled();

    await t.reach(find.text('Add driver…'));
    await t.until('the known ones', () => find.text('PostgreSQL').evaluate().isNotEmpty);
    await t.enterText(search, 'h2');
    await t.pump();
    await t.tap(find.text('H2'));
    await t.until('its files', () => find.textContaining('repo1.maven.org').evaluate().isNotEmpty);
    await t.tap(find.textContaining(RegExp(r'^Download \d')));
    await t.until('the driver', () => find.textContaining('H2 2.').evaluate().isNotEmpty);
    await t.pumpUntilSettled();
    final address = find.widgetWithText(TextField, 'Address');
    expect(t.widget<TextField>(address).decoration!.hintText, startsWith('jdbc:h2:'));
    await t.enterText(address, 'jdbc:h2:mem:a');
    await t.reach(find.text('Connect once'));
    await t.until('the connection', () => t.app.active?.linkState == 'ready');
    await t.run('SELECT 42 AS answer');
    expect(Core.ask({'op': 'drivers'})['installed'], hasLength(1));
  });
}
