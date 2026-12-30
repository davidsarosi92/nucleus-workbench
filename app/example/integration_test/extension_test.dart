// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

// What an extension adds is there, and what it is asked it is asked.

import 'dart:io';
import 'dart:ui' show AppExitResponse;

import 'package:material_ui/material_ui.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:integration_test/integration_test.dart';
import 'package:workbench/core.dart';
import 'package:workbench/here.dart';
import 'package:workbench/main.dart';
import 'package:workbench/menus.dart';
import 'package:workbench/settings.dart';
import 'package:workbench/updates.dart';
import 'package:workbench/watch.dart';
import 'package:workbench/words.dart';
import 'package:workbench_example/main.dart';

void main() {
  final binding = IntegrationTestWidgetsFlutterBinding.ensureInitialized();

  testWidgets('an extension adds commands, settings and texts, and keeps the app', (t) async {
    Watches.tellsSystem = false;
    Updates.looksItself = false;
    ServersHere.ports = null;
    Core.init(data: Directory.systemTemp.createTempSync('wb-extension').path);
    final sample = Sample();
    await t.pumpWidget(WorkbenchApp(extensions: [sample]));
    Future<void> until(String what, bool Function() f) async {
      final from = DateTime.now();
      while (!f()) {
        if (DateTime.now().difference(from).inSeconds > 50) fail('never: $what');
        await t.pump(const Duration(milliseconds: 20));
      }
      await t.pumpAndSettle();
    }

    bool seen(String text) => find.text(text).evaluate().isNotEmpty;

    await until('its start', () => sample.started);
    final home = t.state<HomeState>(find.byType(Home, skipOffstage: false));

    List<(String, String)> added() => [
      for (final c in Menus.commands(home.context, home.app))
        if (c.menu == 'Sample' || c.label.startsWith('Greet') || c.label.startsWith('Kösz')) (c.menu, c.label),
    ];
    expect(added(), [('View', 'Greet…'), ('Sample', 'Greet twice')]);
    for (final c in Menus.commands(home.context, home.app).where((c) => c.label.startsWith('Greet'))) {
      c.run();
    }
    expect(sample.greeted, 3);

    await speak('hu');
    await t.pump();
    // What the extension has no text for stays English.
    expect(added(), [('View', 'Köszönés…'), ('Sample', 'Greet twice')]);
    SettingsPage.show(home.context, home.app).ignore();
    await until('its settings', () => seen('Köszönések'));
    await t.tap(find.text('Köszönések'));
    await until('their page', () => seen('Köszönés…'));
    await speak('en');
    Navigator.of(home.context).pop();
    await until('the first page', () => find.byType(SettingsPage).evaluate().isEmpty);

    // The window is closed, as each system tells it.
    Future<bool> goes() async {
      if (!Platform.isMacOS) return await binding.handleRequestAppExit() == AppExitResponse.exit;
      const codec = StandardMethodCodec();
      ByteData? said;
      await binding.defaultBinaryMessenger.handlePlatformMessage(
        'workbench/window',
        codec.encodeMethodCall(const MethodCall('close')),
        (answer) => said = answer,
      );
      return codec.decodeEnvelope(said!) != true;
    }

    sample.keeps = true;
    expect(await goes(), isFalse);
    expect(sample.asked, 1);
    // An end that is meant does not ask it.
    expect(await home.leave(), AppExitResponse.exit);
    expect(sample.asked, 1);
    sample.keeps = false;
    expect(await goes(), isTrue);
    expect(sample.asked, 2);

    await t.pumpWidget(const SizedBox());
    expect(sample.started, isFalse);
  });
}
