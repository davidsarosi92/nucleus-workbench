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
import 'package:workbench/events.dart';
import 'package:workbench/here.dart';
import 'package:workbench/main.dart';
import 'package:workbench/menus.dart';
import 'package:workbench/settings.dart';
import 'package:workbench/timed.dart';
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
      // As long as a page takes to come: an open one never settles.
      for (var i = 0; i < 10; i++) {
        await t.pump(const Duration(milliseconds: 50));
      }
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

    // What happens by itself is told to it.
    final w = home.app.scratch('events');
    await until('the database', () => w.linkState == 'ready');
    Watch watch(String name, String sql) =>
        Watch(w: w, name: name, sql: sql, column: 'email', limit: Limit.other, value: 'nobody');
    Future<Event> heard(String name) async {
      await until('$name heard', () => sample.heard.any((e) => e.name == name));
      return sample.heard.singleWhere((e) => e.name == name);
    }

    const people = "SELECT 'anna@example.com' AS email";
    home.app.watches.add(watch('Shown', people));
    final shown = await heard('Shown') as Rang;
    expect((shown.failed, shown.personal, shown.connection), (false, true, w.title));
    expect(shown.text, contains('anna@example.com'));
    await home.app.setVeil(true);
    home.app.watches.add(watch('Hidden', people));
    final hidden = await heard('Hidden') as Rang;
    expect(hidden.personal, isTrue);
    expect(hidden.text, allOf(contains(Core.veil), isNot(contains('anna'))));
    await home.app.setVeil(false);
    home.app.watches.add(watch('Broken', 'SELECT nothing FROM nowhere'));
    expect((await heard('Broken')).failed, isTrue);

    final folder = Directory.systemTemp.createTempSync('wb-events');
    await home.app.timed.run(Timed(w: w, name: 'Export', folder: folder.path, sql: 'SELECT 1 AS n'));
    final made = await heard('Export') as Made;
    expect((made.failed, File(made.file!).existsSync()), (false, true));
    await home.app.timed.run(Timed(w: w, name: 'No export', folder: folder.path, sql: 'SELECT nothing FROM nowhere'));
    final not = await heard('No export') as Made;
    expect((not.failed, not.file), (true, null));

    // An extension that fails is told of; the rest goes on.
    await home.app.timed.run(Timed(w: w, name: 'Trouble', folder: folder.path, sql: 'SELECT 1 AS n'));
    await until('its failure', () => home.app.log.any((l) => l.message.contains('the sample cannot tell it')));
    [...home.app.watches.all].forEach(home.app.watches.remove);
    folder.deleteSync(recursive: true);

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
  }, timeout: const Timeout(Duration(minutes: 3)));
}
