// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

import 'dart:ui' show PointerDeviceKind;

import 'package:flutter_test/flutter_test.dart';
import 'package:integration_test/integration_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:workbench/core.dart';
import 'package:workbench/diagram.dart';
import 'package:workbench/main.dart';
import 'package:workbench/ui.dart' hide fail;

import 'support.dart';

void main() {
  IntegrationTestWidgetsFlutterBinding.ensureInitialized();
  setUpAll(useOwnFolder);

  testWidgets('a query put together with the mouse', (t) async {
    addTearDown(t.view.reset);
    t.view.devicePixelRatio = 1;
    t.view.physicalSize = const Size(1240, 820);
    forgetPages();
    await t.pumpWidget(const WorkbenchApp());
    await t.pump(const Duration(milliseconds: 200));
    final w = t.app.scratch('built');
    await t.until('it', () => w.linkState == 'ready');
    await t.run('CREATE TABLE customers (id int PRIMARY KEY, name text, city text)');
    await t.run(
      'CREATE TABLE orders (id int PRIMARY KEY, customer int REFERENCES customers (id), price numeric(8,2), place text)',
    );
    await t.run("INSERT INTO customers VALUES (1, 'Anna', 'Pécs'), (2, 'Bea', 'Győr')");
    await t.run("INSERT INTO orders VALUES (1, 1, 10, 'Pécs'), (2, 1, 20, 'Győr'), (3, 2, 5, 'Győr')");
    await t.until('its tables', () => w.tables.length == 2);

    BuilderPage.show(t.element(find.byType(Home)), t.app, w);
    await t.until('the page', () => find.byType(BuilderPage).evaluate().isNotEmpty);
    await t.pumpUntilSettled();
    final page = t.state<BuilderPageState>(find.byType(BuilderPage));
    await t.tap(find.text('Choose tables…'));
    await t.pumpUntilSettled();
    await t.tap(find.text('customers'));
    await t.tap(find.text('orders'));
    await t.pump();
    await t.tap(find.descendant(of: find.byType(AlertDialog), matching: find.byType(FilledButton)));
    await t.pumpUntilSettled();
    expect([for (final x in page.asked.tables) x.table.path], ['customers', 'orders']);
    // Joined by the relation between them, without a word.
    expect(page.asked.joins, hasLength(1));
    expect(page.sql, contains('JOIN orders o ON o.customer = c.id'));

    /// Where a column is on the screen.
    Offset at(int table, String column) {
      final d = page.drawing!.tables[table];
      final paper = find.descendant(of: find.byType(BuilderPage), matching: find.byWidgetPredicate(page.isPaper));
      return t.getTopLeft(paper) + page.onScreen(Offset(d.rect.center.dx, d.lineOf(column)));
    }

    await t.tapAt(at(0, 'name'));
    await t.pump();
    await t.tapAt(at(1, 'price'));
    await t.pump();
    expect([for (final f in page.asked.fields) f['column']], ['name', 'price']);
    await t.tap(find.text('As it is ▾').last);
    await t.pumpUntilSettled();
    await t.tap(find.text('Sum').last);
    await t.pumpUntilSettled();
    await t.tap(find.byTooltip('Not sorted by it').last);
    await t.pump();
    expect(page.sql, contains('sum(o.price) AS sum_price'));
    expect(page.sql, contains('GROUP BY c.name'));
    expect(page.sql, contains('ORDER BY sum(o.price)'));

    // One column drawn to another joins them by that too.
    final mouse = await t.startGesture(at(0, 'city'), kind: PointerDeviceKind.mouse);
    for (var i = 1; i <= 10; i++) {
      await mouse.moveTo(Offset.lerp(at(0, 'city'), at(1, 'place'), i / 10)!);
      await t.pump(const Duration(milliseconds: 20));
    }
    await mouse.up();
    await t.pumpUntilSettled();
    expect(page.sql, contains('ON o.customer = c.id AND o.place = c.city'));

    await t.tap(find.text('Add a condition…'));
    await t.pumpUntilSettled();
    await t.tap(find.text('Column'));
    await t.pumpUntilSettled();
    await t.tap(find.text('customers.name').last);
    await t.pumpUntilSettled();
    await t.enterText(find.widgetWithText(TextField, 'Value'), 'Anna');
    await t.pump();
    await t.tap(find.widgetWithText(MainButton, 'Done'));
    await t.pumpUntilSettled();
    expect(page.sql, contains("WHERE c.name = 'Anna'"));

    await t.tap(find.widgetWithText(MainButton, 'Run'));
    await t.until('its rows', () => t.workspace != w && t.workspace.hasResult && !t.workspace.running);
    final row = Core.window(t.workspace.run!, 0, 1, [0, 1])!;
    expect((row.text(0, 0), row.text(0, 1)), ('Anna', '10.00'));

    // It is there as it was left.
    BuilderPage.show(t.element(find.byType(Home)), t.app, w);
    await t.pumpUntilSettled();
    expect(find.textContaining('customers.name is Anna'), findsOneWidget);
    await t.tap(find.byTooltip('Begin again'));
    await t.pump();
    expect(find.text('Choose tables…'), findsOneWidget);
  });
}
