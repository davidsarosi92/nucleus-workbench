// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

// All that comes with the workbench is found from an app built on it.

import 'dart:convert';
import 'dart:io';

import 'package:flutter/widgets.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:integration_test/integration_test.dart';
import 'package:workbench/core.dart';
import 'package:workbench/here.dart';
import 'package:workbench/main.dart';
import 'package:workbench/map.dart';
import 'package:workbench/marks.dart';
import 'package:workbench/report.dart';
import 'package:workbench/tour.dart';
import 'package:workbench/updates.dart';
import 'package:workbench/watch.dart';
import 'package:workbench/words.dart';

void main() {
  IntegrationTestWidgetsFlutterBinding.ensureInitialized();

  testWidgets('what comes with the workbench is there', (t) async {
    Watches.tellsSystem = false;
    Updates.looksItself = false;
    ServersHere.ports = null;
    Core.init(data: Directory.systemTemp.createTempSync('wb-inside').path);
    await t.pumpWidget(const WorkbenchApp());
    await t.pump(const Duration(milliseconds: 200));
    final app = t.state<HomeState>(find.byType(Home, skipOffstage: false)).app;

    // The core, and the tour's text.
    await Tour.start(app);
    final w = app.active!;
    expect(w.tour!.steps, isNotEmpty);
    final from = DateTime.now();
    while (w.linkState != 'ready') {
      if (DateTime.now().difference(from).inSeconds > 50) fail('never ready: ${w.linkState}, ${app.trouble}');
      await t.pump(const Duration(milliseconds: 20));
    }

    for (final l in languages.keys) {
      await speak(l);
      expect(language.value, l);
      if (l != 'en') expect(tr('Settings'), isNot('Settings'), reason: l);
    }
    await speak('en');
    expect((await World.read()).lands, isNotEmpty);
    await DbMark.ready();
    final pdf = await reportPdf(Report(title: 'Eladások', under: '', parts: const []));
    expect(latin1.decode(pdf.sublist(0, 5)), '%PDF-');

    // The marks as they are drawn on the screen.
    await t.pumpWidget(const Directionality(textDirection: TextDirection.ltr, child: DbMark({'driver': 'nucleus'})));
    await t.pumpAndSettle();
    expect(t.takeException(), isNull);
  });
}
