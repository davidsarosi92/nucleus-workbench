// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

import 'dart:io';
import 'dart:ui' as ui;

import 'package:flutter_test/flutter_test.dart';
import 'package:integration_test/integration_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:workbench/main.dart';
import 'package:workbench/map.dart';

import 'support.dart';

void main() {
  IntegrationTestWidgetsFlutterBinding.ensureInitialized();
  setUpAll(useOwnFolder);

  testWidgets('a result on a map', (t) async {
    // What answers as the street map does, with one blue picture.
    final r = ui.PictureRecorder();
    Canvas(r).drawPaint(Paint()..color = Colors.blue);
    final image = await r.endRecording().toImage(256, 256);
    final png = (await image.toByteData(format: ui.ImageByteFormat.png))!.buffer.asUint8List();
    final asked = <String>[];
    final server = await HttpServer.bind(InternetAddress.loopbackIPv4, 0);
    server.listen((q) async {
      asked.add(q.uri.path);
      q.response.add(png);
      await q.response.close();
    });
    addTearDown(() => server.close(force: true));
    Streets.server = 'http://127.0.0.1:${server.port}';

    forgetPages();
    await t.pumpWidget(const WorkbenchApp());
    await t.pump(const Duration(milliseconds: 200));
    final w = t.app.scratch('places');
    await t.until('it', () => w.linkState == 'ready');

    ResultMapState page() => t.state<ResultMapState>(find.byType(ResultMap));
    Future<void> onMap(String sql, int places) async {
      await t.run(sql);
      w.toggleMap(w.run!);
      await t.until('$places places', () => find.byType(ResultMap).evaluate().isNotEmpty && page().places == places);
      await t.pumpUntilSettled();
      expect(page().error, null);
    }

    await onMap(
      "SELECT * FROM (VALUES ('Budapest', 47.4979, 19.0402, 'office'), ('Szeged', 46.2530, 20.1414, 'shop'), "
      "('Győr', 47.6875, 17.6504, 'shop'), ('Nowhere', NULL, NULL, 'shop')) AS t(name, lat, lon, kind)",
      3,
    );
    // All of them are seen, and the one without a place is told of.
    final area = t.getRect(find.byKey(const ValueKey('map')));
    for (final m in page().marks) {
      expect((Offset.zero & area.size).contains(m.at), true, reason: '${m.at} in ${area.size}');
    }
    expect(find.text('1 rows have no place.'), findsOneWidget);

    // One that is tapped tells its row.
    final map = find.byKey(const ValueKey('map'));
    await t.tapAt(t.getTopLeft(map) + page().marks.first.at);
    await t.pumpUntilSettled();
    expect(page().chosen, 0);
    expect(find.textContaining('Budapest', findRichText: true), findsWidgets);
    final before = page().zoom;
    await t.tap(find.byTooltip('Nearer'));
    await t.pumpUntilSettled();
    expect(page().zoom, before + 1);
    await t.tap(find.byTooltip('All of them'));
    await t.pumpUntilSettled();
    expect(page().zoom, before);

    // Nothing is asked for from anybody until the user says so.
    expect(asked, isEmpty);
    await t.tap(find.byTooltip('Show streets'));
    await t.pumpUntilSettled();
    await t.tap(find.widgetWithText(FilledButton, 'Show streets'));
    await t.until('the streets', () => asked.isNotEmpty);
    await t.pumpUntilSettled();
    expect(asked.first, matches(RegExp(r'^/\d+/\d+/\d+\.png$')));
    await t.tap(find.byTooltip('Without streets'));
    await t.pumpUntilSettled();

    // Areas and lines, and many points: heaps of them.
    await onMap(
      "SELECT 'a' AS n, 'POLYGON((16 46, 22 46, 22 48, 16 48, 16 46))' AS shape "
      "UNION ALL SELECT 'b', 'LINESTRING(16 47, 22 47)'",
      2,
    );
    await onMap(
      'SELECT i, 46 + (i * 37 % 1000) / 500.0 AS latitude, 17 + (i * 91 % 1000) / 250.0 AS longitude '
      'FROM generate_series(1, 20000) AS g(i)',
      20000,
    );
    final heaps = page().marks;
    expect(heaps.length, lessThan(2000));
    expect(heaps.fold(0, (n, h) => n + h.n), 20000);

    await t.run('SELECT 1 AS one');
    w.toggleMap(w.run!);
    await t.until('that there is none', () => find.textContaining('There is no place in it').evaluate().isNotEmpty);
    w.toggleMap(w.run!);
    await t.pumpUntilSettled();
    expect(find.byType(ResultMap), findsNothing);
  });
}
