// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

// Pictures of the app at a desktop's and a phone's size, written to SHOTS;
// a layout that overflows fails here on its own.

import 'dart:io';
import 'dart:ui' as ui;

import 'package:flutter/rendering.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:integration_test/integration_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:workbench/main.dart';

const shots = String.fromEnvironment('SHOTS');

/// A nucleus server on this machine with the demo tables: pictures of it too.
const server = int.fromEnvironment('SERVER');

const join = '''
SELECT o.id, c.name, c.city, o.placed, o.paid,
       sum(l.quantity * p.price) AS total
FROM orders o
JOIN customers c ON c.id = o.customer_id
JOIN order_lines l ON l.order_id = o.id
JOIN products p ON p.id = l.product_id
GROUP BY o.id, c.name, c.city, o.placed, o.paid
ORDER BY total DESC''';

void main() {
  IntegrationTestWidgetsFlutterBinding.ensureInitialized();
  for (final (name, width, height) in [('desktop', 1200.0, 760.0), ('phone', 390.0, 800.0)]) {
    testWidgets(name, (t) async {
      final key = GlobalKey();
      await t.pumpWidget(
        Align(
          alignment: Alignment.topLeft,
          child: OverflowBox(
            alignment: Alignment.topLeft,
            minWidth: width,
            maxWidth: width,
            minHeight: height,
            maxHeight: height,
            child: RepaintBoundary(
              key: key,
              child: MediaQuery(
                data: MediaQueryData(size: Size(width, height)),
                child: MaterialApp(
                  debugShowCheckedModeBanner: false,
                  theme: ThemeData(colorSchemeSeed: const Color(0xFF2F6FDE), visualDensity: VisualDensity.compact),
                  home: const Home(),
                ),
              ),
            ),
          ),
        ),
      );
      Future<void> shot(String part) async {
        await t.pump(const Duration(milliseconds: 300));
        if (shots.isEmpty) return;
        final image = await (key.currentContext!.findRenderObject()! as RenderRepaintBoundary).toImage(pixelRatio: 1.5);
        final png = await image.toByteData(format: ui.ImageByteFormat.png);
        File('$shots/$name-$part.png').writeAsBytesSync(png!.buffer.asUint8List());
      }

      await shot('connect');
      final home = t.state<HomeState>(find.byType(Home));
      final w = home.workspace;
      w.connect('Scratch database', {'driver': 'local', 'path': ':memory:'});
      Future<void> run(String sql) async {
        home.sql.value = TextEditingValue(
          text: sql,
          selection: TextSelection.collapsed(offset: sql.length),
        );
        home.run();
        for (var i = 0; w.running && i < 1000; i++) {
          await t.pump(const Duration(milliseconds: 20));
        }
        expect(w.phase, 'done', reason: '${w.error}');
      }

      await run('CREATE TABLE customers (id int PRIMARY KEY, name text, joined date)');
      await run('CREATE TABLE orders (id int PRIMARY KEY, customer_id int REFERENCES customers(id), total numeric)');
      await run(
        "SELECT i AS id, CASE WHEN i % 7 = 0 THEN NULL ELSE 'Customer ' || i::text END AS name, i * 1.25 AS total, "
        "TIMESTAMP '2024-01-01' + i * INTERVAL '1 hour' AS placed, i % 3 = 0 AS paid FROM generate_series(1, 200000) AS g(i)",
      );
      await shot('result');
      home.show(1); // below the window's edge on a small screen: not tapped
      await t.pump();
      await t.enterText(find.byType(TextField), 'SELECT c.name, o.total\nFROM customers c\nJOIN ');
      await shot('editor');
      if (server != 0) {
        w.connect('nucleus@127.0.0.1:$server', {
          'driver': 'nucleus',
          'host': '127.0.0.1',
          'port': server,
          'user': 'nucleus',
          'password': 'nucleus',
        });
        for (var i = 0; w.tables.isEmpty && i < 500; i++) {
          await t.pump(const Duration(milliseconds: 20));
        }
        await run(join);
        if (name == 'desktop') await t.tap(find.text('orders'));
        await shot('server');
        home.show(0);
        await shot('server-tables');
        home.sql.text = 'SELECT nme FROM customers';
        home.run();
        for (var i = 0; w.running && i < 500; i++) {
          await t.pump(const Duration(milliseconds: 20));
        }
        await shot('server-error');
      }
      w.disconnect();
      await t.pump();
    });
  }
}
