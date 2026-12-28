// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

import 'package:flutter_test/flutter_test.dart';
import 'package:integration_test/integration_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:workbench/alike.dart';
import 'package:workbench/core.dart';
import 'package:workbench/finding.dart';
import 'package:workbench/main.dart';
import 'package:workbench/model.dart';
import 'package:workbench/renaming.dart';
import 'package:workbench/ui.dart' hide fail;

import 'support.dart';

void main() {
  IntegrationTestWidgetsFlutterBinding.ensureInitialized();
  setUpAll(useOwnFolder);

  Future<void> start(WidgetTester t) async {
    forgetPages();
    await t.pumpWidget(const WorkbenchApp());
    await t.pump(const Duration(milliseconds: 200));
  }

  Future<Workspace> open(WidgetTester t, String name) async {
    final w = t.app.scratch(name);
    await t.until('it', () => w.linkState == 'ready');
    return w;
  }

  String cell(Workspace w, int row, int column) => Core.window(w.run!, row, 1, [column])!.text(0, 0);

  testWidgets('the rows of two tables compared, and made alike', (t) async {
    await start(t);
    final like = await open(t, 'like');
    await t.run('CREATE TABLE people (id int PRIMARY KEY, name text, n numeric(8,2))');
    await t.run("INSERT INTO people VALUES (1, 'Anna', 1), (2, 'Bea', 2.5), (3, 'Cili', 3)");
    await t.until('its table', () => like.tables.isNotEmpty);
    final w = await open(t, 'mine');
    await t.run('CREATE TABLE people (id int PRIMARY KEY, name text, n numeric(8,2))');
    await t.run("INSERT INTO people VALUES (1, 'Anna', 1), (2, 'Beáta', 2.5), (4, 'Dóra', 4)");
    await t.until('its table', () => w.tables.isNotEmpty);

    RowsPage.show(t.element(find.byType(Home)), t.app, w, w.tables.single);
    await t.until('the page', () => find.byType(RowsPage).evaluate().isNotEmpty);
    await t.pumpUntilSettled();
    final page = t.state<RowsPageState>(find.byType(RowsPage));
    expect((page.like, page.other?.name), (like, 'people'));
    expect(page.key, {'id'});

    await t.reach(find.widgetWithText(FilledButton, 'Compare'));
    await t.until('what differs', () => page.found != null);
    await t.pumpUntilSettled();
    final f = page.found!;
    expect((f['same'], f['new'], f['changed'], f['gone']), (1, 1, 1, 1));
    // What would be deleted is not chosen by itself.
    expect(page.chosen.length, 2);
    await t.reach(find.text('Choose all'));
    expect(page.chosen.length, 3);

    await t.tap(find.widgetWithText(MainButton, 'Apply…'));
    await t.pumpUntilSettled();
    expect(find.text('1 of them are deleted.'), findsOneWidget);
    await t.tap(find.widgetWithText(MainButton, 'Apply'));
    await t.until('they are alike', () => page.found != null && page.rows.isEmpty);
    await t.pumpUntilSettled();
    expect(find.text('They are alike: 3 rows.'), findsOneWidget);
    Navigator.of(t.element(find.byType(RowsPage))).pop();
    await t.pumpUntilSettled();
    await t.run('SELECT name FROM people ORDER BY id');
    expect([for (var i = 0; i < 3; i++) cell(w, i, 0)], ['Anna', 'Bea', 'Cili']);
  });

  testWidgets('a text found in every table, and its rows opened', (t) async {
    await start(t);
    final w = await open(t, 'searched');
    await t.run('CREATE TABLE a (id int PRIMARY KEY, mail text)');
    await t.run('CREATE TABLE b (id int PRIMARY KEY, note text, n int)');
    await t.run("INSERT INTO a VALUES (1, 'anna@example.com'), (2, 'bea@example.com')");
    await t.run("INSERT INTO b VALUES (1, 'sent to Anna@Example.com', 77123)");
    await t.until('its tables', () => w.tables.length == 2);

    FindPage.show(t.element(find.byType(Home)), t.app, w);
    await t.until('the page', () => find.byType(FindPage).evaluate().isNotEmpty);
    await t.pumpUntilSettled();
    final page = t.state<FindPageState>(find.byType(FindPage));
    final field = find.widgetWithText(TextField, 'What to look for');
    Future<List<Object?>> look(String text) async {
      await t.tap(field);
      await t.enterText(field, text);
      await t.pump();
      await t.tap(find.widgetWithText(MainButton, 'Find'));
      await t.pump();
      await t.until('what is found', () => page.found != null);
      await t.pumpUntilSettled();
      return [for (final h in page.found!['hits'] as List) (h as Map)['table']];
    }

    expect(await look('77123'), isEmpty);
    expect(find.text('It is in none of 2 tables.'), findsOneWidget);
    await t.tap(find.text('In numbers and dates too'));
    await t.pump();
    expect(await look('77123'), ['b']);
    expect(await look('anna@'), ['a', 'b']);

    final before = t.app.open.length;
    await t.tap(find.widgetWithText(ListTile, 'a'));
    await t.until('a page of its rows', () => t.app.open.length == before + 1 && t.workspace.hasResult);
    await t.until('the rows', () => !t.workspace.running);
    expect(cell(t.workspace, 0, 1), 'anna@example.com');
  });

  testWidgets('a column renamed with all that speaks of it', (t) async {
    await start(t);
    final w = await open(t, 'renamed');
    await t.run('CREATE TABLE people (id int PRIMARY KEY, name text)');
    await t.run("INSERT INTO people VALUES (1, 'Anna')");
    await t.run('CREATE VIEW named AS SELECT id, name FROM people');
    await t.run(r'CREATE FUNCTION who(x int) RETURNS text LANGUAGE sql AS $$ SELECT name FROM people WHERE id = x $$');
    await t.until('its table', () => w.tables.length == 2);
    const query = {'name': 'Everybody', 'sql': 'SELECT p.name FROM people p'};
    final kept = Core.ask({
      'op': 'save_query',
      'query': {...query, 'id': '', 'tags': <String>[], 'connection': '', 'params': <Object>[]},
    });
    addTearDown(() => Core.ask({'op': 'unsave_query', 'id': kept}));

    RenamePage.show(t.element(find.byType(Home)), t.app, w, w.tables.firstWhere((t) => t.name == 'people'));
    await t.until('the page', () => find.byType(RenamePage).evaluate().isNotEmpty);
    await t.pumpUntilSettled();
    final page = t.state<RenamePageState>(find.byType(RenamePage));
    await t.tap(find.text('The table people'));
    await t.pumpUntilSettled();
    await t.tap(find.text('name').last);
    await t.pumpUntilSettled();
    await t.enterText(find.widgetWithText(TextField, 'New name'), 'full_name');
    await t.pump();
    await t.tap(find.text('Look for it'));
    await t.until('what speaks of it', () => page.found != null);
    await t.pumpUntilSettled();
    expect({for (final p in page.places) p['word']}, {'VIEW', 'FUNCTION', 'QUERY'});
    // The view follows by itself: the other two are to be changed.
    expect(page.chosen.length, 2);
    await t.tap(find.widgetWithText(MainButton, 'Rename…'));
    await t.pumpUntilSettled();
    await t.tap(find.widgetWithText(MainButton, 'Rename'));
    await t.until('the end', () => find.byType(RenamePage).evaluate().isEmpty);
    await t.until('it again', () => w.linkState == 'ready' && !w.running);
    await t.pumpUntilSettled();
    await t.run('SELECT who(1), (SELECT name FROM named), full_name FROM people');
    expect([for (var i = 0; i < 3; i++) cell(w, 0, i)], ['Anna', 'Anna', 'Anna']);
    final now = (Core.ask({'op': 'queries'}) as List).firstWhere((q) => (q as Map)['id'] == kept) as Map;
    expect(now['sql'], 'SELECT p.full_name AS name FROM people p');
  });
}
