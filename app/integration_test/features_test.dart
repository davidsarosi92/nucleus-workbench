// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

import 'package:workbench/edits.dart';
import 'package:flutter/gestures.dart';

import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:ui' show AppExitResponse, PointerDeviceKind;

import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:integration_test/integration_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:workbench/agents.dart';
import 'package:workbench/assistant.dart';
import 'package:workbench/cells.dart';
import 'package:workbench/chart.dart';
import 'package:workbench/closing.dart';
import 'package:workbench/updates.dart';
import 'package:workbench/connections.dart';
import 'package:workbench/core.dart';
import 'package:workbench/costs.dart';
import 'package:workbench/editor.dart';
import 'package:workbench/compare.dart';
import 'package:workbench/design.dart';
import 'package:workbench/diagram.dart';
import 'package:workbench/dictionary.dart';
import 'package:workbench/editing.dart';
import 'package:workbench/export.dart';
import 'package:workbench/files.dart';
import 'package:workbench/notebook.dart';
import 'package:workbench/ollama.dart';
import 'package:workbench/reaching.dart';
import 'package:workbench/similar.dart';
import 'package:workbench/types.dart';
import 'package:workbench/status_bar.dart' show count, small;
import 'package:workbench/grid.dart';
import 'package:workbench/here.dart';
import 'package:workbench/main.dart';
import 'package:workbench/migrate.dart';
import 'package:workbench/migrations.dart';
import 'package:workbench/model.dart';
import 'package:workbench/palette.dart';
import 'package:workbench/past.dart';
import 'package:workbench/plan.dart';
import 'package:workbench/queries.dart';
import 'package:workbench/result_chart.dart';
import 'package:workbench/results.dart';
import 'package:workbench/roles.dart';
import 'package:workbench/routines.dart';
import 'package:workbench/schedules.dart';
import 'package:workbench/server.dart';
import 'package:workbench/settings.dart';
import 'package:workbench/watch.dart';
import 'package:workbench/dashboard.dart';
import 'package:workbench/databases.dart';
import 'package:workbench/timed.dart';
import 'package:workbench/ui.dart' hide fail;
import 'package:workbench/words.dart';

import 'support.dart';

void main() {
  IntegrationTestWidgetsFlutterBinding.ensureInitialized();
  setUpAll(useOwnFolder);

  /// The window's size, as 1024x680: on a small screen it is not what the app
  /// asks for, and what a test touches must be in sight there too.
  const window = String.fromEnvironment('WINDOW');

  Future<void> start(WidgetTester t, {bool sized = false, bool again = false}) async {
    if (!again) forgetPages();
    if (window.isNotEmpty && !sized) {
      final [w, h] = [for (final n in window.split('x')) double.parse(n)];
      t.view.devicePixelRatio = 1;
      t.view.physicalSize = Size(w, h);
      addTearDown(t.view.reset);
    }
    await t.pumpWidget(const WorkbenchApp());
    await t.pump(const Duration(milliseconds: 200));
  }

  String cell(Workspace w, int row, int column) => Core.window(w.run!, row, 1, [column])!.text(0, 0);

  testWidgets('the tour, every step of it', (t) async {
    await start(t);
    await t.tap(find.text('Tour of nucleus'));
    await t.until('the tour', () => t.app.active?.tour != null);
    final w = t.workspace;
    await t.until('its database', () => w.linkState == 'ready');
    final steps = w.tour!.steps;
    expect(steps.length, greaterThan(10));
    for (var i = 0; i < steps.length; i++) {
      await t.pump();
      expect(w.tour!.at, i);
      expect(steps[i].text, isNotEmpty);
      await t.tap(find.text('Run this step'));
      await t.until(
        'step ${i + 1}',
        () => !w.running && w.results.length == Core.statements(w.conn, steps[i].sql).length,
      );
      expect(w.phase, 'done', reason: '${steps[i].title}: ${w.error}');
      if (w.results.length > 1) {
        final last = w.run;
        await t.pump();
        w.choose(w.results.first.run);
        await t.pump();
        expect(w.run, isNot(last));
      }
      if (i + 1 < steps.length) await t.tap(find.text('Next'));
    }
    t.app.close(w);
    await t.pump();
  });

  testWidgets('a plan drawn, and a query examined', (t) async {
    await start(t);
    final w = t.app.scratch('S');
    await t.run('CREATE TABLE o (id int PRIMARY KEY, c int)');
    await t.run('INSERT INTO o SELECT i, i % 9 FROM generate_series(1, 20000) AS g(i)');
    w.sql.text = 'SELECT c, count(*) FROM o WHERE id > 5 GROUP BY c';
    expect(w.explain(measure: true), isNull);
    await t.until('the plan', () => !w.running && w.rows > 0);
    await t.pump();
    expect(find.byType(PlanView), findsOneWidget);
    expect(find.textContaining('× off'), findsWidgets);
    w.sql.text = 'SELECT * FROM o WHERE c = 5';
    expect(w.examine(), isNull);
    await t.until('the findings', () => !w.running && w.rows > 0);
    await t.pump();
    await t.tap(find.text('Put in the editor').first);
    expect(w.sql.text, contains('CREATE INDEX ON o (c)'));
    w.sql.text = 'DELETE FROM o';
    expect(w.explain(measure: true), isNotNull);
    expect(w.examine(), isNotNull);
    expect(w.follow(), isNotNull);
    t.app.close(w);
    await t.pump();

    // PostgreSQL's plans too: a loop's time times its loops.
    final p = readPlan([
      'Nested Loop  (cost=0.29..9.32 rows=1 width=8) (actual time=0.010..5.000 rows=3.00 loops=1)',
      '  Join Filter: (a.x = b.x)',
      '  ->  Seq Scan on a  (cost=0.00..1.01 rows=1 width=4) (actual time=0.005..1.000 rows=1.00 loops=1)',
      '  ->  Index Scan on b  (cost=0.29..8.31 rows=1 width=4) (actual time=0.004..1.500 rows=3.00 loops=2)',
      'Planning Time: 0.1 ms',
    ]);
    expect(p.nodes.map((n) => (n.depth, n.text)), [(0, 'Nested Loop'), (1, 'Seq Scan on a'), (1, 'Index Scan on b')]);
    expect(p.nodes.map((n) => n.own), [1.0, 1.0, 3.0]);
    expect(p.nodes[0].details, ['Join Filter: (a.x = b.x)']);
    expect(p.notes, ['Planning Time: 0.1 ms']);
  });

  testWidgets('a result that keeps itself up to date', (t) async {
    await start(t);
    final w = t.app.scratch('S');
    await t.run('CREATE TABLE o (id int PRIMARY KEY, n int)');
    await t.run('INSERT INTO o VALUES (1, 10)');
    final writer = t.app.another(w);
    await t.until('the page', () => writer.linkState == 'ready' && writer.tables.isNotEmpty);
    t.app.show(w);
    await t.pump();
    expect(w.follow('SELECT id, n FROM o ORDER BY id'), isNull);
    await t.until('it is live', () => w.live && w.rows == 1);
    expect(w.working, isFalse);
    final before = w.revision;
    writer.execute('INSERT INTO o VALUES (2, 20), (3, 30)');
    await t.until('the rows', () => w.rows == 3);
    expect(w.revision, greaterThan(before));
    await t.until('the writer', () => !writer.running);
    writer.execute('UPDATE o SET n = 11 WHERE id = 1');
    await t.until('the change', () => [for (var i = 0; i < 3; i++) cell(w, i, 1)].contains('11'));
    await t.pump();
    expect(find.textContaining('Live · 3 rows'), findsOneWidget);
    w.stop();
    await t.until('its end', () => !w.running);
    expect((w.phase, w.rows), ('done', 3));
    await t.run('SELECT 1');
    for (final x in [w, writer]) {
      t.app.close(x);
    }
    await t.pump();
  });

  testWidgets('a table as it was', (t) async {
    await start(t);
    final w = t.app.scratch('S');
    await t.run('CREATE TABLE o (id int PRIMARY KEY)');
    await t.run('INSERT INTO o VALUES (1), (2)');
    await t.until('the table', () => w.tables.isNotEmpty);
    await Future<void>.delayed(const Duration(milliseconds: 1100));
    final then = DateTime.now().toString();
    await Future<void>.delayed(const Duration(milliseconds: 100));
    await t.run('DELETE FROM o');
    for (final (button, rows) in [('Show', 2), ('Restore', 2)]) {
      showPast(t.element(find.byType(WorkspaceView)), w, w.tables.first);
      await t.pump(const Duration(milliseconds: 400));
      await t.enterText(find.descendant(of: find.byType(PastDialog), matching: find.byType(TextField)).first, then);
      await t.tap(find.text(button));
      await t.pump(const Duration(milliseconds: 400));
      await t.until('the rows then', () => !w.running);
      expect(w.phase, 'done', reason: '${w.error}');
      if (button == 'Show') expect(w.rows, rows);
    }
    await t.until('the new table', () => w.tables.any((x) => x.name == 'o_restored'));
    await t.run('SELECT * FROM o_restored');
    expect(w.rows, 2);
    t.app.close(w);
    await t.pump();
  });

  testWidgets('tables copied, first on a branch', (t) async {
    await start(t);
    final to = t.app.scratch('To');
    await t.until('it', () => to.linkState == 'ready' && to.branches.isNotEmpty);
    final from = t.app.scratch('From');
    await t.run('CREATE TABLE p (id int PRIMARY KEY, name text NOT NULL)');
    await t.run("INSERT INTO p SELECT i, 'n' || i::text FROM generate_series(1, 30000) AS g(i)");
    await t.run('CREATE TABLE q (id int PRIMARY KEY, p int REFERENCES p (id))');
    await t.run('INSERT INTO q VALUES (1, 1)');
    await t.until('the tables', () => from.tables.length == 2);
    Future<void> copy({required bool branch}) async {
      showMigrate(t.element(find.byType(Home)), t.app, from);
      await t.until('the form', () => find.byType(MigrateForm).evaluate().isNotEmpty);
      await t.pump(const Duration(milliseconds: 400));
      final f = t.state<MigrateFormState>(find.byType(MigrateForm));
      expect(f.target, to);
      f.branch = branch;
      await t.tap(find.text('Copy'));
      await t.until('the report', () => f.report != null);
      await t.pump();
      expect(f.report!.map((r) => (r['state'], r['rows'])).toSet(), {('copied', 30000), ('copied', 1)});
      await t.tap(find.text('Close'));
      await t.pump(const Duration(milliseconds: 400));
    }

    await copy(branch: true);
    final trial = t.workspace;
    expect(trial.branch, startsWith('copy-'));
    await t.until('the copies', () => trial.tables.length == 2);
    expect(to.tables, isEmpty);
    await copy(branch: false);
    await t.until('the copies', () => to.tables.length == 2);
    t.app.show(to);
    await t.pump();
    await t.run('SELECT count(*) FROM p');
    expect(cell(to, 0, 0), '30000');
    for (final w in [...t.app.open]) {
      t.app.close(w);
    }
    await t.pump();
  });

  testWidgets('the connection form, whole in a small window', (t) async {
    addTearDown(t.view.reset);
    t.view.devicePixelRatio = 1;
    for (final (size, whole) in [
      (const Size(800, 600), true),
      (const Size(1240, 820), true),
      (const Size(390, 780), true),
      (const Size(480, 420), false),
    ]) {
      t.view.physicalSize = size;
      await start(t, sized: true);
      showConnectionForm(t.element(find.byType(Home)), t.app);
      await t.pump(const Duration(milliseconds: 400));
      final all = Offset.zero & size;
      for (final other in [false, true]) {
        await t.tap(
          find.descendant(
            of: find.byType(SegmentedButton<bool>),
            matching: find.text(other ? 'Other database' : 'nucleus'),
          ),
        );
        await t.pump(const Duration(milliseconds: 400));
        final dialog = t.getRect(find.byType(ConnectionForm));
        expect(all.expandToInclude(dialog), all, reason: '$size');
        expect((dialog.center - all.center).distance, lessThan(1), reason: 'in the middle of $size');
        for (final b in ['Cancel', 'Connect once', 'Save and connect']) {
          expect(dialog.expandToInclude(t.getRect(find.text(b))), dialog, reason: '$b in $size');
        }
        final scroll = t.state<ScrollableState>(
          find.descendant(of: find.byType(ConnectionForm), matching: find.byType(Scrollable)).first,
        );
        if (whole) expect(scroll.position.maxScrollExtent, 0, reason: 'all is seen in $size, other: $other');
        if (size.width >= 800) {
          // In one line, on systems with wider letters too.
          t.platformDispatcher.textScaleFactorTestValue = 1.12;
          await t.pump(const Duration(milliseconds: 100));
          expect(
            t.getCenter(find.text('Cancel')).dy,
            moreOrLessEquals(t.getCenter(find.text('Save and connect')).dy, epsilon: 2),
            reason: 'the buttons in one line in $size',
          );
          t.platformDispatcher.clearTextScaleFactorTestValue();
          await t.pump(const Duration(milliseconds: 100));
        }
      }
      Navigator.pop(t.element(find.byType(ConnectionForm)));
      await t.pump(const Duration(milliseconds: 400));
    }
  });

  testWidgets('what cannot be reached opens no page', (t) async {
    await start(t);
    final app = t.app;
    Finder field(String label) => find.widgetWithText(TextField, label);
    // Into a field that lost the keyboard to a button.
    Future<void> type(String label, String text) async {
      await t.reach(field(label));
      await t.enterText(field(label), text);
      await t.pump();
    }

    Future<void> tap(String what) async {
      await t.reach(find.text(what));
      await t.pump();
    }

    // A new one: tried, and why not is said in the form.
    unawaited(showConnectionForm(t.element(find.byType(Home)), app));
    await t.pumpUntilSettled();
    await type('Port', '1');
    await tap('Test connection');
    await t.until('why not', () => find.byType(NoConnection).evaluate().isNotEmpty);
    expect((app.open.length, app.saved.length), (0, 0));
    await t.pumpUntilSettled();
    // Something else is to be connected to: that was not tried.
    await type('Port', '2');
    await t.pump();
    expect(find.byType(NoConnection), findsNothing);
    for (final how in ['Connect once', 'Save and connect']) {
      await tap(how);
      await t.until('why not', () => find.byType(NoConnection).evaluate().isNotEmpty);
      expect((app.open.length, app.coming.length, app.saved.length), (0, 0, 0), reason: how);
      expect(find.byType(ConnectionForm), findsOneWidget);
    }
    // It can be kept for when the server is there.
    await type('Name', 'Later');
    await tap('Save');
    await t.until('it is saved', () => app.saved.length == 1);
    await t.pumpUntilSettled();
    expect(find.byType(ConnectionForm), findsNothing);

    // From the list: no page either, and the way to the form.
    await tap('Later');
    await t.until('why not', () => find.byType(NoConnection).evaluate().isNotEmpty);
    await t.pumpUntilSettled();
    expect(app.open, isEmpty);
    await t.tap(find.descendant(of: find.byType(AlertDialog), matching: find.text('Edit')));
    await t.pumpUntilSettled();
    expect(find.byType(ConnectionForm), findsOneWidget);
    Navigator.pop(t.element(find.byType(ConnectionForm)));
    await t.pumpUntilSettled();

    // What is there answers, and opens its page.
    final target = {'driver': 'local', 'path': ':memory:reach'};
    final a = await t.runAsync(() => Core.slow({'op': 'try', 'target': target})) as Map;
    expect(('${a['server']}'.contains('nucleus'), a['error']), (true, null));
    final page = app.reach('There', target: target);
    expect(app.open, isEmpty);
    await t.until('its page', () => app.open.length == 1);
    expect((await page).page, app.active);
    // One that is given up opens none, and is not told of.
    final given = app.reach('Given up', target: target);
    app.giveUp(app.coming.keys.single);
    expect((await given), (page: null, error: null));
    await t.pump(const Duration(milliseconds: 300));
    expect((app.open.length, app.coming.length), (1, 0));

    // With a server at hand: what is right works, a wrong password does not.
    const server = int.fromEnvironment('SERVER');
    if (server > 0) {
      app.show(null);
      await t.pumpUntilSettled();
      unawaited(showConnectionForm(t.element(find.byType(Home)), app));
      await t.pumpUntilSettled();
      await type('Port', '$server');
      await type('Password', 'wrong');
      await tap('Test connection');
      await t.until('why not', () => find.byType(NoConnection).evaluate().isNotEmpty);
      await type('Password', 'nucleus');
      await tap('Test connection');
      await t.until('that it works', () => find.textContaining('It works: ').evaluate().isNotEmpty);
      expect(app.open.length, 1);
      await tap('Connect once');
      await t.until('its page', () => app.open.length == 2);
      await t.pumpUntilSettled();
      expect(find.byType(ConnectionForm), findsNothing);
    }
    await app.forget(app.saved.single);
  });

  testWidgets('a table designed, changed, drawn and dropped', (t) async {
    await start(t);
    final app = t.app, w = app.scratch('Design');
    await t.until('it', () => w.linkState == 'ready');
    await t.run('CREATE TABLE customers (id int PRIMARY KEY, name text)');
    await t.until('the table', () => w.tables.length == 1);
    Finder field(String label) => find.widgetWithText(TextFormField, label);
    Future<DesignPageState> open([String? table]) async {
      unawaited(DesignPage.show(t.element(find.byType(Home)), app, w, table: table));
      await t.pump();
      await t.pump(const Duration(milliseconds: 500));
      final s = t.state<DesignPageState>(find.byType(DesignPage));
      await t.until('the tables', () => s.draft != null);
      await t.pump();
      return s;
    }

    Future<void> part(String name) async {
      await t.tap(find.textContaining(name).first);
      await t.pumpAndSettle();
    }

    var d = await open();
    await t.enterText(field('Table name'), 'orders');
    await t.tap(find.text('Add column'));
    await t.pump();
    // Typed letter by letter: what the draft is told between does not take the field away.
    final name = find.descendant(of: field('Name').last, matching: find.byType(EditableText));
    await t.tap(field('Name').last);
    await t.pumpUntilSettled();
    final typed = t.state<EditableTextState>(name);
    for (var i = 1; i <= 'customer'.length; i++) {
      typed.updateEditingValue(
        TextEditingValue(
          text: 'customer'.substring(0, i),
          selection: TextSelection.collapsed(offset: i),
        ),
      );
      await t.pumpUntilSettled();
      expect(typed.mounted && typed.widget.focusNode.hasFocus, isTrue, reason: 'after ${'customer'.substring(0, i)}');
    }
    expect(d.draft!.columns.last.name, 'customer');
    await part('Relations');
    await t.tap(find.text('Add relation'));
    await t.pump(const Duration(milliseconds: 300));
    expect(d.statements, isEmpty);
    expect(d.problem, isNotNull);

    /// Chooses from a menu; that a tap got there is seen from the draft only.
    Future<void> choose(String field, String item, bool Function(DraftPart) chosen) async {
      for (var i = 0; i < 3; i++) {
        await t.ensureVisible(find.text(field));
        await t.pumpAndSettle();
        await t.tap(find.text(field));
        await t.pumpUntilSettled();
        await t.pumpAndSettle();
        await t.tap(find.text(item).last);
        await t.pumpUntilSettled();
        await t.pumpAndSettle();
        if (chosen(d.draft!.foreign.first)) return;
      }
      debugDumpApp();
      fail('$item was not chosen for $field: ${d.problem}, ${d.draft!.foreign.first.json}, ${t.view.physicalSize}');
    }

    await choose('Refers to', 'customers', (k) => k.json['to'] == 'customers');
    await t.until(
      'the next thing missing',
      () => d.problem?.contains('needs a column') ?? false,
      told: () => '${d.problem}, ${d.draft!.foreign.first.json}',
    );
    await t.pumpAndSettle();
    await choose('This column', 'customer', (k) => k.columns.single == d.draft!.columns.last);
    await t.until('the statement', () => d.statements.length == 1 && d.problem == null);
    expect(d.statements.single, contains('FOREIGN KEY (customer) REFERENCES customers (id)'));
    await t.tap(find.text('Create'));
    await t.until('it is made', () => w.tables.length == 2 && w.foreignKeys.length == 1);
    await t.pumpAndSettle();

    // A column renamed keeps what stands on it.
    d = await open('orders');
    await t.enterText(field('Name').last, 'who');
    await t.until('the change', () => d.statements.length == 1);
    expect(d.statements.single, 'ALTER TABLE orders RENAME COLUMN customer TO who');
    await t.tap(find.text('Apply'));
    await t.until('it is changed', () => w.foreignKeys.single.columns.single == 'who');
    await t.pumpAndSettle();
    expect(app.log.first.sql, contains('RENAME COLUMN'));

    unawaited(DiagramPage.show(t.element(find.byType(Home)), app, w));
    await t.pump();
    await t.pump(const Duration(milliseconds: 500));
    final page = t.state<DiagramPageState>(find.byType(DiagramPage));
    await t.until('the drawing', () => page.drawing != null);
    await t.pump();
    final drawing = page.drawing!;
    expect(drawing.relations, hasLength(1));
    final place = {for (final x in drawing.tables) x.table.name: x.place.dx};
    expect(place['customers'], lessThan(place['orders']!), reason: 'what is referred to is on the left');
    final colors = DiagramColors(Theme.of(t.element(find.byType(DiagramPage))).colorScheme);
    expect(drawing.svg(colors), allOf(contains('customers</text>'), contains('orders.who'), endsWith('</svg>\n')));
    final png = await t.runAsync(() => drawing.png(colors));
    expect(png!.sublist(1, 4), 'PNG'.codeUnits);
    // Moved by hand, and there again the next time.
    page.go('orders');
    await t.pump();
    final moved = drawing.tables.firstWhere((x) => x.table.name == 'orders');
    final was = moved.place;
    await t.dragFrom(t.getCenter(find.byType(DiagramPage)), const Offset(0, 120));
    await t.pump();
    expect(moved.place.dy, greaterThan(was.dy + 50));
    final now = moved.place;
    await t.pump(const Duration(milliseconds: 500));
    Navigator.pop(t.element(find.byType(DiagramPage)));
    await t.pumpAndSettle();
    unawaited(DiagramPage.show(t.element(find.byType(Home)), app, w));
    await t.pump();
    await t.pump(const Duration(milliseconds: 500));
    final again = t.state<DiagramPageState>(find.byType(DiagramPage));
    await t.until('the drawing', () => again.drawing != null);
    final there = again.drawing!.tables.firstWhere((x) => x.table.name == 'orders').place;
    expect((there - now).distance, lessThan(2));
    Navigator.pop(t.element(find.byType(DiagramPage)));
    await t.pumpAndSettle();

    unawaited(dropTable(t.element(find.byType(Home)), app, w, 'customers'));
    await t.until('the question', () => find.text('Drop customers?').evaluate().isNotEmpty);
    await t.pumpAndSettle();
    await t.tap(find.text('Drop'));
    await t.until('it is gone', () => w.tables.length == 1);
    await t.pumpAndSettle();
    app.close(w);
    await t.pump();
  });

  Future<DiagramPageState> diagram(WidgetTester t, Workspace w) async {
    unawaited(DiagramPage.show(t.element(find.byType(Home)), t.state<HomeState>(find.byType(Home)).app, w));
    await t.pump();
    await t.pump(const Duration(milliseconds: 500));
    final page = t.state<DiagramPageState>(find.byType(DiagramPage));
    await t.until('the drawing', () => page.drawing != null);
    await t.pump();
    return page;
  }

  testWidgets('A view is told from a table in the diagram', (t) async {
    await start(t);
    final app = t.state<HomeState>(find.byType(Home)).app;
    final w = app.scratch('Views');
    await t.until('it', () => w.linkState == 'ready');
    await t.run('CREATE TABLE sales (id int PRIMARY KEY, city text, amount int)');
    await t.run('CREATE MATERIALIZED VIEW by_city AS SELECT city, count(*) AS n FROM sales GROUP BY city');
    await t.until('both', () => w.tables.length == 2);
    expect([for (final x in w.tables) (x.name, x.isView)], unorderedEquals([('sales', false), ('by_city', true)]));

    final page = await diagram(t, w);
    final names = [for (final x in page.drawing!.tables) x.table.name];
    final line = page.drawing!.relations.single;
    expect((names[line.from], names[line.to], line.reads), ('by_city', 'sales', true));
    final colors = DiagramColors(Theme.of(t.element(find.byType(DiagramPage))).colorScheme);
    expect(page.drawing!.svg(colors), allOf(contains('by_city reads from sales'), contains('>materialized</text>')));

    // Without the lines, and without views at all.
    Future<void> choose(String what, int tables, int lines) async {
      await t.tap(find.descendant(of: find.byType(DiagramPage), matching: find.byTooltip('More')));
      await t.pumpAndSettle();
      await t.tap(find.text(what));
      await t.pumpAndSettle();
      await t.until(what, () => page.drawing!.tables.length == tables && page.drawing!.relations.length == lines);
    }

    await choose('What views read from', 2, 0);
    await choose('Views', 1, 0);
    await choose('Views', 2, 0);
    await choose('What views read from', 2, 1);

    // Its SQL is what it is changed by.
    page.go('by_city');
    await t.pumpAndSettle();
    final pages = app.open.length;
    await t.tap(find.text('Open its SQL'));
    await t.until('its SQL', () => app.open.length > pages && find.byType(DiagramPage).evaluate().isEmpty);
    await t.pumpAndSettle();
    expect(t.workspace.sql.text, contains('CREATE MATERIALIZED VIEW by_city'));
  });

  /// A PostgreSQL's address and its driver's jar.
  const jdbc = String.fromEnvironment('JDBC'), jar = String.fromEnvironment('JAR');

  // What nucleus has from 0.5.0 as well (`NEWER`, the port of such a server).
  const newer = int.fromEnvironment('NEWER');
  final both = <(String, bool, Future<Map<String, Object?>> Function())>[
    (
      'PostgreSQL',
      jdbc.isNotEmpty,
      () async {
        final d = await Core.slow({
          'op': 'driver_add',
          'files': [jar],
        }) as Map<String, dynamic>;
        return {'driver': 'jdbc', 'id': d['id'], 'url': jdbc, 'user': 'wb'};
      },
    ),
    (
      'nucleus',
      newer > 0,
      () async => {
        'driver': 'nucleus',
        'host': '127.0.0.1',
        'port': newer,
        'user': 'nucleus',
        'password': 'nucleus',
        'database': 'nucleus',
        'tls': false,
      },
    ),
  ];
  for (final (on, given, target) in both) {
    testWidgets('Schemas stand beside each other in the diagram, $on', skip: !given, (t) async {
      await start(t);
      final app = t.state<HomeState>(find.byType(Home)).app;
      app.connect(on, target: await target());
      final w = t.workspace;
      await t.until('it', () => w.linkState == 'ready' && w.schemas.isNotEmpty);
      for (final sql in [
        'DROP SCHEMA IF EXISTS wbd_crm CASCADE',
        'DROP SCHEMA IF EXISTS wbd_shop CASCADE',
        'CREATE SCHEMA wbd_crm',
        'CREATE SCHEMA wbd_shop',
        'CREATE TABLE wbd_crm.customer (id int PRIMARY KEY, name text, city text)',
        'CREATE TABLE wbd_crm.contact (id int PRIMARY KEY, customer int REFERENCES wbd_crm.customer, email text)',
        'CREATE TABLE wbd_shop.product (id int PRIMARY KEY, name text, price numeric(10,2))',
        'CREATE TABLE wbd_shop.customer (id int PRIMARY KEY, nick text)',
        'CREATE TABLE wbd_shop.orders (id int PRIMARY KEY, customer int REFERENCES wbd_crm.customer, product int REFERENCES wbd_shop.product, n int)',
        'CREATE VIEW wbd_shop.income AS SELECT c.city, sum(o.n * p.price) AS total FROM wbd_shop.orders o '
            'JOIN wbd_shop.product p ON p.id = o.product JOIN wbd_crm.customer c ON c.id = o.customer GROUP BY c.city',
        'CREATE MATERIALIZED VIEW wbd_crm.best AS SELECT * FROM wbd_shop.income',
      ]) {
        await t.run(sql);
      }
      await t.until('them', () => w.schemas.contains('wbd_shop') && w.tables.any((x) => x.name == 'best'));
      w.chooseSchema('wbd_shop');
      await t.until('the schema', () => w.schema == 'wbd_shop' && w.tables.any((x) => x.path == 'wbd_crm.customer'));
      final page = await diagram(t, w);
      expect(page.drawing!.tables, hasLength(4));
      expect(page.drawing!.frames, isEmpty);
      // Its key goes to the other schema's customer, not to this one's.
      List<String> lines() => [
        for (final r in page.drawing!.relations)
          '${page.drawing!.tables[r.from].table.path} ${r.reads ? '<' : '>'} ${page.drawing!.tables[r.to].table.path}',
      ];
      expect(lines(), unorderedEquals(['orders > product', 'income < orders', 'income < product']));
      await page.showSchemas(['wbd_crm']);
      await t.pumpAndSettle();
      expect(page.drawing!.tables, hasLength(7));
      expect(
        lines(),
        unorderedEquals([
          'orders > product',
          'orders > wbd_crm.customer',
          'wbd_crm.contact > wbd_crm.customer',
          'income < orders',
          'income < product',
          'income < wbd_crm.customer',
          'wbd_crm.best < income',
        ]),
      );
      final [a, b] = page.drawing!.frames.values.toList();
      expect(a.overlaps(b), isFalse);
      final colors = DiagramColors(Theme.of(t.element(find.byType(DiagramPage))).colorScheme);
      const shots = String.fromEnvironment('SEEN');
      if (shots.isNotEmpty) {
        await t.runAsync(() async => File('$shots/schemas.png').writeAsBytes(await page.drawing!.png(colors)));
        File('$shots/schemas.svg').writeAsStringSync(page.drawing!.svg(colors));
      }
      Navigator.pop(t.element(find.byType(DiagramPage)));
      await t.pumpAndSettle();
      // It is known the next time.
      final again = await diagram(t, w);
      expect(again.drawing!.frames, hasLength(2));
      Navigator.pop(t.element(find.byType(DiagramPage)));
      await t.pumpAndSettle();
      await t.run('DROP SCHEMA wbd_crm CASCADE');
      await t.run('DROP SCHEMA wbd_shop CASCADE');
    });
  }

  testWidgets('a new row as the query asks, NULL and an empty text', (t) async {
    await t.pumpWidget(const WorkbenchApp());
    await t.until('what is saved', () => t.app.trouble == null);
    final w = t.app.scratch('W');
    await t.run('CREATE TABLE people (id int PRIMARY KEY, name text, city text, active boolean, age int NOT NULL)');
    await t.run("INSERT INTO people VALUES (1, 'Anna', 'Pécs', true, 30), (2, 'Béla', 'Pécs', true, 40)");
    await t.until('the table', () => w.tables.isNotEmpty);
    await t.run("SELECT * FROM people WHERE city = 'Pécs' AND active AND id > 0 ORDER BY id");
    final run = w.run!;
    final touch = small(t.element(find.byType(WorkspaceView)));

    // The new row has what the query asks for, and it can be another.
    addRow(t.element(find.byType(DataGrid)), w);
    await t.pumpUntilSettled();
    expect(find.textContaining('Filled in from the query’s WHERE: city, active'), findsOneWidget);
    final e = w.editsOf(run)!;
    expect([for (var c = 0; c < 5; c++) e.has(2, c) ? e.value(2, c) : '-'], ['-', '-', 'Pécs', 'true', '-']);
    expect([for (var c = 0; c < 5; c++) e.isGiven(2, c)], [false, false, true, true, false]);
    w.setCell(run, 2, 2, 'Győr');
    expect(e.isGiven(2, 2), isFalse);
    w.undoEdit(run);
    expect((e.value(2, 2), e.isGiven(2, 2)), ('Pécs', true));
    w.setCell(run, 2, 0, '3');
    w.setCell(run, 2, 4, '50');

    // NULL and an empty text are two things.
    CellRange cells(int top, int left, int bottom, int right) => CellRange((top, left), (bottom, right));
    expect(w.setCells(run, cells(0, 1, 1, 1), Emptied.nothing), isNull);
    expect((e.has(0, 1), e.value(0, 1), e.value(1, 1)), (true, null, null));
    expect(w.setCells(run, cells(1, 1, 1, 1), Emptied.text), isNull);
    expect(e.value(1, 1), '');
    expect(w.setCells(run, cells(0, 4, 0, 4), Emptied.nothing), contains('age'));
    expect(w.setCells(run, cells(0, 4, 0, 4), Emptied.text), contains('age'));
    expect(e.has(0, 4), isFalse);
    await t.pumpUntilSettled();
    if (!touch) {
      // By the mouse, and by the keys.
      final at = t.getTopLeft(find.byType(DataGrid)) + const Offset(170, 44);
      await t.tapAt(at, buttons: kSecondaryButton);
      await t.pumpUntilSettled();
      expect(find.text('Set to NULL'), findsOneWidget);
      await t.tap(find.text('As it was'));
      await t.pumpUntilSettled();
      expect(e.has(0, 1), isFalse);
      await t.tapAt(at);
      await t.pump(const Duration(milliseconds: 400));
      final key = Platform.isMacOS ? LogicalKeyboardKey.metaLeft : LogicalKeyboardKey.controlLeft;
      await t.sendKeyDownEvent(key);
      await t.sendKeyEvent(LogicalKeyboardKey.backspace);
      expect(e.value(0, 1), '');
      expect(e.isDeleted(0), isFalse);
      await t.sendKeyEvent(LogicalKeyboardKey.digit0);
      await t.sendKeyUpEvent(key);
      expect((e.has(0, 1), e.value(0, 1)), (true, null));
    }
    final script = (await w.editScript(run)).join('\n');
    expect(script, contains('name = NULL WHERE id = 1'));
    expect(script, contains("name = '' WHERE id = 2"));
    expect(script, contains("'Pécs'"));
    expect(await w.saveEdits(run), isNull);
    await t.until('the new row', () => w.run != run && !w.running && w.rows == 3);
  });

  testWidgets('what the statements cost, on the server and from here', (t) async {
    await start(t);
    final app = t.app, w = app.scratch('Costly');
    await t.until('it', () => w.linkState == 'ready');
    await t.run('CREATE TABLE goods (id int PRIMARY KEY, price int)');
    await t.run('INSERT INTO goods SELECT i, i FROM generate_series(1, 5000) AS g(i)');
    for (var i = 1; i <= 6; i++) {
      await t.run('SELECT count(*) FROM goods WHERE price > $i');
    }
    unawaited(ServerPage.show(t.element(find.byType(Home)), app, w));
    await t.pumpUntilSettled();
    final page = t.state<ServerPageState>(find.byType(ServerPage));
    await t.until('the server', () => page.server.admin != null);
    page.go('Statements');
    await t.pump();
    final costs = t.state<CostsViewState>(find.byType(CostsView));
    bool isCount(Cost c) => c.query.startsWith('SELECT count(*) FROM goods');
    await t.until('the figures', () => costs.shown.any(isCount));
    final counted = costs.shown.singleWhere(isCount);
    expect(counted.calls, 6);
    expect(counted.total, greaterThan(0));
    expect(costs.shown.any((c) => c.query.contains('nc_catalog')), isFalse, reason: 'its own questions are left out');
    expect(find.byType(Chart), findsNWidgets(2));
    // Of the now only what is run from now on.
    costs.setLive(true);
    await t.pump();
    expect(costs.shown, isEmpty);
    w.execute('SELECT count(*) FROM goods WHERE price > 7');
    await t.until('what was run since', () => costs.shown.any(isCount));
    expect(costs.shown.singleWhere(isCount).calls, 1);
    costs.setLive(false);
    // As this program counts them, with each run.
    await t.pump();
    await t.reach(find.text('Run from here'));
    await t.until('the own figures', () => !costs.ofServer && costs.shown.any(isCount));
    final own = costs.shown.singleWhere(isCount);
    expect((own.calls, own.runs.length, own.errors), (7, 7, 0));
    await t.pump();
    Navigator.of(t.element(find.byType(ServerPage))).pop();
    await t.pumpAndSettle();
    app.close(w);
    await t.pump();
  });

  testWidgets('what is remarkable about a statement', (t) async {
    await start(t);
    final slow = Cost(query: 'a', calls: 10, total: 9000, max: 900, read: 5e6, returned: 10, errors: 0);
    final many = Cost(query: 'b', calls: 50000, total: 500, max: 300, errors: 9000);
    final fine = Cost(query: 'c', calls: 10, total: 50, max: 9, read: 10, returned: 10);
    final all = [slow, many, fine];
    expect(remarks(slow, all).join(), allOf(contains('94%'), contains('500K rows for each')));
    expect(
      remarks(many, all).join(),
      allOf(contains('Once it took'), contains('18% of its runs'), contains('row by row')),
    );
    expect(remarks(fine, all), isEmpty);
    // Counted anew since: all of it is new.
    expect(Cost(query: 'a', calls: 3, total: 30).since(slow).calls, 3);
    expect(Cost(query: 'a', calls: 12, total: 9500).since(slow).total, 500);
  });

  testWidgets('a result as a chart, by its columns, and into files', (t) async {
    await start(t);
    final app = t.app, w = app.scratch('Drawn');
    await t.until('it', () => w.linkState == 'ready');
    await t.run('''
      SELECT * FROM (VALUES ('Pécs', 'a', 3), ('Pécs', 'b', 4), ('Győr', 'a', 5), ('Vác & <co>', NULL, NULL))
      AS v(city, kind, sold)''');
    w.toggleChart(w.run!);
    await t.pump();
    final page = t.state<ResultChartState>(find.byType(ResultChart));
    expect(page.plan!.json, {
      'kind': 'bars',
      'along': 0,
      'values': [2],
      'split': null,
      'together': 'sum',
    });
    ChartSpec drawn() => t.widget<Chart>(find.byType(Chart)).spec;
    expect(drawn().labels, ['Pécs', 'Győr', 'Vác & <co>']);
    expect(drawn().series.single.values, [7, 5, null]);
    page.change((p) => p.together = Together.count);
    await t.pump();
    expect(drawn().series.single.values, [2, 1, 1]);
    page.change((p) {
      p.together = Together.sum;
      p.kind = ChartKind.columns;
      p.split = 1;
    });
    await t.pump();
    expect([for (final s in drawn().series) s.name], ['a', 'b', 'NULL']);
    expect(drawn().series[1].values, [4, null, null]);
    for (final k in ChartKind.values.take(3)) {
      page.change((p) => p.kind = k);
      await t.pump();
      final svg = chartSvg(drawn(), const Size(800, 500));
      expect(svg, contains('Vác &amp; &lt;co&gt;'));
      expect((await t.runAsync(() => chartPng(drawn(), const Size(300, 200))))!.sublist(1, 4), 'PNG'.codeUnits);
    }
    w.toggleChart(w.run!);
    await t.pump();
    expect(find.byType(DataGrid), findsOneWidget);
    // Two numbers are related, a time is followed.
    await t.run('SELECT i * 0.5 AS x, i * i AS y FROM generate_series(1, 50) AS g(i)');
    w.toggleChart(w.run!);
    await t.pump();
    expect(drawn().kind, ChartKind.dots);
    expect(drawn().xs!.last, 25);
    await t.run("SELECT DATE '2026-01-01' + i AS day, i AS id, i % 7 AS visits FROM generate_series(1, 90) AS g(i)");
    w.toggleChart(w.run!);
    await t.pump();
    expect((drawn().kind, drawn().series.single.name, drawn().labels.length), (ChartKind.line, 'visits', 90));
    await t.run("SELECT 'only words' AS a");
    w.toggleChart(w.run!);
    await t.pump();
    expect(drawn().series.single.values, [1]);
    app.close(w);
    await t.pump();
  });

  testWidgets('what the data means, and what is about people', (t) async {
    await start(t);
    final app = t.app, w = app.scratch('S');
    await t.run("CREATE TABLE clients (id int PRIMARY KEY, name text, email text, city text)");
    await t.run("INSERT INTO clients VALUES (1, 'Anna Kiss', 'anna@example.com', 'Pécs')");
    w.reconnect();
    await t.until('recognised by their names', () => w.private['clients']?.length == 2);
    expect(w.private['clients'], {'name', 'email'});
    unawaited(DictionaryPage.show(t.element(find.byType(Scaffold).first), w, table: w.tables.single));
    await t.until('the page', () => find.byType(DictionaryPage).evaluate().isNotEmpty);
    await t.pumpAndSettle();
    final fields = find.descendant(of: find.byType(DictionaryPage), matching: find.byType(TextField));
    await t.enterText(fields.at(1), 'Whoever bought once');
    await t.enterText(fields.at(5), 'where it is sent to');
    // The name may be seen, the city not.
    final chips = find.byType(FilterChip);
    await t.reach(chips.at(1));
    await t.until('the name let out', () => !w.private['clients']!.contains('name'));
    await t.reach(chips.at(3));
    await t.until('the city kept', () => w.private['clients']!.contains('city'));
    Navigator.pop(t.element(find.byType(DictionaryPage)));
    await t.pumpAndSettle();
    await t.until('the note', () => w.noteOf(w.tables.single, 'city') == 'where it is sent to');
    expect(w.noteOf(w.tables.single), 'Whoever bought once');

    // On the screen, for showing it to others.
    await t.run('SELECT * FROM clients');
    String seen(int c) => Core.window(w.run!, 0, 1, [0, 1, 2, 3])!.text(0, c);
    expect(seen(2), 'anna@example.com');
    await app.setVeil(true);
    await t.until('hidden', () => Core.veiled[w.run]?.length == 2);
    expect([for (var c = 0; c < 4; c++) seen(c)], ['1', 'Anna Kiss', Core.veil, Core.veil]);
    expect(await Core.value(w.run!, 0, 2), Core.veil);
    expect(w.cannotEdit(w.run!, 1), isNotNull);
    final copied = await w.copyText(header: false);
    expect(copied, allOf(contains('Anna Kiss'), contains('‹hidden '), isNot(contains('anna@'))));
    // Under another name, and in a result that comes later.
    await t.run('SELECT upper(email) AS x, id FROM clients');
    await t.until('known', () => Core.veiled[w.run] != null);
    expect(Core.veiled[w.run], {0});
    await app.setVeil(false);
    expect(Core.window(w.run!, 0, 1, [0])!.text(0, 0), 'ANNA@EXAMPLE.COM');
  });

  testWidgets('anything found by a few letters', (t) async {
    await start(t);
    expect(answers('order_customers', 'ocu'), isNotNull);
    expect(answers('Élő lekérdezés', 'elo lek'), greaterThan(600));
    expect(answers('customers', 'xyz'), isNull);
    expect(answers('orders', 'ord'), greaterThan(answers('old orders', 'ord')!));
    final app = t.app, w = app.scratch('Found');
    await t.until('it', () => w.linkState == 'ready');
    await t.run('CREATE TABLE order_customers (id int PRIMARY KEY)');
    await t.run('CREATE TABLE goods (id int PRIMARY KEY)');
    await t.until('the tables', () => w.tables.length == 2);
    unawaited(showPalette(t.element(find.byType(Home)), app));
    await t.pumpAndSettle();
    await t.enterText(find.descendant(of: find.byType(Palette), matching: find.byType(TextField)), 'ocust');
    await t.pump();
    await t.testTextInput.receiveAction(TextInputAction.done);
    await t.pumpAndSettle();
    await t.until('its rows', () => !w.running && w.hasResult && w.columns.single.name == 'id');
    expect(find.byType(Palette), findsNothing);
    unawaited(showPalette(t.element(find.byType(Home)), app));
    await t.pumpAndSettle();
    await t.enterText(find.descendant(of: find.byType(Palette), matching: find.byType(TextField)), 'settings');
    await t.pump();
    await t.testTextInput.receiveAction(TextInputAction.done);
    await t.pumpAndSettle();
    expect(find.byType(SettingsPage), findsOneWidget);
    Navigator.of(t.element(find.byType(SettingsPage))).pop();
    await t.pumpAndSettle();
    app.close(w);
    await t.pump();
  });

  testWidgets('a server looked after: load, sessions, a user made, given rights, dropped', (t) async {
    await start(t);
    final app = t.app, w = app.scratch('Looked after');
    await t.until('it', () => w.linkState == 'ready');
    await t.run('CREATE TABLE shown (id int PRIMARY KEY)');
    await t.run('CREATE ROLE readers');
    await t.until('the table', () => w.tables.isNotEmpty);
    unawaited(ServerPage.show(t.element(find.byType(Home)), app, w));
    await t.pumpUntilSettled();
    final page = t.state<ServerPageState>(find.byType(ServerPage)), server = page.server;
    await t.until('two looks', () => (server.history['nucleus_statements_total'] ?? const []).isNotEmpty);
    expect(server.errors, isEmpty);
    await t.pump();
    expect(server.admin!['deadlocks'], startsWith('nucleus has no deadlocks'));
    expect(find.text('Statements'), findsWidgets);
    await t.tap(find.text('Sessions').first);
    await t.pump();
    expect(find.textContaining('connected'), findsWidgets);
    expect(find.textContaining('(this page)'), findsOneWidget);
    expect(find.byTooltip('End the session'), findsOneWidget, reason: "the editor's, not the page's own");
    for (final l in server.lists) {
      page.go(l['name'] as String);
      await t.pump();
      await t.until('${l['name']}', () => find.byType(CircularProgressIndicator).evaluate().isEmpty);
      expect(find.byType(Wrong), findsNothing, reason: '${l['name']}');
    }

    Future<void> sure(String button, String shown) async {
      await t.until('what is asked', () => find.byType(AlertDialog).evaluate().isNotEmpty);
      await t.pumpUntilSettled();
      expect(find.descendant(of: find.byType(AlertDialog), matching: find.textContaining(shown)), findsWidgets);
      await t.tap(find.widgetWithText(FilledButton, button));
      await t.until('its end', () => find.byType(AlertDialog).evaluate().isEmpty);
      await t.pumpUntilSettled();
    }

    Future<void> reach(Finder f) async {
      ScaffoldMessenger.of(t.element(find.byType(RolePage))).clearSnackBars();
      final list = find.descendant(of: find.byType(RolePage), matching: find.byType(Scrollable)).first;
      await t.scrollUntilVisible(f, 120, scrollable: list);
      await t.pumpUntilSettled();
    }

    page.go('Users and roles');
    await t.pump();
    await t.until('the roles', () => find.text('readers').evaluate().isNotEmpty);
    await t.tap(find.text('New user'));
    await t.pumpUntilSettled();
    await t.enterText(find.widgetWithText(TextField, 'Name'), 'anna');
    await t.enterText(find.widgetWithText(TextField, 'Password'), "it's secret");
    await reach(find.text('Create…'));
    await t.tap(find.text('Create…'));
    await t.until('what is asked', () => find.byType(AlertDialog).evaluate().isNotEmpty);
    expect(
      find.descendant(of: find.byType(AlertDialog), matching: find.textContaining('secret')),
      findsNothing,
      reason: 'the password is not shown',
    );
    await sure('Apply', 'CREATE ROLE "anna"');
    await t.until('her', () => find.text('anna').evaluate().isNotEmpty && find.byType(RolePage).evaluate().isEmpty);
    expect(app.log.any((e) => e.sql.contains('secret')), isFalse);
    await t.tap(find.text('anna'));
    await t.pumpUntilSettled();
    // The last administrator who can log in stays one.

    await t.tap(find.text('Administrator'));
    await t.pump();
    await reach(find.text('Save…'));
    await t.tap(find.text('Save…'));
    await sure('Apply', 'SUPERUSER');
    await t.until('the notice', () => find.textContaining('the last administrator').evaluate().isNotEmpty);
    expect(t.widget<IconButton>(find.widgetWithIcon(IconButton, Icons.delete_outline)).onPressed, isNull);

    await server.change({'what': 'create', 'name': 'bea', 'password': 'x', 'login': true, 'superuser': true}, ['bea']);
    Navigator.of(t.element(find.byType(RolePage))).pop();
    await t.pumpUntilSettled();
    await t.until('the other', () => find.text('bea').evaluate().isNotEmpty);
    await t.tap(find.text('anna'));
    await t.pumpUntilSettled();
    expect(find.textContaining('the last administrator'), findsNothing);
    await reach(find.text('Add'));
    await t.tap(find.text('Add'));
    await t.pumpUntilSettled();
    await t.tap(find.text('readers').last);
    await sure('Apply', 'GRANT "readers" TO "anna"');
    await t.until('the member', () => find.widgetWithText(InputChip, 'readers').evaluate().isNotEmpty);
    await reach(find.text('Change…'));
    await t.tap(find.text('Change…'));
    await t.pumpUntilSettled();
    await t.tap(find.byType(DropdownButtonFormField<(String, String)>));
    await t.pumpUntilSettled();
    await t.tap(find.text('shown').last);
    await t.pumpUntilSettled();
    await t.tap(find.widgetWithText(FilterChip, 'SELECT'));
    await t.pump();
    await t.tap(find.text('Give…'));
    await t.pumpUntilSettled();
    await sure('Apply', 'GRANT SELECT ON');
    await t.until('the right', () => find.text('SELECT').evaluate().isNotEmpty);
    await t.tap(find.byTooltip('Drop'));
    await t.until('what is asked', () => find.byType(AlertDialog).evaluate().isNotEmpty);
    await t.pumpUntilSettled();
    await t.tap(find.widgetWithText(FilledButton, 'Drop'));
    // It still has rights: the server says so, or drops it with them.
    await t.pumpUntilSettled();
    await t.until(
      'an answer',
      () => find.byType(RolePage).evaluate().isEmpty || find.text('It could not be done').evaluate().isNotEmpty,
    );
    Navigator.of(t.element(find.byType(ServerPage, skipOffstage: false))).popUntil((r) => r is! DialogRoute);
    while (find.byType(RolePage).evaluate().isNotEmpty) {
      Navigator.of(t.element(find.byType(RolePage))).pop();
      await t.pumpUntilSettled();
    }
    // The editor's session ended from here: gone from the list, and the editor finds out.
    page.go('Sessions');
    await t.pumpUntilSettled();
    ScaffoldMessenger.of(t.element(find.byType(ServerPage))).clearSnackBars();
    await t.pumpUntilSettled();
    await t.tap(find.byTooltip('End the session'));
    await sure('End the session', 'its transaction undone');
    Navigator.of(t.element(find.byType(Home, skipOffstage: false))).popUntil((r) => r.isFirst);
    await t.pumpUntilSettled();
    w.sql.text = 'SELECT 1';
    w.executeAll();
    await t.until('that it was ended', () => w.linkState == 'lost' || w.error != null);
    app.close(w);
    await t.pump();
  });

  testWidgets('light and dark, remembered', (t) async {
    await start(t);
    Brightness now() => Theme.of(t.element(find.byType(Home))).brightness;
    for (final (m, b) in [(ThemeMode.dark, Brightness.dark), (ThemeMode.light, Brightness.light)]) {
      await t.app.setTheme(m);
      await t.until('$m', () => now() == b);
    }
    themeMode.value = ThemeMode.system;
    await t.app.load();
    expect(themeMode.value, ThemeMode.light);
    // Chosen while the settings are still being read: it stays.
    final read = t.app.load();
    await t.app.setTheme(ThemeMode.dark);
    await read;
    expect(themeMode.value, ThemeMode.dark);
    await t.app.setTheme(ThemeMode.system);
  });

  testWidgets('live sessions, and pages closed without losing work unasked', (t) async {
    await start(t);
    final home = t.state<HomeState>(find.byType(Home));
    final app = t.app;
    final target = {'driver': 'local', 'path': ':memory:closing'};
    final w = app.connect('One', target: target);
    final two = app.connect('Two', target: target);
    await t.until('both', () => w.linkState == 'ready' && two.linkState == 'ready');
    app.show(two);
    await t.run('CREATE TABLE t (id int PRIMARY KEY)');

    // The list: what runs, what waits, and each stopped or left out.
    w.sql.text =
        'SELECT count(*) FROM generate_series(1, 100000000000); INSERT INTO t VALUES (1); INSERT INTO t VALUES (2)';
    w.executeAll();
    app.show(null);
    await t.pump();
    await t.tap(find.descendant(of: find.byType(ConnectionsPage), matching: find.text('One')));
    await t.pump();
    expect(find.textContaining('generate_series'), findsWidgets);
    expect(find.text('Leave out'), findsNWidgets(2));
    await t.tap(find.text('Leave out').first);
    await t.pump();
    expect(w.waiting, ['INSERT INTO t VALUES (2)']);

    // Writes are to come: asked, and kept when told so.
    Finder off(String name) => find.descendant(
      of: find.ancestor(of: find.text(name), matching: find.byType(ListTile)),
      matching: find.byIcon(Icons.link_off),
    );
    await t.tap(off('One'));
    await t.pumpUntilSettled();
    expect(find.text('Stop and close'), findsOneWidget);
    await t.tap(find.text('Cancel'));
    await t.pumpUntilSettled();
    expect(app.open, [w, two]);
    expect(w.running, isTrue);
    await t.tap(find.descendant(of: find.byType(ConnectionsPage), matching: find.text('Stop')));
    await t.until('its end', () => !w.running);
    expect(w.phase, 'cancelled');
    await t.pump();
    expect(find.text('Nothing is running.'), findsOneWidget);

    // An open transaction: kept, committed.
    app.show(w);
    await t.pump();
    await t.run('BEGIN');
    await t.run('INSERT INTO t VALUES (10)');
    var gone = home.leave();
    await t.until('it asks', () => find.byType(AlertDialog).evaluate().isNotEmpty);
    await t.pumpUntilSettled();
    await t.tap(find.text('Cancel'));
    await t.pumpUntilSettled();
    expect(await gone, AppExitResponse.cancel);
    expect(w.txn, 'open');
    final closed = closePage(home.context, app, w);
    await t.pumpUntilSettled();
    await t.tap(find.text('Commit').last);
    await t.until('it is closed', () => !app.open.contains(w));
    expect(await closed, isTrue);
    await t.run('SELECT * FROM t');
    expect((t.workspace.rows, cell(two, 0, 0)), (1, '10'));

    // Rolled back.
    final three = app.connect('Three', target: target);
    await t.until('it', () => three.linkState == 'ready');
    await t.run('BEGIN');
    await t.run('INSERT INTO t VALUES (11)');
    gone = home.leave();
    await t.until('it asks', () => find.byType(AlertDialog).evaluate().isNotEmpty);
    await t.pumpUntilSettled();
    await t.tap(find.text('Roll back'));
    await t.until('it is closed', () => !app.open.contains(three));
    expect(await gone, AppExitResponse.exit);
    await t.pump();
    // Every session is closed.
    expect(app.open, isEmpty);

    // A page that only reads is closed at once; the app asks: it is at work.
    app.leaving = false;
    final four = app.connect('Four', target: target);
    await t.until('it', () => four.linkState == 'ready');
    four.execute('SELECT count(*) FROM generate_series(1, 100000000000)');
    await t.pump();
    gone = home.leave();
    await t.until('it asks', () => find.byType(AlertDialog).evaluate().isNotEmpty);
    await t.pumpUntilSettled();
    expect(find.textContaining('Four: SELECT count(*)'), findsOneWidget);
    await t.tap(find.text('Cancel'));
    await t.pumpUntilSettled();
    expect((await gone, four.running), (AppExitResponse.cancel, true));
    expect(await closePage(home.context, app, four), isTrue);
    await t.pump();
    expect(app.open, isEmpty);

    expect(onlyReads('/* a */ -- b\n SELECT 1'), isTrue);
    expect(onlyReads('WITH x AS (DELETE FROM t RETURNING *) SELECT * FROM x'), isFalse);
    expect(onlyReads('CALL p()'), isFalse);
  });

  testWidgets('alerts and scheduled jobs go on without their page', (t) async {
    await start(t);
    var app = t.app;
    final dir = Directory.systemTemp.createTempSync('wb-apart').path;
    Object? kept(String name) => Core.ask({'op': 'setting', 'name': name});
    Future<String> save(String name) async =>
        (await app.save(name: name, favourite: false, target: {'driver': 'local', 'path': '$dir/$name'})).id;
    final id = await save('Apart');
    final w = app.connect('Apart', saved: id);
    await t.until('it', () => w.linkState == 'ready');
    await t.run('CREATE SCHEMA shop');
    await t.run('CREATE TABLE shop.sold (id int)');
    await t.until('its schema', () => w.schemas.contains('shop'));
    w.chooseSchema('shop');
    await t.until('chosen', () => w.schema == 'shop');

    Watch many(Workspace w, String name) => Watch(
      w: w,
      name: name,
      // Of the schema that was chosen on the page.
      sql: 'SELECT count(*) AS n FROM sold',
      column: 'n',
      limit: Limit.above,
      value: '1',
      every: const Duration(seconds: 1),
    );
    app.watches.add(many(w, 'Many'));
    app.timed.add(Timed(w: w, name: 'Rows', folder: '$dir/out', sql: 'SELECT count(*) AS n FROM sold'));
    app.close(w);
    await t.pump();
    expect((app.open.length, app.watches.all.length, app.timed.all.length), (0, 1, 1));
    final x = app.watches.all.single;
    await t.until('asked without a page', () => x.last == '0');
    expect(app.open, isEmpty);

    // Another page of it changes what is watched.
    final other = app.connect('Apart', saved: id);
    await t.until('it again', () => other.linkState == 'ready');
    await t.run('INSERT INTO shop.sold VALUES (1), (2)');
    await t.until('it rings', () => x.rings);
    // Its page is the open one, not one more.
    app.turnTo(x.place);
    expect((app.open.length, app.active), (1, other));
    app.close(other);
    final job = app.timed.all.single;
    await app.timed.run(job);
    expect(job.error, isNull);
    expect(File(job.files.single).readAsStringSync(), contains('2'));
    app.turnTo(x.place);
    await t.until('a new page, in its schema', () => app.active?.schema == 'shop');

    // One whose password was typed, which is not written down.
    final typed = app.connect('Typed', target: {'driver': 'local', 'path': '$dir/typed', 'password': 'hidden-8'});
    await t.until('the third', () => typed.linkState == 'ready');
    await t.run('CREATE TABLE sold (id int)');
    app.watches.add(many(typed, 'Typed'));
    app.close(typed);
    await app.keepPages();
    expect(jsonEncode(kept('tasks')), allOf(contains('Typed'), isNot(contains('hidden-8'))));
    expect(jsonEncode(kept('pages')), isNot(contains('Many')));

    // The next start: they go on, but for the one that waits.
    app.active?.sql.text = '';
    expect(await t.state<HomeState>(find.byType(Home)).leave(), AppExitResponse.exit);
    await t.pumpWidget(const SizedBox());
    await start(t, again: true);
    app = t.app;
    Watch named(String n) => app.watches.all.singleWhere((x) => x.name == n);
    await t.until('the alerts', () => app.watches.all.length == 2);
    expect(app.timed.all.single.files, job.files);
    await t.until('the first is asked', () => named('Many').last == '2');
    await t.until('the second waits', () => named('Typed').error != null);
    expect(named('Typed').place.locked, isTrue);
    expect(named('Typed').error, contains('password is not known'));
    final again = app.connect('Typed', target: {'driver': 'local', 'path': '$dir/typed', 'password': 'hidden-8'});
    await t.until('it goes on', () => named('Typed').last == '0' && named('Typed').error == null);
    app.close(again);

    // Its connection removed, they end; the other's go on.
    expect(app.tasksOf(id), 2);
    await app.forget(app.saved.singleWhere((c) => c.id == id));
    expect([for (final x in app.watches.all) x.name], ['Typed']);
    expect(app.timed.all, isEmpty);

    // Up to 0.7 a page had them: they are taken over, once.
    app.watches.remove(named('Typed'));
    final old = await save('Old');
    expect(await t.state<HomeState>(find.byType(Home)).leave(), AppExitResponse.exit);
    await t.pumpWidget(const SizedBox());
    Core.ask({'op': 'set_setting', 'name': 'tasks', 'value': null});
    Core.ask({
      'op': 'set_setting',
      'name': 'pages',
      'value': {
        'pages': [
          {
            'name': 'Old',
            'saved': old,
            'sql': 'SELECT 1',
            'watches': [
              {'name': 'Was there', 'sql': 'SELECT 5 AS n', 'column': 'n', 'limit': 'above', 'value': '9', 'every': 30},
            ],
            'timed': [
              {'name': 'Also', 'folder': dir, 'last': DateTime.now().toIso8601String()},
            ],
          },
        ],
        'active': null,
      },
    });
    await start(t, again: true);
    app = t.app;
    await t.until('those of before', () => app.watches.all.length == 1 && app.timed.all.length == 1);
    await t.until('asked', () => app.watches.all.single.last == '5');
    await app.keepPages();
    expect(jsonEncode(kept('tasks')), allOf(contains('Was there'), contains('Also')));
    expect(jsonEncode(kept('pages')), allOf(contains('SELECT 1'), isNot(contains('Was there'))));
    app.watches.remove(app.watches.all.single);
    app.timed.remove(app.timed.all.single);
    await app.forget(app.saved.singleWhere((c) => c.id == old));
  });

  testWidgets('the pages of the last time are there at the next start', (t) async {
    await start(t);
    var home = t.state<HomeState>(find.byType(Home));
    var app = t.app;
    final dir = Directory.systemTemp.createTempSync('wb-pages').path;
    final path = '$dir/a.sql';
    File(path).writeAsStringSync('SELECT 1;\n');
    final (:id, warning: _) = await app.save(
      name: 'Kept',
      favourite: false,
      target: {'driver': 'local', 'path': '$dir/db'},
    );
    final one = app.connect('Kept', saved: id);
    await t.until('it', () => one.linkState == 'ready');
    await t.run('CREATE TABLE only_there (id int)');
    one.sql.value = const TextEditingValue(
      text: 'SELECT * FROM only_there WHERE id = :id -- é',
      selection: TextSelection.collapsed(offset: 6),
    );
    one.params.single
      ..type = 'number'
      ..value = '7'
      ..said = true;
    one.gave(one.params.single);
    // A file, changed and not saved; one with a password; one in memory.
    final two = app.another(one);
    await openSqlAt(home.context, app, two, path);
    two.sql.text = 'SELECT 2;\n';
    final secret = {
      'driver': 'nucleus',
      'host': '127.0.0.1',
      'port': 1,
      'user': 'u',
      'database': 'd',
      'password': 'hidden-7',
    };
    app.connect('Far', target: secret).sql.text = "SELECT 'far'";
    app.scratch('Scratch').sql.text = "SELECT 'scratch'";
    app.scratch('Empty');
    app.show(one);
    await t.pump();

    // Left: nothing is lost, so nothing is asked, though a file is not saved.
    expect(await home.leave(), AppExitResponse.exit);
    final there = jsonEncode(Core.ask({'op': 'setting', 'name': 'pages'}));
    expect((there.contains('far'), there.contains('hidden-7')), (true, false));

    // The next start.
    await t.pumpWidget(const SizedBox());
    await start(t, again: true);
    home = t.state<HomeState>(find.byType(Home));
    app = t.app;
    await t.until('the pages', () => app.open.length == 3 && app.active != null);
    expect([for (final w in app.open) w.title], ['Kept', 'Kept (2)', 'Scratch']);
    final first = app.active!;
    expect((first, first.run), (app.open.first, null));
    await t.until('its connection', () => first.linkState == 'ready');
    expect(first.sql.text, 'SELECT * FROM only_there WHERE id = :id -- é');
    expect(first.sql.selection.baseOffset, 6);
    expect((first.params.single.type, first.params.single.value), ('number', '7'));
    first.executeAll();
    await t.until('its end', () => first.run != null && !first.running);
    expect(first.phase, 'done', reason: '${first.error}');
    // The others connect when they are turned to.
    final other = app.open[1];
    expect((other.linkState, other.file?.path, other.edited), ('asleep', path, true));
    expect((app.open[2].linkState, app.open[2].sql.text), ('asleep', "SELECT 'scratch'"));
    app.show(other);
    await t.until('the second', () => other.linkState == 'ready');
    expect(other.sql.text, 'SELECT 2;\n');

    // The one with a password waits for it.
    app.show(null);
    await t.pumpUntilSettled();
    await t.reach(find.textContaining('It comes back when you give the password'));
    expect(find.widgetWithText(TextField, 'Far'), findsOneWidget);
    Navigator.pop(t.element(find.byType(ConnectionForm)));
    await t.pumpUntilSettled();
    final far = app.connect('Far', target: secret);
    expect((far.sql.text, app.held.length), ("SELECT 'far'", 0));

    // Not kept when that is not wanted: then what is not saved is asked about.
    await app.setKeeps(false);
    expect(Core.ask({'op': 'setting', 'name': 'pages'}), isNull);
    final gone = home.leave();
    await t.until('it asks', () => find.byType(AlertDialog).evaluate().isNotEmpty);
    await t.pumpUntilSettled();
    expect(find.text('Save a.sql?'), findsOneWidget);
    await t.tap(find.text('Cancel'));
    await t.pumpUntilSettled();
    expect(await gone, AppExitResponse.cancel);
    await app.setKeeps(true);
    await app.forget(app.saved.single);
    other.sql.text = other.file!.text;
  });

  testWidgets('SQL files, a backup made and loaded, a result as INSERTs', (t) async {
    await start(t);
    final app = t.app;
    final context = t.element(find.byType(Home));
    final dir = Directory.systemTemp.createTempSync('wb-files').path;
    String at(String name) => '$dir${Platform.pathSeparator}$name';
    final w = app.scratch('One');
    await t.until('it', () => w.linkState == 'ready');

    // Opened on the empty page, changed, saved with the line ends it had.
    File(at('a.sql')).writeAsStringSync('SELECT 1;\r\nSELECT 2;\r\n');
    await openSqlAt(context, app, w, at('a.sql'));
    await t.pump();
    expect((w.sql.text, w.edited), ('SELECT 1;\nSELECT 2;\n', false));
    expect(find.text('One · a.sql'), findsOneWidget);
    w.sql.text = 'SELECT 3;\n';
    await t.pump();
    expect(find.text('One · a.sql •'), findsOneWidget);
    expect(await saveSqlAt(context, w, at('a.sql')), isTrue);
    expect((File(at('a.sql')).readAsStringSync(), w.edited), ('SELECT 3;\r\n', false));

    // Another program wrote it meanwhile: asked, and not replaced.
    File(at('a.sql')).writeAsStringSync('SELECT 4;');
    w.sql.text = 'SELECT 5;';
    final saved = saveSqlAt(context, w, at('a.sql'));
    await t.until('the question', () => find.text('Replace a.sql?').evaluate().isNotEmpty);
    await t.pumpUntilSettled();
    await t.tap(find.text('Cancel'));
    await t.pumpUntilSettled();
    expect(await saved, isFalse);
    expect(File(at('a.sql')).readAsStringSync(), 'SELECT 4;');

    // A second file has a page of its own; the first is not opened twice.
    File(at('b.sql')).writeAsBytesSync([0x2d, 0x2d, 0x20, 0xf5]);
    await openSqlAt(context, app, w, at('b.sql'));
    final b = app.active!;
    expect((app.open.length, b.sql.text), (2, '-- ő'));
    await openSqlAt(context, app, b, at('a.sql'));
    expect((app.open.length, app.active), (2, w));
    expect(await closePage(context, app, b), isTrue);

    // Not saved yet: kept when told so, else left.
    await t.pumpUntilSettled();
    var closed = closePage(context, app, w);
    await t.pumpUntilSettled();
    await t.tap(find.text('Cancel'));
    await t.pumpUntilSettled();
    expect((await closed, app.open.contains(w)), (false, true));
    final left = closeSql(context, app, w);
    await t.pumpUntilSettled();
    await t.tap(find.text('Don’t save'));
    await t.pumpUntilSettled();
    await left;
    expect((w.file, w.sql.text), (null, ''));

    // There and back.
    await t.run('CREATE TABLE a (id int PRIMARY KEY, t text)');
    await t.run('CREATE TABLE b (id int PRIMARY KEY, a_id int REFERENCES a (id))');
    await t.run("INSERT INTO a SELECT i, 'it''s ' || i FROM generate_series(1, 3000) AS g(i)");
    await t.run('INSERT INTO b VALUES (1, 7)');
    final made = backupTo(context, app, w, at('backup.sql'));
    await t.until('the report', () => find.text('Backed up').evaluate().isNotEmpty);
    await t.pumpUntilSettled();
    expect(find.textContaining('2 tables'), findsOneWidget);
    expect(find.byType(JobDialog), findsNothing);
    await t.tap(find.text('Close'));
    await t.pumpUntilSettled();
    await made;
    expect(app.copies, isEmpty);

    final two = app.scratch('Two');
    await t.until('it', () => two.linkState == 'ready');
    await t.pump();
    final loaded = askRunFile(context, app, two, at('backup.sql'));
    await t.until('the form', () => find.byType(RestoreForm).evaluate().isNotEmpty);
    await t.pumpUntilSettled();
    expect(find.text('${count(3000)} rows'), findsOneWidget);
    expect(find.text('Tables that are there already'), findsNothing);
    await t.tap(find.text('Load'));
    await t.until('the tables', () => two.tables.length == 2);
    await loaded;
    await t.until('it', () => two.linkState == 'ready');
    await t.run('SELECT count(*), min(t) FROM a');
    expect((cell(two, 0, 0), cell(two, 0, 1)), ('3000', "it's 1"));

    // Again it cannot be: told where, and nothing changed.
    final again = runFile(context, app, two, at('backup.sql'));
    await t.until('the report', () => find.textContaining('Failed at line').evaluate().isNotEmpty);
    await t.pumpUntilSettled();
    expect(find.textContaining('Nothing of the file stayed.'), findsOneWidget);
    await t.tap(find.text('Close'));
    await t.pumpUntilSettled();
    await again;

    // Over what is there: told first, asked for twice, and only what is
    // ticked.
    Future<void> pick(String label, String value) async {
      await t.tap(find.widgetWithText(DropdownButtonFormField<String>, label));
      await t.pumpUntilSettled();
      await t.tap(find.text(value).last);
      await t.pumpUntilSettled();
    }

    await t.run("UPDATE a SET t = 'mine' WHERE id = 1");
    var over = askRunFile(context, app, two, at('backup.sql'));
    await t.until('the form', () => find.byType(RestoreForm).evaluate().isNotEmpty);
    await t.pumpUntilSettled();
    FilledButton load() => t.widget(find.widgetWithText(FilledButton, 'Load'));
    expect(find.text('Already there'), findsNWidgets(2));
    expect(load().onPressed, isNull);
    await pick('Tables that are there already', 'Drop them and make them again');
    await t.ensureVisible(find.widgetWithText(CheckboxListTile, 'b'));
    await t.pumpUntilSettled();
    await t.tap(find.widgetWithText(CheckboxListTile, 'b'));
    await t.pumpUntilSettled();
    expect(find.text('1 of 2 tables'), findsOneWidget);
    await t.tap(find.text('Load'));
    await t.until('what is lost', () => find.text('Drop a?').evaluate().isNotEmpty);
    await t.pumpUntilSettled();
    expect(find.textContaining('a: 3000 rows\n• b: its relation'), findsOneWidget);
    await t.tap(find.text('Drop and load'));
    await over;
    await t.until('it', () => two.linkState == 'ready' && find.byType(JobDialog).evaluate().isEmpty);
    await t.pumpUntilSettled();
    await t.run('SELECT count(*), min(t) FROM a');
    expect((cell(two, 0, 0), cell(two, 0, 1)), ('3000', "it's 1"));

    // Chosen in the form: compressed, the structure alone.
    BackupChoice? choice;
    unawaited(showDialog<BackupChoice>(context: context, builder: (_) => BackupForm(two)).then((c) => choice = c));
    await t.until('the tables', () => find.text('2 of 2 tables').evaluate().isNotEmpty);
    await t.pumpUntilSettled();
    await pick('What', 'Only the structure');
    await pick('The file makes each table', 'Only if it is not there');
    await t.ensureVisible(find.text('Compressed (.sql.gz)'));
    await t.pumpUntilSettled();
    await t.tap(find.text('Compressed (.sql.gz)'));
    await t.pumpUntilSettled();
    await t.tap(find.text('Choose the file…'));
    await t.pumpUntilSettled();
    expect((choice!.what, choice!.there, choice!.packed, choice!.tables), ('structure', 'keep', true, null));
    final packed = backupTo(context, app, two, at('backup.sql.gz'), choice: choice!);
    await t.until('the report', () => find.text('Backed up').evaluate().isNotEmpty);
    await t.pumpUntilSettled();
    expect(find.textContaining('without rows'), findsOneWidget);
    await t.tap(find.text('Close'));
    await packed;
    await t.pumpUntilSettled();
    expect(File(at('backup.sql.gz')).readAsBytesSync().take(2), [0x1f, 0x8b]);

    // Another's file goes on after what fails.
    File(at('other.sql')).writeAsStringSync('DROP TABLE no_such;\nCREATE TABLE other_one (id int);\n');
    over = askRunFile(context, app, two, at('other.sql'));
    await t.until('the question', () => find.text('Run other.sql?').evaluate().isNotEmpty);
    await t.pumpUntilSettled();
    await t.tap(find.text('Go on after errors'));
    await t.pumpUntilSettled();
    await t.tap(find.text('Run').last);
    await t.until('the report', () => find.text('1 statements failed').evaluate().isNotEmpty);
    await t.pumpUntilSettled();
    await t.tap(find.text('Close'));
    await over;
    await t.until('the table', () => two.linkState == 'ready' && two.tables.any((x) => x.name == 'other_one'));
    await t.pumpUntilSettled();

    // The result as INSERTs of the table it is from.
    await t.run('SELECT id, t FROM "a" WHERE id < 3 ORDER BY id');
    var o = const ExportOptions({'kind': 'sql'});
    expect(await two.exportTo(at('r.sql'), o, (_) {}), isNull);
    expect(
      File(at('r.sql')).readAsStringSync(),
      'CREATE TABLE IF NOT EXISTS a (\n  id bigint,\n  t text\n);\n\n'
              "INSERT INTO a (id, t) VALUES\n(1, 'it''s 1'),\n(2, 'it''s 2');\n"
          .replaceFirst('bigint', 'integer'),
    );
    o = o.having('header', false);
    expect(await two.exportTo(at('r.sql'), o, (_) {}), isNull);
    expect(File(at('r.sql')).readAsStringSync(), startsWith('INSERT INTO a VALUES\n(1,'));
    unawaited(showExport(context, app, two));
    await t.pumpUntilSettled();
    await t.tap(find.descendant(of: find.byType(ExportForm), matching: find.text('CSV')));
    await t.pumpUntilSettled();
    await t.tap(find.text('SQL (INSERT)').last);
    await t.pumpUntilSettled();
    expect(find.text('Column names in every INSERT'), findsOneWidget);
    expect(find.text('CREATE TABLE first, if it is not there'), findsOneWidget);
    await t.tap(find.text('Cancel'));
    await t.pumpUntilSettled();
    for (final w in [...app.open]) {
      app.close(w);
    }
    await t.pump();
  });

  testWidgets('what is selected runs, each statement with a result of its own', (t) async {
    await start(t);
    final app = t.app;
    final w = app.scratch('One');
    await t.until('it', () => w.linkState == 'ready');
    const text = 'SELECT 1 AS a;\nSELECT 2 AS b;\nSELECT 3 AS c FROM generate_series(1, 5);';
    void put(int from, int to) => w.sql.value = TextEditingValue(
      text: text,
      selection: TextSelection(baseOffset: from, extentOffset: to),
    );
    Future<void> go(int n) async {
      w.executeEditor();
      await t.until('$n results', () => !w.running && w.results.length == n && w.ended.length == n);
      await t.pump();
    }

    // Nothing selected: the one at the caret.
    put(20, 20);
    await go(1);
    expect(w.columns.single.name, 'b');
    // Two of the three, selected.
    put(15, text.length);
    await t.pump();
    expect(find.text('Run selected'), findsOneWidget);
    await go(2);
    expect([for (final r in w.results) w.ended[r.run]!.rows], [1, 5]);
    expect(find.byType(ResultTab), findsNWidgets(2));
    expect(w.columns.single.name, 'c');
    await t.tap(find.byType(ResultTab).first);
    await t.pump();
    expect((w.columns.single.name, cell(w, 0, 0)), ('b', '2'));
    // As the settings say: all.
    await app.setRunsAll(true);
    put(20, 20);
    await go(3);
    await app.setRunsAll(false);
    // To the first that fails.
    w.sql.text = 'SELECT 1; SELECT nothing; SELECT 3';
    w.executeAll();
    await t.until('the failure', () => !w.running && w.ended.length == 2);
    expect((w.results.length, w.phase), (2, 'failed'));
    app.close(w);
    await t.pump();
  });

  testWidgets('two results in view, one pinned beside the next', (t) async {
    await start(t);
    final app = t.app;
    final w = app.scratch('One');
    await t.until('it', () => w.linkState == 'ready');
    w.sql.text = 'SELECT i AS a FROM generate_series(1, 50) AS g(i); SELECT i AS b FROM generate_series(1, 9) AS g(i); SELECT 3 AS c';
    w.executeAll();
    await t.until('all', () => !w.running && w.ended.length == 3);
    await t.pump();
    final [a, b, c] = [for (final r in w.results) r.run];
    expect(find.text('Result (2)'), findsOneWidget);
    expect(w.panes, [c]);

    // The second's tab dragged onto the left half.
    final from = t.getCenter(find.text('Result (2)'));
    final area = t.getRect(find.byType(DataGrid));
    final drag = await t.startGesture(from);
    await drag.moveBy(const Offset(0, 30));
    await t.pump();
    await drag.moveTo(area.centerLeft + const Offset(60, 20));
    await t.pump();
    await drag.up();
    await t.pump();
    expect(w.panes, [b, c]);
    expect(find.byType(DataGrid), findsNWidgets(2));
    // The one clicked is worked with; both stay where they are.
    await t.tapAt(t.getCenter(find.byType(DataGrid).first));
    await t.pump();
    expect((w.run, w.columns.single.name, w.rows), (b, 'b', 9));
    expect(w.panes, [b, c]);
    expect(await w.sort(0), isNull);
    expect(await w.sort(0), isNull);
    await t.pump();
    expect((cell(w, 0, 0), w.orderOf(b), w.orderOf(c)), ('9', (0, true), null));
    // A third in place of the one worked with; then alone.
    w.choose(a);
    await t.pump();
    expect(w.columns.single.name, 'a');
    expect(w.panes, [a, c]);
    await t.tap(find.byTooltip('Show only the other').last);
    await t.pump();
    expect(w.panes, [a]);

    // Kept when the next runs, and beside it.
    await t.tap(find.byIcon(Icons.push_pin_outlined));
    await t.run('SELECT i AS a FROM generate_series(1, 60) AS g(i)');
    expect(w.results.length, 2);
    expect(w.panes, [a, w.run]);
    expect((w.rowsOf(a), w.rows), (50, 60));
    expect(Core.window(a, 0, 1, const [0])!.text(0, 0), '1');
    final second = w.run;
    await t.run('SELECT nothing', phase: 'failed');
    expect(w.panes, [a, w.run]);
    expect((w.results.length, w.run == second), (2, false));
    expect(find.byType(DataGrid), findsOneWidget); // beside the error
    // Closed: what is left has all the room.
    w.discard(w.run!);
    await t.pump();
    expect(w.panes, [a]);
    expect(w.results.single.run, a);
    w.pin(a);
    await t.run('SELECT 1');
    expect((w.results.length, w.pinned.length, w.beside), (1, 0, null));
    app.close(w);
    await t.pump();
  });

  testWidgets('queries kept, their values asked for, offered when they come back', (t) async {
    await start(t);
    final app = t.app;
    final context = t.element(find.byType(Home));
    final dir = Directory.systemTemp.createTempSync('wb-queries').path;
    final w = app.scratch('One');
    await t.run('CREATE TABLE orders (id int PRIMARY KEY, day date, who text)');
    await t.run(
      "INSERT INTO orders SELECT i, DATE '2024-01-01' + i, 'it''s ' || i FROM generate_series(1, 90) AS g(i)",
    );
    await t.until('the table', () => w.tables.isNotEmpty);

    // Asked for by its column's type; not run without a value.
    w.sql.text = 'SELECT id, who FROM orders WHERE id = :id OR who = :who';
    await t.pump();
    expect([for (final p in w.params) (p.name, p.type)], [('id', 'number'), ('who', 'text')]);
    expect(find.byType(ParamField), findsNWidgets(2));
    final before = w.run;
    w.executeEditor();
    await t.pump();
    expect((w.run, w.refused), (before, 1));
    expect(find.text('a value is needed'), findsNWidgets(2));
    await t.enterText(find.widgetWithText(TextField, 'id'), 'x');
    await t.enterText(find.widgetWithText(TextField, 'who'), "it's 5");
    w.executeEditor();
    await t.pump();
    expect(find.text('“x” is not a number'), findsOneWidget);
    await t.enterText(find.widgetWithText(TextField, 'id'), '3');
    w.executeEditor();
    await t.until('the rows', () => !w.running && w.rows == 2);
    expect((cell(w, 0, 0), cell(w, 1, 1)), ('3', "it's 5"));

    // Kept, changed, saved.
    final kept = showQueryForm(context, app, w);
    await t.pumpUntilSettled();
    await t.enterText(find.widgetWithText(TextField, 'Name'), 'An order');
    await t.enterText(find.widgetWithText(TextField, 'Tags'), 'shop, daily');
    await t.tap(find.text('Save'));
    await t.until('it is kept', () => app.queries.isNotEmpty);
    await t.pumpUntilSettled();
    await kept;
    expect((w.query!.name, w.edited), ('An order', false));
    expect(app.queries.single.tags, ['shop', 'daily']);
    expect(find.text('One · An order'), findsOneWidget);
    w.sql.text = '${w.sql.text} ORDER BY id DESC';
    await t.pump();
    expect(w.edited, isTrue);
    expect(await saveSql(context, app, w), isTrue);
    expect((w.edited, app.queries.single.sql.endsWith('DESC')), (false, true));

    // On another page: with the values it starts with, run at once.
    await t.tap(find.text('Queries').last);
    await t.pump();
    // This one has a text of its own: another page is opened, and run once it is connected.
    w.setQuery(null);
    openQuery(app, w, app.queries.single, run: true);
    final two = t.workspace;
    expect(two, isNot(w));
    await t.until('its rows', () => !two.running && two.rows == 2);
    expect(cell(two, 0, 0), '5');
    app.close(two);
    await t.pump();

    // Written into files and read again.
    final q = app.queries.single;
    expect(
      await Core.slow({
        'op': 'write_queries',
        'path': dir,
        'queries': [q.json],
      }),
      1,
    );
    final file = '$dir${Platform.pathSeparator}An order.sql';
    expect(await importQueries(app, [file]), 0);
    await app.forgetQuery(q);
    expect((app.queries.length, w.query), (0, null));
    expect(await importQueries(app, [file]), 1);
    expect((app.queries.single.sql, app.queries.single.params.first['value']), (q.sql, '3'));

    // Offered after three values, kept with its last one, then not again.
    for (final i in [1, 2]) {
      await t.run("SELECT * FROM orders WHERE day = DATE '2024-02-0$i'");
      await t.pump(const Duration(milliseconds: 300));
      expect(w.offer, isNull);
    }
    await t.run("SELECT * FROM orders WHERE day = DATE '2024-02-03'");
    await t.until('the offer', () => w.offer != null);
    await t.pump();
    expect(w.offer!.sql, 'SELECT * FROM orders WHERE day = :day');
    await t.tap(find.text('Keep…'));
    await t.pumpUntilSettled();
    await t.enterText(find.widgetWithText(TextField, 'Name'), 'By day');
    await t.tap(find.text('Save'));
    await t.until('it is kept', () => app.queries.length == 2);
    await t.pumpUntilSettled();
    expect((w.query!.name, w.sql.text, w.offer), ('By day', 'SELECT * FROM orders WHERE day = :day', null));
    w.executeEditor();
    await t.until('its row', () => !w.running && w.rows == 1);
    expect(cell(w, 0, 0), '33');
    w.setQuery(null);
    for (final i in [1, 2, 3]) {
      await t.run('SELECT who FROM orders WHERE id > $i');
    }
    await t.until('the offer', () => w.offer != null);
    w.decline();
    await t.run('SELECT who FROM orders WHERE id > 4');
    await t.pump(const Duration(milliseconds: 500));
    expect(w.offer, isNull);

    // Some of a result's columns, in another order.
    await t.run('SELECT id, day, who FROM orders ORDER BY id');
    unawaited(showExport(context, app, w));
    await t.pumpUntilSettled();
    final list = find.byType(ColumnsPicker);
    await t.scrollUntilVisible(
      find.descendant(of: list, matching: find.text('who')),
      100,
      scrollable: find.descendant(of: list, matching: find.byType(Scrollable)).first,
    );
    // All three in sight, however low the window is, and room above them to
    // drag to.  In a narrow one the form's own boxes are in this list too.
    await Scrollable.ensureVisible(t.element(find.descendant(of: list, matching: find.text('day'))), alignment: 0.5);
    await t.pump();
    await t.tap(find.descendant(of: list, matching: find.text('day')));
    await t.pump();
    expect(find.text('Columns: 2 of 3'), findsOneWidget);
    // By its handle, over the two before it.  With a mouse: a finger so near
    // the edge has hold of the scroll bar, where there is one.
    final handle = find.descendant(of: list, matching: find.byIcon(Icons.drag_indicator)).last;
    final at = t.getCenter(handle);
    final drag = await t.startGesture(at, kind: PointerDeviceKind.mouse);
    await t.pump(const Duration(milliseconds: 50));
    for (var i = 0; i < 10; i++) {
      await drag.moveBy(const Offset(0, -9));
      await t.pump(const Duration(milliseconds: 20));
    }
    await drag.up();
    await t.pumpUntilSettled();
    final chosen = t.widget<ColumnsPicker>(list).chosen;
    await t.until(
      'the new order',
      () => chosen.order.first == 2,
      told: () => '${chosen.order}, the list ${t.getRect(list)}, from $at',
    );
    expect(chosen.order, [2, 0, 1]);
    expect(chosen.only, [2, 0]);
    await t.tap(find.text('Cancel'));
    await t.pumpUntilSettled();
    final csv = '$dir${Platform.pathSeparator}c.csv';
    expect(await w.exportTo(csv, const ExportOptions({}), (_) {}, only: chosen.only), isNull);
    expect(File(csv).readAsStringSync(), startsWith("who,id\nit's 1,1\n"));

    for (final w in [...app.open]) {
      app.close(w);
    }
    await t.pump();
  });

  testWidgets('other objects, relations followed, schemas compared, SQL laid out and searched', (t) async {
    await start(t);
    final app = t.app, w = app.scratch('One');
    await t.until('it', () => w.linkState == 'ready');
    for (final q in [
      'CREATE TABLE customers (id int PRIMARY KEY, name text)',
      'CREATE TABLE orders (id int PRIMARY KEY, customer_id int REFERENCES customers (id))',
      "INSERT INTO customers VALUES (1, 'Anna'), (2, 'Béla')",
      'INSERT INTO orders VALUES (10, 2), (11, 2), (12, 1)',
      'CREATE MATERIALIZED VIEW busy AS SELECT customer_id, count(*) AS n FROM orders GROUP BY customer_id',
    ]) {
      await t.run(q);
    }
    await t.until('the tables', () => w.tables.where((x) => x.name == 'orders').isNotEmpty);

    // From an order to its customer, and to all of that one's orders.
    await t.run('SELECT * FROM orders ORDER BY id');
    final orders = w.run!;
    showValue(t.element(find.byType(WorkspaceView)), w, orders, 0, 1).ignore();
    await t.pumpUntilSettled();
    await t.tap(find.text('Its row in customers'));
    await t.until('the customer', () => !w.running && w.run != orders && w.rows == 1);
    await t.pumpUntilSettled();
    expect(Core.window(w.run!, 0, 1, [1])!.text(0, 0), 'Béla');
    expect(w.pinned, contains(orders));
    showValue(t.element(find.byType(WorkspaceView)), w, w.run!, 0, 0).ignore();
    await t.pumpUntilSettled();
    await t.tap(find.text('Rows of orders by customer_id'));
    await t.until('the orders', () => !w.running && w.rows == 2);
    await t.pumpUntilSettled();

    // Found under the tables, and its SQL on a page of its own.
    t.part.show(0);
    await t.pump();
    await t.tap(find.textContaining(RegExp(r'^(Materialized v|V)iews,')));
    // Among the tables too, to see its rows.
    await t.until('the view', () => find.byTooltip('materialized view').evaluate().isNotEmpty);
    await t.tap(find.text('busy').last);
    await t.until('its page', () => app.active != w);
    final page = t.workspace;
    expect(page.sql.text, allOf(contains('DROP MATERIALIZED VIEW busy'), contains('CREATE MATERIALIZED VIEW')));
    await t.until('it', () => page.linkState == 'ready');

    // Laid out, found and replaced.
    t.part.show(1);
    await t.pump();
    page.sql.text = 'select name, name as again from customers where name like \'a%\' or name = \'name\' or id in (select customer_id from orders where id > 5) order by name';
    page.sql.layOut();
    expect(page.sql.text, startsWith('SELECT name, name AS again\nFROM customers\nWHERE\n  name LIKE'));
    page.sql.open();
    await t.pump();
    final bar = find.byType(FindBar);
    final fields = find.descendant(of: bar, matching: find.byType(TextField));
    await t.enterText(fields.first, 'name');
    await t.pump();
    expect(find.text('6'), findsOneWidget);
    await t.tap(find.byTooltip('The next one'));
    await t.pump();
    expect(find.textContaining(' of 6'), findsOneWidget);
    await t.enterText(fields.last, 'title');
    await t.tap(find.descendant(of: bar, matching: find.text('Replace')));
    await t.pump();
    expect(page.sql.found.length, 5);
    await t.tap(find.descendant(of: bar, matching: find.text('All')));
    await t.pump();
    expect('title'.allMatches(page.sql.text).length, 6);
    await t.tap(find.descendant(of: bar, matching: find.byTooltip('Close')));
    await t.pump();
    expect(bar, findsNothing);
    app.close(page);
    await t.pump();

    // Another database made like it.
    final two = app.scratch('Two');
    await t.until('it', () => two.linkState == 'ready');
    await t.run('CREATE TABLE customers (id int PRIMARY KEY)');
    await t.run('CREATE TABLE unknown (id int PRIMARY KEY)');
    ComparePage.show(t.element(find.byType(Home)), app, two).ignore();
    await t.until('the page', () => find.byType(ComparePage).evaluate().isNotEmpty);
    await t.pumpUntilSettled();
    final compare = t.state<ComparePageState>(find.byType(ComparePage));
    expect(compare.from!.w, w);
    await t.tap(find.text('Compare'));
    await t.until('the differences', () => !compare.busy && compare.found != null, told: () => '${compare.error}');
    await t.pump();
    expect(find.text('3 of 3 tables are different.'), findsOneWidget);
    expect(compare.chosen, {'customers', 'orders'}, reason: 'what loses rows is chosen by hand');
    await compare.choose('unknown', true);
    expect(compare.warnings.join(), contains('dropped with all its rows'));
    await t.pump();
    await t.tap(find.text('Apply…'));
    await t.pumpUntilSettled();
    await t.tap(find.text('Apply'));
    await t.until(
      'them alike',
      () => find.text('They are alike: 2 tables.').evaluate().isNotEmpty,
      told: () => '${compare.error} ${compare.found}',
    );
    Navigator.pop(t.element(find.byType(ComparePage)));
    await t.pumpUntilSettled();
    app
      ..close(two)
      ..close(w);
    await t.pump();
  });

  testWidgets('rows changed, found, and a connection kept from harm', (t) async {
    t.testTextInput.register();
    forgetPages();
    await t.pumpWidget(const WorkbenchApp());
    await t.until('what is saved', () => t.app.trouble == null);
    final w = t.app.scratch('E');
    await t.run('CREATE TABLE goods (id int PRIMARY KEY, name text, price numeric(10,2))');
    await t.run("INSERT INTO goods VALUES (1, 'alma', 1.50), (2, 'körte', 2.50), (3, 'szilva', 3.50)");
    await t.until('the table', () => w.tables.isNotEmpty);
    await t.run('SELECT id, name, price, price * 2 AS twice FROM goods ORDER BY id');
    await w.sort(0);
    await w.sort(0); // downwards: it stays so
    await t.pump();
    final touch = small(t.element(find.byType(WorkspaceView)));
    String cell(int row, int column) => Core.window(w.run!, row, 1, [column])!.text(0, 0);
    expect(cell(0, 1), 'szilva');

    // In its place, or on a phone on its own.
    final grid = find.byType(DataGrid);
    final at = t.getTopLeft(grid) + (touch ? const Offset(200, 60) : const Offset(170, 44));
    await t.tapAt(at);
    await t.pump(const Duration(milliseconds: 60));
    await t.tapAt(at);
    await t.pumpUntilSettled();
    if (touch) {
      await t.enterText(find.descendant(of: find.byType(ValueSheet), matching: find.byType(TextField)), 'cseresznye');
      await t.tap(find.text('Done'));
    } else {
      final field = find.descendant(of: grid, matching: find.byType(TextField));
      expect(field, findsOneWidget);
      await t.enterText(field, 'cseresznye');
      await t.testTextInput.receiveAction(TextInputAction.done);
    }
    await t.pumpUntilSettled();
    final run = w.run!;
    expect(w.editsOf(run)!.count, 1);
    expect(find.textContaining('One row changed'), findsOneWidget);
    expect(await w.sort(1), contains('Save or discard'));
    expect(w.cannotEdit(run, 3), contains('computed'));
    w.toggleDeleted(run, 2);
    final added = w.addRow(run);
    w.setCell(run, added, 0, '9');
    w.setCell(run, added, 2, 'x');
    await t.pumpUntilSettled();
    await expectLater(w.editScript(run), throwsA(isA<CoreError>()));
    w.setCell(run, added, 2, '9.99');
    await t.pumpUntilSettled();
    await t.tap(find.text('Look over and save…'));
    await t.until('the statements', () => find.textContaining('INSERT INTO goods').evaluate().isNotEmpty);
    await t.pumpUntilSettled();
    expect(
      find.textContaining("UPDATE goods SET name = 'cseresznye' WHERE id = 3 AND name = 'szilva'"),
      findsOneWidget,
    );
    await t.tap(find.text('Save'));
    await t.until('the new rows', () => w.run != run && !w.running && w.job == null && w.rows == 3 && w.order != null);
    expect([for (var r = 0; r < 3; r++) cell(r, 0)], ['9', '3', '2']);
    expect(cell(1, 1), 'cseresznye');
    expect(w.unsaved, 0);

    // Someone else was there first: nothing is changed.
    final other = t.app.another(w);
    await t.until('the other page', () => other.linkState == 'ready');
    await t.run('UPDATE goods SET price = 0 WHERE id = 3');
    t.app.show(w);
    w.setCell(w.run!, 1, 2, '7');
    w.setCell(w.run!, 2, 2, '8');
    expect(await w.saveEdits(w.run!), contains('Nothing was changed'));
    expect(w.unsaved, 2);
    w.discardEdits(w.run!);
    t.app.close(other);
    await t.pumpUntilSettled();

    // Only some rows, without the server.
    w.toggleFilter(w.run!);
    await t.pumpUntilSettled();
    await t.enterText(find.descendant(of: find.byType(FilterBar), matching: find.byType(TextField)), 'KORTE');
    await t.until('the filter', () => w.rowsOf(w.run) == 1 && w.job == null);
    await t.pump();
    expect(cell(0, 1), 'körte');
    expect(find.text('1 of 3 rows shown'), findsOneWidget);
    expect(
      await w.filter(w.run!, [
        {'column': 0, 'how': 'over', 'value': '2'},
      ]),
      isNull,
    );
    expect(w.rowsOf(w.run), 2);
    w.toggleFilter(w.run!);
    await t.until('all rows', () => w.rowsOf(w.run) == 3);

    // Every row at once is asked about.
    w.execute('DELETE FROM goods');
    await t.pumpUntilSettled();
    expect(find.textContaining('every row of the table is deleted'), findsOneWidget);
    await t.tap(find.text('Cancel'));
    await t.pumpUntilSettled();
    expect(w.running, isFalse);
    expect(w.rows, 3);

    // The transaction's own buttons.
    await t.run('BEGIN');
    await t.until('the transaction', () => w.txn == 'open');
    await t.run('DELETE FROM goods WHERE id = 9');
    await t.pump();
    await t.tap(find.text('Rollback'));
    await t.until('its end', () => w.txn == 'idle' && !w.running);
    await t.run('SELECT count(*) FROM goods');
    expect(cell(0, 0), '3');
    t.app.close(w);

    // Saved as production, and as one that only reads.
    final a = await t.app.save(
      name: 'live',
      favourite: false,
      target: {'driver': 'local', 'path': ':memory:', 'mark': 'production'},
    );
    final live = t.app.connect('live', saved: a.id);
    await t.until('live', () => live.linkState == 'ready');
    live.execute('CREATE TABLE x (id int)');
    await t.pumpUntilSettled();
    expect(find.text('Run this in production?'), findsOneWidget);
    await t.tap(find.text('Run it'));
    await t.until('the table', () => live.phase == 'done');
    await t.pumpUntilSettled();
    expect(find.text(touch ? 'PROD' : 'PRODUCTION'), findsOneWidget);
    t.app.close(live);
    final reads = t.app.connect('reads', target: {'driver': 'local', 'path': ':memory:', 'read_only': true});
    await t.until('reads', () => reads.linkState == 'ready');
    reads.execute('CREATE TABLE x (id int)');
    await t.pumpUntilSettled();
    expect(find.textContaining('only reads:'), findsOneWidget);
    expect(reads.run, isNull);
    expect(() => Core.run(reads.conn, 'CREATE TABLE x (id int)'), throwsA(isA<CoreError>()));
    await t.run('SELECT 1 AS one');
    t.app.close(reads);
    await t.pumpUntilSettled();
  });

  test('cells as spreadsheets pass them on', () {
    expect(parseCells('a\tb\r\n1\t\r\n'), [
      ['a', 'b'],
      ['1', null],
    ]);
    expect(parseCells('"two\nlines"\t"say ""hi"""\t""\nx'), [
      ['two\nlines', 'say "hi"', ''],
      ['x', null, null],
    ]);
    expect(parseCells('5" pipe\t"open'), [
      ['5" pipe', '"open'],
    ]);
    expect(parseCells('a\n\nb'), [
      ['a'],
      [null],
      ['b'],
    ]);
    final all = [
      ['a\tb', null, '', '"q"', '5" x'],
      ['two\nlines', 'plain', ' ', 'ő', null],
    ];
    expect(parseCells(writeCells(all)), all);

    // As the pasted numbers were written, all of them together.
    expect(plainNumbers(['1 234,50', '1\u00a0234', '7', null, 'x']), ['1234.50', '1234', '7', null, 'x']);
    expect(plainNumbers(['1.234,50', '1.234']), ['1234.50', '1234']);
    expect(plainNumbers(['1,234.50', '1,234']), ['1234.50', '1234']);
    expect(plainNumbers(['1,234,567', '1,234']), ['1234567', '1234']);
    expect(plainNumbers(['0,125', '-3,5', '1,234']), ['0.125', '-3.5', '1.234']);
    expect(plainNumbers(['1.50', '-2', '.5']), ['1.50', '-2', '.5']);
    // Not certain: neither is taken for the other.
    expect(plainNumbers(['1,234']), ['1,234']);
    expect(plainNumbers(['1.5', '2,5']), ['1.5', '2,5']);

    expect(drawnOn(['7'], 3), ['7', '7', '7']);
    expect(drawnOn(['1', '2'], 3), ['3', '4', '5']);
    expect(drawnOn(['1', '2'], 3, back: true), ['0', '-1', '-2']);
    expect(drawnOn(['0.10', '0.2', '0.3'], 2), ['0.40', '0.50']);
    expect(drawnOn(['1', '2', '4'], 4), ['1', '2', '4', '1']);
    expect(drawnOn(['a', null], 3), ['a', null, 'a']);
    expect(drawnOn(['1', '2'], 2, steps: false), ['1', '2']);
    expect(drawnOn(['2024-02-28', '2024-02-29'], 2), ['2024-03-01', '2024-03-02']);
    expect(drawnOn(['99999999999999999998', '99999999999999999999'], 1), ['100000000000000000000']);
  });

  testWidgets('cells copied, pasted from a spreadsheet, drawn on, and taken back', (t) async {
    t.testTextInput.register();
    String? board;
    t.binding.defaultBinaryMessenger.setMockMethodCallHandler(SystemChannels.platform, (call) async {
      if (call.method == 'Clipboard.setData') board = (call.arguments as Map)['text'] as String;
      if (call.method == 'Clipboard.getData') return {'text': board};
      return null;
    });
    addTearDown(() => t.binding.defaultBinaryMessenger.setMockMethodCallHandler(SystemChannels.platform, null));
    await start(t);
    await t.until('what is saved', () => t.app.trouble == null);
    final w = t.app.scratch('X');
    await t.run(
      'CREATE TABLE goods (id int PRIMARY KEY, price numeric(10,2), name text, stock int NOT NULL DEFAULT 5)',
    );
    await t.run("INSERT INTO goods SELECT i, i, 'n' || i, i FROM generate_series(1, 40) AS g(i)");
    await t.until('the table', () => w.tables.isNotEmpty);
    await t.run('SELECT id, price, name, stock, price * 2 AS twice FROM goods ORDER BY id');
    final run = w.run!;
    String? now(int row, int column) => w.editsOf(run)?.value(row, column);

    // By the model: a phone does the same from a cell's sheet.
    var done = w.paste(run, CellRange((1, 1), (1, 1)), '1 234,50\tkörte\r\n2,5\t\r\n');
    expect((done.say, done.filled), (null, CellRange((1, 1), (2, 2))));
    expect([now(1, 1), now(1, 2), now(2, 1), now(2, 2)], ['1234.50', 'körte', '2.5', null]);
    expect(w.unsaved, 2);
    w.undoEdit(run);
    expect(w.unsaved, 0);
    // Past the end new rows are made; an empty cell there is the default.
    done = w.paste(run, CellRange((39, 0), (39, 0)), '40\t1\ta\t1\n41\t2\tb\t\n42\t3\tc\t7');
    expect(w.editsOf(run)!.added, 2);
    expect((w.editsOf(run)!.has(40, 3), now(41, 3)), (false, '7'));
    await t.pumpUntilSettled();
    expect((await w.editScript(run)).last, "INSERT INTO goods (id, price, name, stock) VALUES (42, 3, 'c', 7)");
    // One value into all of what is selected; what is computed stays.
    done = w.paste(run, CellRange((0, 3), (2, 4)), '9');
    expect(done.say, contains('computed'));
    expect([for (var r = 0; r < 4; r++) now(r, 3)], ['9', '9', '9', null]);
    expect(w.paste(run, CellRange((0, 3), (0, 3)), '1\t2\t3').filled, isNull);
    expect(w.paste(run, CellRange((0, 0), (0, 0)), 'x\n' * 6000).say, contains('import'));
    w.undoEdit(run);
    expect(now(0, 3), isNull);
    expect(w.editsOf(run)!.added, 2);
    w.toggleDeletedRows(run, CellRange((38, 0), (41, 0)));
    expect((w.editsOf(run)!.added, w.editsOf(run)!.isDeleted(38)), (0, true));
    w.undoEdit(run);
    expect((w.editsOf(run)!.added, now(41, 0)), (2, '42'));
    w.discardEdits(run);
    await t.pumpUntilSettled();

    final grid = find.byType(DataGrid);
    if (small(t.element(grid))) {
      board = '3,5\tszilva';
      await t.tapAt(t.getTopLeft(grid) + const Offset(200, 60));
      await t.pump(const Duration(milliseconds: 60));
      await t.tapAt(t.getTopLeft(grid) + const Offset(200, 60));
      await t.pumpUntilSettled();
      await t.reach(find.text('Paste cells from here'));
      expect((now(0, 1), now(0, 2)), ('3.5', 'szilva'));
    } else {
      // With the mouse and the keys.
      final body = t.renderObject(find.byWidgetPredicate((x) => '${x.runtimeType}' == '_GridBody')) as dynamic;
      Offset middle(int row, int column) => (body as RenderBox).localToGlobal(
        (body as dynamic).rangeRect(CellRange((row, column), (row, column))).center as Offset,
      );
      Offset corner(int row, int column) => (body as RenderBox).localToGlobal(
        (body as dynamic).rangeRect(CellRange((row, column), (row, column))).bottomRight as Offset,
      );
      Future<void> draw(Offset from, Offset to) async {
        final g = await t.startGesture(from, kind: PointerDeviceKind.mouse);
        for (var i = 1; i <= 5; i++) {
          await g.moveTo(Offset.lerp(from, to, i / 5)!);
          await t.pump(const Duration(milliseconds: 16));
        }
        await g.up();
        await t.pumpUntilSettled();
      }

      Future<void> command(LogicalKeyboardKey k) async {
        final by = Platform.isMacOS ? LogicalKeyboardKey.metaLeft : LogicalKeyboardKey.controlLeft;
        await t.sendKeyDownEvent(by);
        await t.sendKeyEvent(k);
        await t.sendKeyUpEvent(by);
        await t.pumpUntilSettled();
      }

      await draw(middle(0, 0), middle(1, 2));
      await command(LogicalKeyboardKey.keyC);
      await t.until('the copy', () => board != null);
      expect(board, '1\t1.00\tn1\n2\t2.00\tn2');
      // Two numbers go on by their step, one text is repeated.
      await draw(middle(0, 3), middle(1, 3));
      await draw(corner(1, 3), middle(4, 3));
      await t.until('them drawn on', () => w.unsaved == 3);
      expect([for (var r = 2; r < 5; r++) now(r, 3)], ['3', '4', '5']);
      await t.tapAt(middle(0, 2));
      await t.pumpUntilSettled();
      await draw(corner(0, 2), middle(3, 2));
      await t.until('the text', () => now(3, 2) == 'n1');
      expect(find.byType(EditBar), findsOneWidget);
      await command(LogicalKeyboardKey.keyZ);
      expect(now(3, 2), isNull);
      board = '7,5\tkék\n8,5\tzöld';
      await t.tapAt(middle(5, 1));
      await t.pumpUntilSettled();
      await command(LogicalKeyboardKey.keyV);
      await t.until('what was pasted', () => now(6, 2) == 'zöld');
      // Then what was pasted is selected, and goes as rows.
      await t.sendKeyEvent(LogicalKeyboardKey.delete);
      await t.pumpUntilSettled();
      expect([for (var r = 4; r < 8; r++) w.editsOf(run)!.isDeleted(r)], [false, true, true, false]);
      await t.tap(find.text('Undo'));
      await t.pumpUntilSettled();
      expect(w.editsOf(run)!.isDeleted(5), isFalse);
    }
    expect(await w.saveEdits(run), isNull);
    await t.until('it saved', () => w.run != run && !w.running && w.rows == 40);
    t.app.close(w);
    await t.pumpUntilSettled();
  });

  testWidgets('a script in colours that tell what is what', (t) async {
    await start(t);
    await t.until('what is saved', () => t.app.trouble == null);
    final w = t.app.scratch('C');
    await t.until('it', () => w.linkState == 'ready');
    await t.pump();
    TextStyle? of(String word, {bool last = false}) {
      TextStyle? found;
      w.sql.buildTextSpan(context: t.element(find.byType(WorkspaceView)), withComposing: false).visitChildren((s) {
        if ((s as TextSpan).text == word && (last || found == null)) found = s.style;
        return true;
      });
      return found;
    }

    const q = "SELECT count(*), name FROM goods WHERE (price > 1 AND name <> 'x')";
    w.sql.value = const TextEditingValue(
      text: q,
      selection: TextSelection.collapsed(offset: q.length),
    );
    expect(of('goods')?.color, isNull, reason: 'there is none yet');
    // The caret is after the last bracket: it and its other are marked.
    expect(of(')', last: true)?.backgroundColor, isNotNull);
    expect(of('(', last: true)?.backgroundColor, isNotNull);
    expect(of('(')?.backgroundColor, isNull);
    w.execute('CREATE TABLE goods (id int PRIMARY KEY, name text, price int)');
    await t.until('the table', () => w.tables.isNotEmpty);
    await t.pump();
    final all = [of('SELECT'), of('count'), of('name'), of('goods'), of("'x'"), of('1')];
    expect({for (final s in all) s?.color}, hasLength(all.length));
    expect(all.every((s) => s?.color != null), isTrue);
    expect(of('price')?.color, of('name')?.color);
    // What changes something is not as what asks.
    w.sql.text = 'SELECT 1); DELETE FROM goods';
    expect(of('DELETE')?.color, isNot(of('SELECT')?.color));
    expect(of(')')?.decoration, TextDecoration.underline);
    // On every key, and a long script is as long as one is coloured.
    w.sql.text = '$q;\n' * 800;
    final watch = Stopwatch()..start();
    of('SELECT');
    debugPrint('coloured in ${watch.elapsedMilliseconds} ms');
    expect(watch.elapsedMilliseconds, lessThan(400));
    w.sql.text = '';
    t.app.close(w);
    await t.pumpUntilSettled();
  });

  testWidgets('a file of rows into a new table, and into one that is there', (t) async {
    t.testTextInput.register();
    forgetPages();
    await t.pumpWidget(const WorkbenchApp());
    await t.until('what is saved', () => t.app.trouble == null);
    final w = t.app.scratch('I');
    await t.until('it', () => w.linkState == 'ready');
    final file = File('${Directory.systemTemp.createTempSync('wb-in').path}/Új áruk.csv')
      ..writeAsStringSync('id;név;ár\n1;"alma;zöld";1,5\n2;;2,5\n');
    Future<void> through(int rows, {DbTable? table, Future<void> Function()? change}) async {
      unawaited(askImport(t.element(find.byType(WorkspaceView)), t.app, w, file.path, table: table));
      await t.pump();
      await t.until('a look', () => t.state<ImportFormState>(find.byType(ImportForm)).looked != null);
      await t.pumpUntilSettled();
      await change?.call();
      await t.tap(find.text('Import'));
      await t.until('the rows', () => t.app.log.first.message.contains('$rows rows of'));
      await t.pumpUntilSettled();
    }

    await through(2);
    await t.until('the table', () => w.tables.any((x) => x.name == 'új_áruk'));
    await t.run('SELECT * FROM "új_áruk" ORDER BY id');
    expect(
      [
        for (var c = 0; c < 3; c++) Core.window(w.run!, 0, 1, [c])!.text(0, 0),
      ],
      ['1', 'alma;zöld', '1.5'],
    );
    expect(Core.window(w.run!, 1, 1, const [1])!.isNull(0, 0), isTrue);
    file.writeAsStringSync('id;név;ár\n3;körte;9\n');
    await through(
      1,
      table: w.tables.single,
      change: () async {
        await t.tap(find.text('Delete the rows it has first'));
        await t.pump();
      },
    );
    await t.run('SELECT * FROM "új_áruk"');
    expect(w.rows, 1);
    file.parent.deleteSync(recursive: true);
    t.app.close(w);
    await t.pumpUntilSettled();
  });

  testWidgets('agents: let in, asked, refused, on a branch of their own', (t) async {
    t.testTextInput.register();
    await start(t);
    final app = t.app, gate = app.agents;
    await t.until('what is saved', () => app.trouble == null);
    final folder = Directory.systemTemp.createTempSync('wb-agents');
    await app.save(name: 'Shop', favourite: false, target: {'driver': 'local', 'path': '${folder.path}/shop'});
    await app.save(name: 'Secret', favourite: false, target: {'driver': 'local', 'path': '${folder.path}/secret'});
    final id = app.saved.firstWhere((c) => c.name == 'Shop').id;
    var w = app.connect('Shop', saved: id);
    await t.until('it', () => w.linkState == 'ready');
    await t.run('CREATE TABLE goods (id int PRIMARY KEY, price int)');
    await t.run('INSERT INTO goods VALUES (1, 10), (2, 20), (3, 30)');

    AgentsPage.show(t.element(find.byType(Home)), app).ignore();
    await t.pumpUntilSettled();
    await t.tap(find.text('Let agents in'));
    await t.until('the gate', () => gate.on, told: () => '${gate.trouble}');
    Future<T> real<T>(Future<T> f) async {
      T? got;
      Object? wrong;
      var over = false;
      f
          .then(
            (v) => got = v,
            onError: (Object e) {
              wrong = e;
            },
          )
          .whenComplete(() => over = true)
          .ignore();
      await t.until('the agent\'s answer', () => over);
      if (wrong != null) fail('$wrong');
      return got as T;
    }

    expect(await real(agent(gate, 'list_connections', {}, key: 'x')), '401');
    expect(await real(agent(gate, 'list_connections', {})), isNot(contains('Shop')));

    // Let in at the page.
    final list = find.descendant(of: find.byType(AgentsPage), matching: find.byType(Scrollable)).first;
    await t.scrollUntilVisible(find.widgetWithText(ListTile, 'Shop'), 200, scrollable: list);
    await t.pumpUntilSettled();
    await t.tap(
      find.descendant(
        of: find.ancestor(of: find.text('Shop'), matching: find.byType(ListTile)),
        matching: find.byType(DropdownButton<String>),
      ),
    );
    await t.pumpUntilSettled();
    await t.tap(find.text('Asks to change').last);
    await t.until('the right', () => app.saved.any((c) => c.name == 'Shop' && c.target['agents'] == 'ask'));
    final known = await real(agent(gate, 'list_connections', {}));
    expect(known, allOf(contains('Shop'), isNot(contains('Secret'))));
    expect(
      await real(agent(gate, 'query', {'connection': 'Shop', 'sql': 'SELECT sum(price) AS s FROM goods'})),
      contains('60'),
    );
    Navigator.pop(t.element(find.byType(AgentsPage)));
    await t.pumpUntilSettled();

    // Told at the page the user is on, wherever that is; refused with words.
    Map<String, Object?> change(String sql) => {'connection': 'Shop', 'sql': sql, 'why': 'Prices rise'};
    var said = agent(gate, 'execute', change('DELETE FROM goods'));
    await t.until('the request', () => find.textContaining('asks to change Shop').evaluate().isNotEmpty);
    await t.pumpUntilSettled();
    await t.tap(find.text('Look'));
    await t.pumpUntilSettled();
    expect(find.textContaining('Finds 3 rows now'), findsOneWidget);
    expect(find.text('“Prices rise”'), findsOneWidget);
    await t.reach(find.text('Refuse…'));
    await t.enterText(find.widgetWithText(TextField, 'Why not, or what instead (the agent reads it)'), 'Raise them');
    await t.reach(find.text('Refuse'));
    expect(await real(said), contains('Raise them'));
    said = agent(gate, 'execute', change('UPDATE goods SET price = price + 1 WHERE id > 1'));
    await t.until('the request', () => gate.waiting.isNotEmpty);
    await t.pumpUntilSettled();
    await t.reach(find.text('Run it'));
    expect(await real(said), contains('approved'));
    await t.until('its end', () => find.text('You approved it and it was run.').evaluate().isNotEmpty);
    expect(app.log.any((e) => e.connection == 'Shop · Claude Code' && e.sql.startsWith('UPDATE goods')), isTrue);

    // Its branch is looked over beside the database.
    expect(await real(agent(gate, 'make_branch', {'connection': 'Shop', 'name': 'sizes'})), contains('agent-sizes'));
    await real(
      agent(gate, 'execute', {
        'connection': 'Shop',
        'branch': 'agent-sizes',
        'sql': 'ALTER TABLE goods ADD COLUMN size text',
      }),
    );
    await real(agent(gate, 'show', {'connection': 'Shop', 'sql': 'SELECT 42 AS answer', 'title': 'Look at it'}));
    await t.until('its branch', () => gate.branches[id]?.single == 'agent-sizes' && gate.shown.length == 1);
    await t.pumpUntilSettled();
    await t.scrollUntilVisible(find.byIcon(Icons.fork_right), 200, scrollable: list);
    await t.reach(find.byTooltip('What to do with it'));
    await t.tap(find.textContaining('Compare its tables'));
    await t.until('the comparison', () => find.byType(ComparePage).evaluate().isNotEmpty);
    await t.pumpUntilSettled();
    await t.tap(find.text('Compare'));
    final page = t.state<ComparePageState>(find.byType(ComparePage));
    await t.until('the differences', () => !page.busy && page.found != null, told: () => '${page.error}');
    expect(page.sql.toLowerCase(), contains('add column "size"'));
    Navigator.pop(t.element(find.byType(ComparePage)));
    await t.pumpUntilSettled();

    // What it left to look at; and shut.
    AgentsPage.show(t.element(find.byType(Home)), app).ignore();
    await t.pumpUntilSettled();
    await t.scrollUntilVisible(find.text('Look at it'), 200, scrollable: list);
    await t.reach(find.text('Open'));
    expect(t.workspace.sql.text, 'SELECT 42 AS answer;');
    for (final x in [...app.open]) {
      app.close(x);
    }
    await real(gate.dropBranch(id, 'agent-sizes'));
    expect(gate.branches, isEmpty);
    await real(gate.turn(false));
    expect(gate.on, isFalse);
    await t.pumpUntilSettled();
  });

  testWidgets('a schema drawn, applied, renamed on paper and applied again', (t) async {
    t.testTextInput.register();
    await start(t);
    final w = t.app.scratch('Drawn');
    await t.until('it', () => w.linkState == 'ready');
    DesignerPage.show(t.element(find.byType(Home)), t.app, w).ignore();
    await t.pumpUntilSettled();
    final page = t.state<DesignerPageState>(find.byType(DesignerPage));
    final paper = find.descendant(of: find.byType(DesignerPage), matching: find.byType(CustomPaint));
    Offset at(String table, [String? column]) {
      final box = paper.evaluate().map((e) => e.renderObject! as RenderBox).reduce((a, b) => a.size > b.size ? a : b);
      return box.localToGlobal(page.on(table, column)) + const Offset(40, 0);
    }

    Future<void> type(String text) async {
      final line = find.descendant(of: find.byType(DesignerPage), matching: find.byType(TextField));
      await t.enterText(line, text);
      await t.testTextInput.receiveAction(TextInputAction.done);
      await t.pumpUntilSettled();
    }

    // One table after the other, typed.
    await t.tap(find.text('Add a table'));
    await t.pumpUntilSettled();
    await type('author');
    // Its type is one the database has: chosen, or typed; no other is taken.
    await t.until('the types', () => !page.types.knows('strng'));
    final line = find.descendant(of: find.byType(DesignerPage), matching: find.byType(TextField));
    await type('name strng');
    expect(page.plan.of('author')!.columns, hasLength(1));
    expect(t.widget<TextField>(line).controller!.text, 'name strng');
    expect(find.byType(TypeList), findsNothing);
    ScaffoldMessenger.of(t.element(find.byType(DesignerPage))).clearSnackBars();
    await t.enterText(line, 'name ');
    await t.pumpUntilSettled();
    expect(t.widget<TypeList>(find.byType(TypeList)).options.length, greaterThan(20));
    await t.enterText(line, 'price num');
    await t.pumpUntilSettled();
    await t.tap(find.descendant(of: find.byType(TypeList), matching: find.text('numeric(12,2)')));
    await t.pumpUntilSettled();
    final typed = t.widget<TextField>(line).controller!;
    expect((typed.text, typed.selection.textInside(typed.text)), ('price numeric(12,2)', '12,2'));
    await t.enterText(line, 'name te');
    await t.pumpUntilSettled();
    await t.sendKeyEvent(LogicalKeyboardKey.arrowDown);
    await t.pump();
    await t.testTextInput.receiveAction(TextInputAction.done);
    await t.pumpUntilSettled();
    expect(typed.text, 'name text');
    await t.testTextInput.receiveAction(TextInputAction.done);
    await t.pumpUntilSettled();
    await type('');
    expect(find.byType(TextField), findsNothing);
    page.addTable(const Offset(420, 160));
    await t.pumpUntilSettled();
    await type('book');
    await type('title');
    await type('author_id text');
    await type('');
    expect(page.plan.of('book')!.columns.map((c) => c['name']), ['id', 'title', 'author_id']);

    // Drawn from the key to the field with the mouse: it is known which
    // refers to which, and of what type it has to be.
    Future<void> whole() async {
      // What was said last may lie over the drawing's end.
      ScaffoldMessenger.of(t.element(find.byType(DesignerPage))).clearSnackBars();
      await t.tapAt(t.getCenter(find.byType(DesignerPage)) + const Offset(0, 200));
      await t.tap(find.byTooltip('All of it'));
      await t.pumpUntilSettled();
    }

    await whole();
    final pull = await t.startGesture(at('author', 'id'), kind: PointerDeviceKind.mouse);
    await pull.moveBy(const Offset(30, 10));
    await t.pump();
    await pull.moveTo(at('book', 'author_id'));
    await t.pump();
    await pull.up();
    await t.pumpUntilSettled();
    expect(page.plan.of('book')!.relations, hasLength(1), reason: '${at('author', 'id')} ${at('book', 'author_id')}');
    final k = page.plan.of('book')!.relations.single;
    expect(
      [k['columns'], k['to'], k['to_columns']],
      [
        ['author_id'],
        'author',
        ['id'],
      ],
    );
    expect(page.plan.of('book')!.column('author_id')!['type_name'], page.plan.of('author')!.column('id')!['type_name']);
    page.undo();
    await t.pump();
    expect(page.plan.of('book')!.relations, isEmpty);
    page.redo();
    await t.pump();
    expect(page.drawing!.relations, hasLength(1));

    // By taps alone, as on a phone: a table of its own between two.
    page.addTable(const Offset(420, -160));
    await t.pumpUntilSettled();
    await type('tag');
    await type('');
    await whole();
    await t.tapAt(at('tag'));
    await t.pumpUntilSettled();
    await t.tap(find.text('Many to many…'));
    await t.pumpUntilSettled();
    await t.tapAt(at('book'));
    await t.pumpUntilSettled();
    expect(page.plan.of('tag_book')!.key, ['tag_id', 'book_id']);
    expect(page.plan.of('tag_book')!.relations.map((r) => r['on_delete']), ['cascade', 'cascade']);

    Future<String> apply() async {
      await t.tap(
        find.text('Apply…').evaluate().isEmpty ? find.byTooltip('Apply to the database…') : find.text('Apply…'),
      );
      await t.pumpUntilSettled();
      final look = t.state<ComparePageState>(find.byType(ComparePage));
      await t.until('the look', () => !look.busy && look.found != null, told: () => '${look.error}');
      final sql = look.sql;
      await t.pumpUntilSettled();
      await t.tap(find.text('Apply…'));
      await t.pumpUntilSettled();
      await t.tap(find.text('Apply'));
      await t.until('it is made', () => find.byType(ComparePage).evaluate().isEmpty);
      await t.pumpUntilSettled();
      return sql;
    }

    expect(w.tables, isEmpty);
    expect(await apply(), allOf(contains('CREATE TABLE author'), contains('CREATE TABLE tag_book')));
    await t.until('the tables', () => w.tables.length == 4 && w.foreignKeys.length == 3);
    await t.until('they are known', () => page.plan.tables.every((x) => x.design['was'] == x.name));

    // Renamed in place, and in the page of the whole table.
    await whole();
    await t.tapAt(at('author', 'name'));
    await t.pump(const Duration(milliseconds: 60));
    await t.tapAt(at('author', 'name'));
    await t.pumpUntilSettled();
    await type('full_name');
    page.open(page.plan.of('author')!).ignore();
    await t.pumpUntilSettled();
    t.state<DesignPageState>(find.byType(DesignPage)).draft!.columns.first.json['name'] = 'nr';
    await t.enterText(find.widgetWithText(TextFormField, 'Table name'), 'writer');
    await t.until('it can be taken', () => t.widget<FilledButton>(find.widgetWithText(FilledButton, 'Done')).enabled);
    await t.tap(find.text('Done'));
    await t.pumpUntilSettled();
    expect(page.plan.of('book')!.relations.single['to'], 'writer');
    expect(page.plan.of('book')!.relations.single['to_columns'], ['nr']);
    final sql = await apply();
    expect(
      sql,
      allOf(contains('RENAME TO writer'), contains('RENAME COLUMN name TO full_name'), isNot(contains('DROP'))),
    );
    await t.until('its names', () => w.foreignKeys.any((x) => x.references == 'writer' && x.toColumns.single == 'nr'));

    // A file and back; asked about before it is lost.
    final file = File('${Directory.systemTemp.createTempSync('wb-plan').path}/a.diagram.json');
    await t.runAsync(() => file.writeAsString(page.plan.write()));
    final text = page.plan.write();
    expect(text, isNot(contains(': null')));
    page.change(() => page.plan.drop(page.plan.of('tag')!));
    expect(page.plan.of('tag_book')!.relations, hasLength(1));
    await t.runAsync(() => page.openAt(file.path));
    await t.pumpUntilSettled();
    expect([page.plan.write() == text, page.edited], [true, false]);
    page.change(() => page.plan.dropColumn(page.plan.of('book')!, 'author_id'));
    await t.pump();
    await t.binding.handlePopRoute();
    await t.pumpUntilSettled();
    expect(find.text('Save the diagram?'), findsOneWidget);
    await t.tap(find.text('Don’t save'));
    await t.pumpUntilSettled();
    expect(find.byType(DesignerPage), findsNothing);
    file.parent.deleteSync(recursive: true);
    t.app.close(w);
    await t.pumpUntilSettled();
  });

  testWidgets('A view is planned, by what it is to read from', (t) async {
    await start(t);
    final w = t.app.scratch('Views planned');
    await t.until('it', () => w.linkState == 'ready');
    DesignerPage.show(
      t.element(find.byType(Home)),
      t.app,
      w,
      plan: Plan('nucleus', [
        PlanTable({
          'name': 'orders',
          'columns': [
            {'name': 'id', 'type_name': 'integer'},
            {'name': 'customer_id', 'type_name': 'integer'},
          ],
          'key': ['id'],
          'foreign_keys': [
            {
              'columns': ['customer_id'],
              'to': 'customer',
              'to_columns': ['id'],
            },
          ],
        }, Offset.zero),
        PlanTable({
          'name': 'customer',
          'columns': [
            {'name': 'id', 'type_name': 'integer'},
            {'name': 'name', 'type_name': 'text'},
          ],
          'key': ['id'],
        }, Offset.zero),
      ]),
    ).ignore();
    await t.pumpUntilSettled();
    final page = t.state<DesignerPageState>(find.byType(DesignerPage));
    page.addView().ignore();
    await t.pumpUntilSettled();
    final form = find.byType(AlertDialog);
    await t.tap(find.widgetWithText(FilledButton, 'Done'));
    await t.pumpUntilSettled();
    expect(find.textContaining('It needs a query'), findsOneWidget);
    await t.enterText(find.descendant(of: form, matching: find.widgetWithText(TextField, 'Name')), 'who_ordered');
    await t.tap(find.widgetWithText(FilterChip, 'orders'));
    await t.pumpUntilSettled();
    await t.tap(find.widgetWithText(FilledButton, 'Done'));
    await t.pumpUntilSettled();
    final v = page.plan.of('who_ordered')!;
    expect(v.columns.map((c) => c['name']), ['id', 'customer_id']);

    // Another table is let go over it: the query joins it, and it stands
    // where it stood.
    final paper = find.descendant(of: find.byType(DesignerPage), matching: find.byType(CustomPaint)).first;
    final there = page.plan.of('customer')!.place;
    final corner = t.getTopLeft(paper);
    final from = corner + page.on('customer'), to = corner + page.on('who_ordered');
    final hand = await t.startGesture(from, kind: PointerDeviceKind.mouse);
    for (var i = 1; i <= 5; i++) {
      await hand.moveTo(Offset.lerp(from, to, i / 5)!);
      await t.pump(const Duration(milliseconds: 20));
    }
    await hand.up();
    await t.pumpUntilSettled();
    expect(page.plan.of('customer')!.place, there);
    expect(v.sql, contains('JOIN customer c ON o.customer_id = c.id'));
    expect(v.columns.map((c) => '${c['name']} ${c['type_name']}'), [
      'id integer',
      'customer_id integer',
      'customer_id_2 integer',
      'name text',
    ]);
    expect(page.drawing!.relations.where((r) => r.reads), hasLength(2));

    // One written by hand is left to its hand.
    page.change(() => v.design['sql'] = 'SELECT count(*) AS n FROM orders');
    page.readAlso(v, page.plan.of('customer')!);
    await t.pumpUntilSettled();
    expect(v.sql, 'SELECT count(*) AS n FROM orders');
    final kept = Plan.read(page.plan.write());
    expect(kept.of('who_ordered')!.isView, isTrue);
    expect(kept.write(), page.plan.write());

    page.apply().ignore();
    await t.until('what is to be done', () => find.text('Apply…').hitTestable().evaluate().isNotEmpty);
    await t.pumpUntilSettled();
    await t.tap(find.text('Apply…').hitTestable());
    await t.pumpUntilSettled();
    await t.tap(find.widgetWithText(FilledButton, 'Apply'));
    await t.until('the view', () => w.tables.any((x) => x.name == 'who_ordered' && x.isView));
    await t.pumpUntilSettled();
    expect(page.plan.of('who_ordered')!.design['was'], 'who_ordered');
    Navigator.pop(t.element(find.byType(DesignerPage)));
    await t.pumpUntilSettled();
  });

  testWidgets('A database is made, entered, closed to others and dropped', skip: jdbc.isEmpty, (t) async {
    await start(t);
    final app = t.state<HomeState>(find.byType(Home)).app;
    final d = await Core.slow({
      'op': 'driver_add',
      'files': [jar],
    }) as Map<String, dynamic>;
    app.connect('Postgres', target: {'driver': 'jdbc', 'id': d['id'], 'url': jdbc, 'user': 'wb'});
    final w = t.workspace;
    await t.until('it', () => w.linkState == 'ready' && w.schemas.isNotEmpty);
    await t.run('DROP DATABASE IF EXISTS "wbd one" WITH (FORCE)');
    await t.run('DROP DATABASE IF EXISTS "wbd two" WITH (FORCE)');
    await t.run('DROP ROLE IF EXISTS wbd_in');
    await t.run('CREATE ROLE wbd_in LOGIN');

    Future<void> list() async {
      ServerPage.show(t.element(find.byType(Home)), app, t.workspace).ignore();
      await t.pumpUntilSettled();
      final page = t.state<ServerPageState>(find.byType(ServerPage));
      await t.until('the server', () => page.server.databaseRules != null);
      page.go('Databases');
      await t.pump();
      await t.until('the list', () => find.text('postgres').evaluate().isNotEmpty);
    }

    Future<void> sure(String button, String shown) async {
      Finder asked() => find.descendant(of: find.byType(AlertDialog), matching: find.textContaining(shown));
      await t.until('what is asked: $shown', () => asked().evaluate().isNotEmpty);
      await t.pumpUntilSettled();
      await t.tap(find.widgetWithText(FilledButton, button));
      await t.until('its end', () => find.byType(AlertDialog).evaluate().isEmpty);
      await t.pumpUntilSettled();
    }

    Future<void> tapOn(Finder f) async {
      ScaffoldMessenger.of(t.element(find.byType(DatabasePage))).clearSnackBars();
      await t.scrollUntilVisible(
        f,
        120,
        scrollable: find.descendant(of: find.byType(DatabasePage), matching: find.byType(Scrollable)).first,
      );
      await t.pumpUntilSettled();
      await t.tap(f);
      await t.pumpUntilSettled();
    }

    await list();
    expect(find.textContaining('this one'), findsOneWidget);
    await t.tap(find.text('New database'));
    await t.pumpUntilSettled();
    await t.tap(find.text('Create…'));
    await t.pump();
    expect(find.text('It needs a name.'), findsOneWidget);
    await t.enterText(find.widgetWithText(TextField, 'Name'), 'wbd one');
    await tapOn(find.widgetWithText(ChoiceChip, 'Only those chosen'));
    await t.until('the roles', () => find.widgetWithText(FilterChip, 'wbd_in').evaluate().isNotEmpty);
    await tapOn(find.widgetWithText(FilterChip, 'wbd_in'));
    await t.tap(find.text('Create…'));
    await sure('Apply', 'REVOKE CONNECT, TEMPORARY ON DATABASE "wbd one" FROM PUBLIC');
    await t.until('the new one', () => find.text('wbd one').evaluate().isNotEmpty);

    // Entered with the same login; another page of it is in it too.
    await t.tap(
      find.descendant(of: find.widgetWithText(ListTile, 'wbd one'), matching: find.byTooltip('A page in it')),
    );
    await t.until('a page in it', () => app.active != w && app.active?.linkState == 'ready');
    await t.pumpUntilSettled();
    expect(find.byType(ServerPage), findsNothing);
    final there = app.active!;
    expect(there.title, 'Postgres · wbd one');
    await t.run('CREATE TABLE here (id int)');
    expect(there.sameDatabase(w), isFalse);
    final more = app.another(there);
    await t.until('another', () => more.linkState == 'ready' && more.tables.any((x) => x.name == 'here'));
    app
      ..close(more)
      ..close(there)
      ..show(w);
    await t.pumpUntilSettled();

    await list();
    await t.tap(find.text('wbd one'));
    await t.pumpUntilSettled();
    await t.until('who may enter', () => find.text('wbd_in').evaluate().isNotEmpty);
    final everybody = find.ancestor(of: find.text('everybody'), matching: find.byType(Wrap)).first;
    await tapOn(find.descendant(of: everybody, matching: find.widgetWithText(FilterChip, 'Enter')));
    await sure('Apply', 'GRANT CONNECT ON DATABASE "wbd one" TO PUBLIC');
    await t.until('everybody', () => find.textContaining('Everybody who can log in').evaluate().isNotEmpty);
    await t.enterText(find.widgetWithText(TextField, 'Name'), 'wbd two');
    await t.enterText(find.widgetWithText(TextField, 'Most connections at once'), '7');
    await t.tap(find.text('Save…'));
    await sure('Apply', 'RENAME TO "wbd two"');
    await t.until('its new name', () => find.text('wbd two').evaluate().isNotEmpty);
    expect(find.textContaining('of 7'), findsOneWidget);

    await t.tap(find.text('wbd two'));
    await t.pumpUntilSettled();
    await t.tap(find.byTooltip('Drop'));
    await t.pumpUntilSettled();
    expect(t.widget<FilledButton>(find.widgetWithText(FilledButton, 'Go on…')).onPressed, isNull);
    await t.enterText(find.widgetWithText(TextField, 'Type its name to drop it'), 'wbd two');
    await t.pump();
    await t.tap(find.widgetWithText(FilledButton, 'Go on…'));
    await sure('Drop', 'DROP DATABASE "wbd two"');
    await t.until('it gone', () => find.byType(DatabasePage).evaluate().isEmpty);
    await t.until('the list without it', () => find.text('wbd two').evaluate().isEmpty);
    Navigator.of(t.element(find.byType(ServerPage))).pop();
    await t.pumpUntilSettled();
    await t.run('DROP ROLE wbd_in');
    app.close(w);
    await t.pump();
  });

  for (final (on, given, target) in both) {
    testWidgets('An index of some of the rows is made in the form, $on', skip: !given, (t) async {
      await start(t);
      final app = t.state<HomeState>(find.byType(Home)).app;
      app.connect(on, target: await target());
      final w = t.workspace;
      await t.until('it', () => w.linkState == 'ready' && w.schemas.isNotEmpty);
      await t.run('DROP TABLE IF EXISTS wbi');
      await t.run('CREATE TABLE wbi (id int PRIMARY KEY, a int, gone date)');
      DesignPage.show(t.element(find.byType(Home)), app, w, table: 'wbi').ignore();
      await t.pumpUntilSettled();
      final page = t.state<DesignPageState>(find.byType(DesignPage));
      await t.until('the table', () => page.draft != null);
      await t.pumpUntilSettled();
      await t.tap(find.text('Indexes'));
      await t.pumpUntilSettled();
      await t.tap(find.text('Add index'));
      await t.pumpUntilSettled();
      await t.tap(find.widgetWithText(FilterChip, 'a'));
      await t.enterText(find.widgetWithText(TextFormField, 'Only rows where'), 'gone IS NULL');
      await t.until('its SQL', () => page.statements.any((s) => s.contains('WHERE gone IS NULL')));
      await t.run(page.statements.single);
      Navigator.of(t.element(find.byType(DesignPage))).popUntil((r) => r.isFirst);
      await t.pumpUntilSettled();
      final there = (await readDesign(w)).firstWhere((x) => x['name'] == 'wbi');
      expect(((there['indexes'] as List).single as Map)['condition'], 'gone IS NULL');
      await t.run('DROP TABLE wbi');
      app.close(w);
      await t.pump();
    });

    testWidgets('Tables of several schemas are planned together, $on', skip: !given, (t) async {
      await start(t);
      final app = t.state<HomeState>(find.byType(Home)).app;
      app.connect(on, target: await target());
      final w = t.workspace;
      await t.until('it', () => w.linkState == 'ready' && w.schemas.isNotEmpty);
      await t.run('DROP SCHEMA IF EXISTS wbp_a CASCADE');
      await t.run('DROP SCHEMA IF EXISTS wbp_b CASCADE');
      DesignerPage.show(t.element(find.byType(Home)), app, w).ignore();
      await t.pumpUntilSettled();
      final page = t.state<DesignerPageState>(find.byType(DesignerPage));
      page.chooseSchemas().ignore();
      await t.pumpUntilSettled();
      for (final n in ['wbp_a', 'wbp_b']) {
        await t.enterText(find.widgetWithText(TextField, 'A new schema'), n);
        await t.testTextInput.receiveAction(TextInputAction.done);
        await t.pumpUntilSettled();
      }
      await t.tap(find.widgetWithText(FilledButton, 'Done'));
      await t.pumpUntilSettled();
      expect(page.plan.schemas, ['public', 'wbp_a', 'wbp_b']);
      PlanTable one(String schema, String name) => PlanTable({
        'name': name,
        'schema': schema,
        'columns': [
          {'name': 'id', 'type_name': 'integer'},
        ],
        'key': ['id'],
      }, Offset.zero);
      page.change(() {
        page.plan.tables.addAll([one('wbp_a', 'thing'), one('wbp_b', 'thing'), one('wbp_b', 'part')]);
        page.plan.refer(page.plan.of('part')!, page.plan.of('thing', 'wbp_a')!);
      });
      await t.pumpUntilSettled();
      final k = page.plan.of('part')!.relations.single;
      expect((k['to_schema'], k['to']), ('wbp_a', 'thing'));
      expect(page.drawing!.frames.keys.map((f) => f.name), unorderedEquals(['wbp_a', 'wbp_b']));
      // To where its name is taken it does not go; under another it does.
      page.move(page.plan.of('thing', 'wbp_a')!, 'wbp_b');
      expect(page.plan.of('thing', 'wbp_a'), isNotNull);
      await t.pumpUntilSettled();
      page.change(() => page.plan.renameTable(page.plan.of('thing', 'wbp_a')!, 'whole'));
      page.move(page.plan.of('whole')!, 'wbp_b');
      await t.pumpUntilSettled();
      expect((k['to_schema'], k['to']), ('', 'whole'));
      page.move(page.plan.of('part')!, 'wbp_a');
      await t.pumpUntilSettled();
      expect(page.plan.of('part')!.relations.single['to_schema'], 'wbp_b');
      // It waits for the end, and is not asked of the rows there are.
      ScaffoldMessenger.of(t.element(find.byType(DesignerPage))).clearSnackBars();
      page.line = 0;
      page.change(() {});
      await t.pumpUntilSettled();
      if (find.text('Properties…').evaluate().isNotEmpty) await t.tap(find.text('Properties…'));
      await t.pumpUntilSettled();
      await t.reach(find.text('At once').last);
      await t.pumpUntilSettled();
      await t.tap(find.text('When the transaction ends (deferred)').last);
      await t.pumpUntilSettled();
      await t.reach(find.text('Existing rows too'));
      await t.pumpUntilSettled();
      if (find.byType(BottomSheet).evaluate().isNotEmpty) {
        Navigator.pop(t.element(find.byType(BottomSheet)));
        await t.pumpUntilSettled();
      }
      final late = page.plan.of('part')!.relations.single;
      expect((late['late'], late['unchecked']), ('deferred', true));
      page.apply().ignore();
      await t.until('what is to be done', () => find.text('Apply…').hitTestable().evaluate().isNotEmpty);
      await t.pumpUntilSettled();
      await t.tap(find.text('Apply…').hitTestable());
      await t.pumpUntilSettled();
      await t.tap(find.widgetWithText(FilledButton, 'Apply'));
      await t.until('them', () => w.tables.any((x) => x.path == 'wbp_a.part'));
      await t.pumpUntilSettled();
      expect(w.tables.map((x) => x.path), containsAll(['wbp_a.part', 'wbp_b.whole', 'wbp_b.thing']));
      final there = await Core.slow({
        'op': 'drawing',
        'conn': w.conn,
        'schema': w.schema,
        'schemas': ['wbp_a', 'wbp_b'],
      }) as Map<String, dynamic>;
      final kept = ((there['tables'] as List).firstWhere((x) => x['name'] == 'part')['foreign_keys'] as List).single;
      expect((kept['late'], kept['unchecked']), ('deferred', true));
      Navigator.pop(t.element(find.byType(DesignerPage)));
      await t.pumpUntilSettled();
      await t.run('DROP SCHEMA wbp_a CASCADE');
      await t.run('DROP SCHEMA wbp_b CASCADE');
    });
  }

  testWidgets('Functions are run by a form, triggers switched and made by choices', skip: jdbc.isEmpty, (t) async {
    await start(t);
    final app = t.state<HomeState>(find.byType(Home)).app;
    final d = await Core.slow({
      'op': 'driver_add',
      'files': [jar],
    }) as Map<String, dynamic>;
    app.connect('Postgres', target: {'driver': 'jdbc', 'id': d['id'], 'url': jdbc, 'user': 'wb'});
    final w = t.workspace;
    await t.until('it', () => w.linkState == 'ready' && w.schemas.isNotEmpty);
    for (final sql in [
      'DROP SCHEMA IF EXISTS wbf CASCADE',
      'CREATE SCHEMA wbf',
      'CREATE TABLE wbf.orders (id int, n int)',
      r'CREATE FUNCTION wbf.price(n int, tax int DEFAULT 27) RETURNS int LANGUAGE sql AS $$ SELECT n + n * tax / 100 $$',
      r'CREATE FUNCTION wbf.stamp() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN NEW.n := 1; RETURN NEW; END $$',
      'CREATE TRIGGER first BEFORE INSERT ON wbf.orders FOR EACH ROW EXECUTE FUNCTION wbf.stamp()',
    ]) {
      await t.run(sql);
    }
    await t.until('the schema', () => w.schemas.contains('wbf'));
    w.chooseSchema('wbf');
    await t.until('its tables', () => w.schema == 'wbf' && w.tables.any((x) => x.name == 'orders'));

    Future<RoutinesPageState> open() async {
      RoutinesPage.show(t.element(find.byType(Home)), app, w).ignore();
      await t.pump();
      await t.pump(const Duration(milliseconds: 500));
      final page = t.state<RoutinesPageState>(find.byType(RoutinesPage));
      await t.until('them', () => page.all != null || page.error != null);
      await t.pumpUntilSettled();
      expect(page.error, isNull);
      return page;
    }

    var page = await open();
    Routine of(String name) => page.all!.firstWhere((r) => r.plain == name);
    expect(page.all!.map((r) => r.plain), unorderedEquals(['price', 'stamp', 'first']));
    expect(of('stamp').callable, isFalse);
    await t.tap(find.widgetWithText(ChoiceChip, 'Triggers'));
    await t.pumpUntilSettled();
    expect(find.descendant(of: find.byType(RoutinesPage), matching: find.byIcon(Icons.play_arrow)), findsNothing);

    // Off, after the question; and on again without one.
    await t.tap(find.byType(Switch));
    await t.pumpUntilSettled();
    await t.tap(find.widgetWithText(FilledButton, 'Switch off'));
    await t.until('off', () => of('first').on == false);
    await t.pumpUntilSettled();
    await t.tap(find.byType(Switch));
    await t.until('on', () => of('first').on == true);
    await t.pumpUntilSettled();

    // Another event for it: the SQL opens, to be looked at first.
    page.trigger(of('first')).ignore();
    await t.pumpUntilSettled();
    await t.tap(find.widgetWithText(FilterChip, 'update'));
    await t.pumpUntilSettled();
    await t.tap(find.widgetWithText(FilledButton, 'Open as SQL'));
    await t.pumpUntilSettled();
    expect(find.byType(RoutinesPage), findsNothing);
    expect(t.workspace, isNot(w));
    expect(t.workspace.sql.text, contains('CREATE OR REPLACE TRIGGER first\nBEFORE INSERT OR UPDATE ON orders'));

    // What is typed is given, what is not is left to its default.
    app.show(w);
    await t.pumpUntilSettled();
    page = await open();
    page.call(of('price')).ignore();
    await t.pumpUntilSettled();
    final form = find.byType(CallForm);
    await t.enterText(find.descendant(of: form, matching: find.byType(TextField)).first, '200');
    await t.pumpUntilSettled();
    await t.tap(find.descendant(of: form, matching: find.widgetWithText(FilledButton, 'Run')));
    await t.pumpUntilSettled();
    final ran = t.workspace;
    expect(ran, isNot(w));
    await t.until('the result', () => ran.hasResult && !ran.running);
    expect(ran.sql.text.trim(), 'SELECT * FROM price(200);');
    expect(ran.rows, 1);
    await t.run('DROP SCHEMA wbf CASCADE');
  });

  testWidgets('What runs by the clock is made, changed, switched and dropped', skip: jdbc.isEmpty, (t) async {
    await start(t);
    final app = t.state<HomeState>(find.byType(Home)).app;
    final d = await Core.slow({
      'op': 'driver_add',
      'files': [jar],
    }) as Map<String, dynamic>;
    // One without pg_cron says what is missing; one with it does it all.
    const cron = String.fromEnvironment('CRON');
    for (final url in [jdbc, if (cron.isNotEmpty) cron]) {
      app.connect('Postgres', target: {'driver': 'jdbc', 'id': d['id'], 'url': url, 'user': 'wb'});
      final w = t.workspace;
      await t.until('it', () => w.linkState == 'ready' && w.schemas.isNotEmpty && w.design != null);
      SchedulesPage.show(t.element(find.byType(Home)), app, w).ignore();
      await t.pump();
      await t.pump(const Duration(milliseconds: 500));
      final page = t.state<SchedulesPageState>(find.byType(SchedulesPage));
      await t.until('them', () => page.all != null || page.error != null);
      await t.pumpUntilSettled();
      expect(page.error, isNull);
      if (url != cron) {
        expect(find.textContaining('pg_cron'), findsOneWidget);
        await t.pageBack();
        await t.pumpUntilSettled();
        continue;
      }
      Schedule? mine() => page.all!.where((s) => s.name == 'wba_night').firstOrNull;
      if (mine() case final old?) {
        await Core.slow({
          'op': 'schedule_apply',
          'conn': w.conn,
          'schema': w.schema,
          'what': 'drop',
          'schedule': old.json,
        });
      }
      page.edit().ignore();
      await t.pumpUntilSettled();
      final fields = find.descendant(of: find.byType(ScheduleForm), matching: find.byType(TextField));
      await t.enterText(fields.at(0), 'wba_night');
      await t.enterText(fields.at(1), '61 * * * *');
      await t.pumpUntilSettled();
      expect(find.byType(Wrong), findsOneWidget);
      await t.enterText(fields.at(1), '30 2 * * mon');
      await t.enterText(fields.at(2), 'SELECT 1;');
      await t.pumpUntilSettled();
      expect(find.textContaining('02:30'), findsOneWidget);
      await t.tap(find.widgetWithText(FilledButton, 'Save'));
      await t.until('it is there', () => mine() != null);
      await t.pumpUntilSettled();
      expect((mine()!.says, mine()!.sql, mine()!.on), ('30 2 * * mon', 'SELECT 1', true));
      expect(mine()!.next, endsWith('02:30'));

      page.turn(mine()!, false).ignore();
      await t.pumpUntilSettled();
      await t.tap(find.widgetWithText(FilledButton, 'Switch off'));
      await t.until('it is off', () => mine()!.on == false);
      await t.pumpUntilSettled();
      page.drop(mine()!).ignore();
      await t.pumpUntilSettled();
      await t.tap(find.widgetWithText(FilledButton, 'Drop'));
      await t.until('it is gone', () => mine() == null);
      await t.pumpUntilSettled();
    }
  });

  testWidgets('what a relation is: its name, kind, direction and rules', (t) async {
    await start(t);
    final w = t.app.scratch('Related');
    await t.until('it', () => w.linkState == 'ready');
    await t.run('CREATE TABLE a (id integer PRIMARY KEY)');
    await t.run('CREATE TABLE b (id integer PRIMARY KEY, a_id integer REFERENCES a (id))');
    await t.run('INSERT INTO a VALUES (1), (2)');
    await t.run('INSERT INTO b VALUES (1, 1), (2, 2)');
    await t.until('the tables', () => w.tables.length == 2 && w.foreignKeys.length == 1);
    DesignerPage.show(t.element(find.byType(Home)), t.app, w).ignore();
    await t.pumpUntilSettled();
    final page = t.state<DesignerPageState>(find.byType(DesignerPage));
    page.take().ignore();
    await t.pumpUntilSettled();
    await t.tap(find.widgetWithText(FilledButton, 'Add'));
    await t.until('the lines', () => page.drawing!.relations.length == 1);
    await t.pumpUntilSettled();
    Json k(String table) => page.plan.of(table)!.relations.single;

    Future<void> look() async {
      ScaffoldMessenger.of(t.element(find.byType(DesignerPage))).clearSnackBars();
      page.line = 0;
      page.change(() {});
      await t.pumpUntilSettled();
      if (find.text('Properties…').evaluate().isNotEmpty) await t.tap(find.text('Properties…'));
      await t.pumpUntilSettled();
    }

    Future<void> pick(String now, String next) async {
      await t.reach(find.text(now).last);
      await t.pumpUntilSettled();
      await t.tap(find.text(next).last);
      await t.pumpUntilSettled();
    }

    await look();
    expect(find.text('Many to one'), findsOneWidget);
    expect(page.drawing!.relations.single.one, isFalse);
    final name = find.widgetWithText(TextField, 'Name');
    await t.tap(name);
    await t.pump();
    await t.enterText(name, 'b_of_a');
    // Backspace is the name's while it is typed, and takes no line out.
    await t.sendKeyEvent(LogicalKeyboardKey.backspace);
    await t.pump();
    expect(page.plan.of('b')!.relations, hasLength(1));
    await t.enterText(name, 'b_of_a');
    await t.testTextInput.receiveAction(TextInputAction.done);
    await t.pumpUntilSettled();
    expect(k('b')['name'], 'b_of_a');
    await pick('Many to one', 'One to one');
    expect(page.drawing!.relations.single.one, isTrue);
    await t.reach(find.byType(Switch).first);
    await t.pumpUntilSettled();
    expect(page.plan.of('b')!.column('a_id')!['nullable'], isFalse);
    // What takes no NULL is not set to it: the one gives way to the other.
    page.change(() => page.plan.setRule(page.plan.of('b')!, k('b'), 'on_delete', 'set null'));
    expect(page.plan.needed(page.plan.of('b')!, k('b')), isFalse);
    page.change(() => page.plan.setNeeded(page.plan.of('b')!, k('b'), true));
    expect(k('b')['on_delete'], 'no action');
    page.change(() => page.plan.setRule(page.plan.of('b')!, k('b'), 'on_delete', 'cascade'));

    Future<String> made() async {
      if (find.byType(BottomSheet).evaluate().isNotEmpty) Navigator.pop(t.element(find.byType(BottomSheet)));
      await t.pumpUntilSettled();
      page.apply().ignore();
      await t.pumpUntilSettled();
      final look = t.state<ComparePageState>(find.byType(ComparePage));
      await t.until('the look', () => !look.busy && look.found != null, told: () => '${look.error}');
      final sql = look.sql;
      await t.pumpUntilSettled();
      await t.tap(find.text('Apply…'));
      await t.pumpUntilSettled();
      await t.tap(find.text('Apply'));
      await t.until('it is made', () => find.byType(ComparePage).evaluate().isEmpty);
      await t.until('it is known', () => page.plan.tables.every((x) => x.design['was'] == x.name));
      await t.pumpUntilSettled();
      return sql;
    }

    expect(await made(), allOf(contains('b_of_a'), contains('CASCADE'), contains('UNIQUE'), contains('SET NOT NULL')));

    // Round, and the field that had it asked about: there are values in it.
    await look();
    await t.reach(find.text('Turn it round'));
    await t.pumpUntilSettled();
    expect(find.text('Drop b.a_id too?'), findsOneWidget);
    await t.tap(find.text('Keep'));
    await t.pumpUntilSettled();
    expect(page.plan.of('b')!.relations, isEmpty);
    expect(page.plan.of('b')!.column('a_id'), isNotNull);
    expect(
      [k('a')['columns'], k('a')['to'], page.drawing!.relations.single.one],
      [
        ['b_id'],
        'b',
        true,
      ],
    );
    page.undo();
    await t.pumpUntilSettled();
    expect(k('b')['columns'], ['a_id']);

    // Many to many: the table between is made, and chosen.
    await look();
    await pick('One to one', 'Many to many');
    await t.tap(find.text('Drop').last);
    await t.pumpUntilSettled();
    expect(find.byType(BottomSheet), findsNothing);
    expect(page.chosen!.name, 'b_a');
    expect(page.plan.of('b_a')!.key, ['b_id', 'a_id']);
    expect(page.plan.of('b')!.column('a_id'), isNull);
    expect(await made(), allOf(contains('CREATE TABLE b_a'), contains('DROP COLUMN a_id')));
    await t.until('its relations', () => w.foreignKeys.length == 2);
    expect(page.edited && page.plan.tables.isEmpty, isFalse);
    page.plan.tables.clear();
    Navigator.pop(t.element(find.byType(DesignerPage)));
    await t.pumpUntilSettled();
    t.app.close(w);
    await t.pumpUntilSettled();
  });

  testWidgets('another language, from now on and after a restart', (t) async {
    await start(t);
    final w = t.app.scratch('Kept');
    await t.until('it', () => w.linkState == 'ready');
    w.sql.text = 'SELECT 1';
    SettingsPage.show(t.element(find.byType(Home)), t.app).ignore();
    await t.pumpUntilSettled();
    expect(find.text('Settings'), findsOneWidget);
    await t.reach(find.text('English'));
    await t.tap(find.text('Magyar').last);
    await t.until('Hungarian', () => language.value == 'hu');
    await t.pumpUntilSettled();
    expect(find.text('Beállítások'), findsOneWidget);
    expect(find.text('Settings'), findsNothing);
    Navigator.pop(t.element(find.byType(SettingsPage)));
    await t.pumpUntilSettled();
    // What was there before is said anew, and is still there.
    expect(find.text('Futtatás'), findsOneWidget);
    expect(t.workspace.sql.text, 'SELECT 1');
    await speak('en');
    await t.app.load();
    expect(language.value, 'hu');
    await t.app.setLanguage('en');
    await t.pumpUntilSettled();
    expect(find.text('Run'), findsOneWidget);
    t.app.close(w);
    await t.pumpUntilSettled();
  });

  testWidgets('results of two databases in one query', (t) async {
    await start(t);
    final app = t.app;
    final shop = app.scratch('Shop');
    await t.pump();
    await t.run(
      "CREATE TABLE customers AS SELECT i AS id, 'Customer ' || i AS name FROM generate_series(1, 50) AS g(i)",
    );
    await t.run('SELECT * FROM customers');
    final (run, names) = (shop.run!, [for (final c in shop.columns) c.name]);
    showGather(t.element(find.byType(WorkspaceView)), app, shop).ignore();
    await t.pump();
    await t.pump(const Duration(milliseconds: 400));
    // It is called after the table it comes from; the place is a new one.
    expect(find.widgetWithText(TextField, 'customers'), findsWidgets);
    await t.tap(find.text('Make the table'));
    await t.until('the new page', () => app.active != shop && app.active!.sql.text.isNotEmpty);
    final joined = app.active!;
    expect(joined.inMemory, isTrue);
    expect(joined.sql.text, 'SELECT *\nFROM customers');
    await t.until('its table', () => joined.tables.any((x) => x.name == 'customers'));

    app.show(shop);
    await t.pump();
    await t.run('SELECT i AS nr, 1 + i % 50 AS id, i * 10 AS total FROM generate_series(1, 200) AS g(i)');
    await gather(
      t.element(find.byType(WorkspaceView)),
      app,
      shop.run!,
      [for (final c in shop.columns) c.name],
      joined,
      'orders',
    );
    expect(app.active, joined);
    expect(joined.sql.text, 'SELECT *\nFROM customers\nJOIN orders ON orders.id = customers.id');
    await t.run(joined.sql.text);
    expect(joined.rows, 200);
    // What is there is not replaced.
    unawaited(gather(t.element(find.byType(WorkspaceView)), app, run, names, joined, 'orders'));
    await t.until('why not', () => find.text('Not done').evaluate().isNotEmpty);
    await t.tap(find.text('Close'));
    await t.pump();
    await t.run('SELECT count(*) FROM orders');
    expect(Core.window(joined.run!, 0, 1, [0])!.text(0, 0), '200');
  });

  testWidgets('migrations written, applied and taken back', (t) async {
    await start(t);
    final dir = Directory.systemTemp.createTempSync('wb-migrations');
    addTearDown(() => dir.deleteSync(recursive: true));
    final app = t.app;
    final test = app.scratch('Test');
    await t.pump();
    await t.run('CREATE TABLE a (id int PRIMARY KEY)');
    final dev = app.scratch('Dev');
    await t.pump();
    await t.run('CREATE TABLE a (id int PRIMARY KEY, note text)');
    await t.run('CREATE TABLE b (id int PRIMARY KEY)');

    // What is new on one, as a file.
    ComparePage.show(t.element(find.byType(WorkspaceView)), app, test, like: dev).ignore();
    await t.pump();
    await t.pump(const Duration(milliseconds: 500));
    final page = t.state<ComparePageState>(find.byType(ComparePage));
    await page.compare();
    await t.pump();
    await t.tap(find.text('Save as a migration…'));
    await t.until('the form', () => find.byType(MigrationForm).evaluate().isNotEmpty);
    t.state<MigrationFormState>(find.byType(MigrationForm)).folder = dir.path;
    await t.enterText(find.descendant(of: find.byType(MigrationForm), matching: find.byType(TextField)), 'Notes and b');
    await t.pump();
    await t.tap(find.text('Save'));
    await t.until('the files', () => dir.listSync().length == 2);
    await t.pump(const Duration(milliseconds: 500));
    final files = [for (final f in dir.listSync()) f.path]..sort();
    expect(files.last, endsWith('_notes_and_b.sql'));
    expect(files.first, endsWith('_notes_and_b.down.sql'));
    Navigator.of(t.element(find.byType(ComparePage))).pop();
    await t.pump();
    await t.pump(const Duration(milliseconds: 500));

    Future<MigrationsPageState> on(Workspace w) async {
      MigrationsPage.show(t.element(find.byType(WorkspaceView)), app, w).ignore();
      await t.pump();
      await t.pump(const Duration(milliseconds: 500));
      final s = t.state<MigrationsPageState>(find.byType(MigrationsPage));
      await t.until('its folder', () => s.all != null && !s.busy);
      if (s.folder == null) await s.choose(dir.path);
      return s;
    }

    Future<void> agree(String button) async {
      await t.until('the question', () => find.byType(AlertDialog).evaluate().isNotEmpty);
      await t.pump(const Duration(milliseconds: 300));
      await t.tap(find.descendant(of: find.byType(AlertDialog), matching: find.text(button)));
      await t.pump();
      await t.pump(const Duration(milliseconds: 300));
    }

    // The folder is remembered for the database it was saved for.
    var s = await on(test);
    expect(s.folder, dir.path);
    expect(s.waiting.length, 1);
    await t.tap(find.text('Apply 1…'));
    await agree('Apply');
    await t.until('it is applied', () => !s.busy && s.waiting.isEmpty);
    expect(s.all!.single['state'], 'applied');
    await t.until('its table', () => test.tables.any((x) => x.name == 'b'));
    s.back(s.all!.single).ignore();
    await agree('Take back');
    await t.until('it is taken back', () => !s.busy && s.waiting.length == 1);
    await t.until('no table', () => !test.tables.any((x) => x.name == 'b'));
    Navigator.of(t.element(find.byType(MigrationsPage))).pop();
    await t.pump();
    await t.pump(const Duration(milliseconds: 500));

    // Where it was made it is only noted.
    s = await on(dev);
    s.have(s.waiting.single).ignore();
    await agree('Note it');
    await t.until('it is noted', () => !s.busy && s.waiting.isEmpty);
    Navigator.of(t.element(find.byType(MigrationsPage))).pop();
    await t.pump();
    await t.pump(const Duration(milliseconds: 500));
  });

  test('when a watched value is worth telling', () {
    expect(Watch.met(Limit.above, null, '100.5', '100'), isTrue);
    expect(Watch.met(Limit.above, null, '100', '100'), isFalse);
    expect(Watch.met(Limit.above, null, 'NULL', '1'), isFalse);
    expect(Watch.met(Limit.below, null, '9', '10'), isTrue); // as numbers, not as texts
    expect(Watch.met(Limit.equal, null, '1.0', '1'), isTrue);
    expect(Watch.met(Limit.equal, null, 'down', 'down'), isTrue);
    expect(Watch.met(Limit.other, null, 'ok', 'ok'), isFalse);
    expect(Watch.met(Limit.changed, null, '1', ''), isFalse); // the first is no change
    expect(Watch.met(Limit.changed, '1', '2', ''), isTrue);
  });

  testWidgets('rows made up, and what is odd in them', (t) async {
    await start(t);
    final app = t.app, w = app.scratch('Shop');
    await t.pump();
    await t.run('CREATE TABLE people (id int PRIMARY KEY, name text NOT NULL, city text, born date)');
    await t.until('the table', () => w.tables.any((x) => x.name == 'people'));
    showSeed(t.element(find.byType(WorkspaceView)), app, w, table: w.tables.single).ignore();
    await t.pumpUntilSettled();
    await t.enterText(find.widgetWithText(TextField, 'New rows in each table'), 'x');
    await t.pump();
    expect(find.textContaining('From 1 to 1'), findsOneWidget);
    await t.enterText(find.widgetWithText(TextField, 'New rows in each table'), '40');
    await t.pump();
    await t.tap(find.widgetWithText(MainButton, 'Fill'));
    await t.until('what was made', () => find.textContaining('people: 40 rows').evaluate().isNotEmpty);
    await t.tap(find.text('Close'));
    await t.pumpUntilSettled();
    await t.run("INSERT INTO people VALUES (1001, 'Ada', 'Pécs', '1990-01-01'), (1002, 'Bob', 'pécs ', '2190-01-01')");

    showQuality(t.element(find.byType(WorkspaceView)), app, w, w.tables.single).ignore();
    await t.until('what is odd', () => find.byType(QualityPage).evaluate().isNotEmpty);
    await t.pumpUntilSettled();
    expect(find.textContaining('1 values are written in more than one way'), findsOneWidget);
    expect(find.textContaining('A day out of the ordinary in 1'), findsOneWidget);
    // The rows themselves, on a page of their own.
    await t.reach(
      find.descendant(
        of: find.ancestor(of: find.textContaining('A day out of the ordinary'), matching: find.byType(ListTile)),
        matching: find.text('See them'),
      ),
    );
    expect(find.byType(QualityPage), findsNothing);
    expect(app.active!.sql.text, contains('born'));
  });

  testWidgets('a dashboard asked again by itself, and kept', (t) async {
    await start(t);
    final app = t.app, w = app.scratch('Shop');
    await t.pump();
    await t.run('CREATE TABLE sold (city text, n int)');
    await t.run("INSERT INTO sold VALUES ('Pécs', 3), ('Eger', 5)");
    askTile(t.element(find.byType(WorkspaceView)), app, w, 'SELECT city, n FROM sold ORDER BY city').ignore();
    await t.pumpUntilSettled();
    await t.enterText(find.widgetWithText(TextField, 'Its title'), 'Sold by city');
    await t.pump();
    await t.tap(find.text('Put it there'));
    await t.until('that it is there', () => find.text('It is on the dashboard.').evaluate().isNotEmpty);

    DashboardPage.show(t.element(find.byType(WorkspaceView)), app, w).ignore();
    await t.pumpUntilSettled();
    var page = t.state<DashboardPageState>(find.byType(DashboardPage));
    await t.until('its answer', () => page.asked != null, told: () => '${page.board?.tiles.single.error}');
    await t.pumpUntilSettled();
    expect(page.board!.tiles.single.drawn, isTrue);
    expect(find.byType(Chart), findsOneWidget);
    // A figure, and one that cannot be asked, which leaves the others be.
    await page.change(
      () => page.board!.tiles.addAll([
        BoardTile(title: 'All sold', sql: 'SELECT sum(n) FROM sold'),
        BoardTile(title: 'Not to be', sql: 'DELETE FROM sold'),
      ]),
    );
    await page.refresh();
    await t.pumpUntilSettled();
    expect(find.text('8'), findsOneWidget);
    expect(page.board!.tiles[2].error, contains('only statements that read'));

    // By itself.
    final before = page.asked;
    await page.change(() => page.board!.every = 1);
    await page.refresh();
    await t.until('another look', () => page.asked!.difference(before!).inMilliseconds > 900);
    Navigator.of(t.element(find.byType(DashboardPage))).pop();
    await t.pumpUntilSettled();
    DashboardPage.show(t.element(find.byType(WorkspaceView)), app, w).ignore();
    await t.pumpUntilSettled();
    page = t.state<DashboardPageState>(find.byType(DashboardPage));
    await t.until('the same again', () => page.board?.tiles.length == 3);
    expect(page.board!.every, 1);
    expect(page.board!.tiles.first.title, 'Sold by city');
  });

  testWidgets('when what is scheduled is due', (t) async {
    await start(t);
    final w = t.app.scratch('Shop');
    Timed at(Every e, DateTime last, {int hour = 2, int minute = 30, int weekday = 1}) =>
        Timed(w: w, name: 'x', folder: '/', every: e, hour: hour, minute: minute, weekday: weekday, last: last);
    expect(at(Every.day, DateTime(2026, 5, 4, 1)).next(), DateTime(2026, 5, 4, 2, 30));
    expect(at(Every.day, DateTime(2026, 5, 4, 2, 30)).next(), DateTime(2026, 5, 5, 2, 30));
    expect(at(Every.day, DateTime(2026, 12, 31, 5)).next(), DateTime(2027, 1, 1, 2, 30));
    expect(at(Every.hour, DateTime(2026, 5, 4, 23, 40), minute: 0).next(), DateTime(2026, 5, 5));
    // The fourth of May 2026 is a Monday.
    expect(at(Every.week, DateTime(2026, 5, 4, 1)).next(), DateTime(2026, 5, 4, 2, 30));
    expect(at(Every.week, DateTime(2026, 5, 4, 3)).next(), DateTime(2026, 5, 11, 2, 30));
    expect(at(Every.week, DateTime(2026, 5, 4, 3), weekday: 7).next(), DateTime(2026, 5, 10, 2, 30));
  });

  testWidgets('a backup and an export made by themselves', (t) async {
    await start(t);
    final app = t.app, w = app.scratch('Shop');
    await t.pump();
    await t.run('CREATE TABLE sold (city text, n int)');
    await t.run("INSERT INTO sold VALUES ('Pécs', 3), ('Eger', 5)");
    final folder = Directory.systemTemp.createTempSync('wb-timed');
    final mine = File('${folder.path}/Shop mine.csv')..writeAsStringSync('not to be touched');
    final old = DateTime.now().subtract(const Duration(days: 3));
    final backup = Timed(w: w, name: 'Shop: all', folder: folder.path, last: old);
    app.timed.add(backup);
    // Due since long: made up for once.
    app.timed.look();
    await t.until('the backup', () => backup.files.isNotEmpty || backup.error != null);
    expect(backup.error, isNull);
    expect(File(backup.files.single).lengthSync(), greaterThan(20));
    expect(backup.files.single, endsWith('.sql.gz'));
    expect(backup.next().isAfter(DateTime.now()), isTrue);
    app.timed.look();
    expect(backup.busy, isFalse);

    final export = Timed(
      w: w,
      name: 'Shop',
      folder: folder.path,
      sql: 'SELECT city, n FROM sold ORDER BY n',
      keep: 1,
      last: old,
    );
    await app.timed.run(export);
    expect(export.error, isNull);
    final first = File(export.files.single);
    expect(first.readAsStringSync(), contains('Eger'));
    await Future<void>.delayed(const Duration(milliseconds: 1100));
    await app.timed.run(export);
    // One is kept, and nothing that it did not make is deleted.
    expect(export.files, hasLength(1));
    expect(first.existsSync(), isFalse);
    expect(File(export.files.single).existsSync(), isTrue);
    expect(mine.readAsStringSync(), 'not to be touched');

    // What writes is not run, and leaves no file.
    final wrong = Timed(w: w, name: 'Wrong', folder: folder.path, sql: 'DELETE FROM sold');
    await app.timed.run(wrong);
    expect(wrong.error, contains('only statements that read'));
    expect(folder.listSync().where((f) => f.path.contains('Wrong')), isEmpty);
    await t.run('SELECT count(*) AS n FROM sold');

    // Kept with its page.
    final again = Timed.from(w.asPlace, export.json);
    expect(again.files, export.files);
    expect(again.next(), export.next());
    TimedPage.show(t.element(find.byType(WorkspaceView)), app).ignore();
    await t.pumpUntilSettled();
    await t.reach(find.byTooltip('Do not make it any more'));
    expect(app.timed.all, isEmpty);
    folder.deleteSync(recursive: true);
  });

  testWidgets('an alert when a value crosses a limit', (t) async {
    await start(t);
    final app = t.app;
    final w = app.scratch('Shop');
    await t.pump();
    await t.run('CREATE TABLE open_orders (id int PRIMARY KEY)');
    await t.enterText(
      find.byWidgetPredicate((x) => x is TextField && x.controller == w.sql),
      'DELETE FROM open_orders',
    );
    askWatch(t.element(find.byType(WorkspaceView)), app, w).ignore();
    // Only what reads is watched.
    await t.until('why not', () => find.textContaining('only statements that read').evaluate().isNotEmpty);
    await t.tap(find.text('Cancel'));
    await t.pump();
    await t.pump(const Duration(milliseconds: 400));

    await t.run('SELECT count(*) AS n FROM open_orders');
    askWatch(t.element(find.byType(WorkspaceView)), app, w).ignore();
    await t.until('what it gives', () => find.text('now 0').evaluate().isNotEmpty);
    await t.enterText(find.widgetWithText(TextField, 'Limit'), 'x');
    await t.pump();
    expect(find.text('It has to be a number.'), findsOneWidget);
    await t.enterText(find.widgetWithText(TextField, 'Limit'), '2');
    await t.pump();
    await t.tap(find.text('Watch it'));
    await t.pump();
    await t.pump(const Duration(milliseconds: 400));
    expect(app.watches.all.single.what, 'n is above 2');
    app.watches.remove(app.watches.all.single);

    // The same, asked more often than a person would.
    final x = Watch(
      w: w,
      name: 'Too many',
      sql: 'SELECT count(*) AS n FROM open_orders',
      column: 'n',
      limit: Limit.above,
      value: '2',
      every: const Duration(milliseconds: 100),
    );
    app.watches.add(x);
    await t.until('its first look', () => x.last == '0');
    expect(app.watches.ringing, isEmpty);
    await t.run('INSERT INTO open_orders VALUES (1), (2), (3)');
    await t.until('the bar', () => find.textContaining('Too many · n is above 2: 3').evaluate().isNotEmpty);
    await t.tap(find.text('Seen'));
    await t.pump(const Duration(milliseconds: 500));
    // Told once while it is so, and again when it is so anew.
    expect(app.watches.ringing, isEmpty);
    expect(x.since, isNotNull);
    await t.run('DELETE FROM open_orders');
    await t.until('it is over', () => x.since == null);
    await t.run('INSERT INTO open_orders VALUES (1), (2), (3)');
    await t.until('it rings again', () => x.rings);
    // What cannot be asked any more says so.
    app.watches.seen(x);
    await t.run('DROP TABLE open_orders');
    await t.until('that it cannot be', () => x.rings && x.error != null);
    await t.run('CREATE TABLE open_orders (id int PRIMARY KEY)');
    await t.until('it can again', () => x.error == null && x.last == '0');
    app.close(w);
    await t.pump();
    expect(app.watches.all, isEmpty);
  });

  testWidgets('an AI asked for a query, and why one failed', (t) async {
    await start(t);
    final app = t.app;
    final w = app.scratch('Shop');
    await t.pump();
    await t.run("CREATE TABLE customers (id int PRIMARY KEY, name text); ");
    await t.run("INSERT INTO customers VALUES (1, 'Somebody Real')");

    // A model of the test's own, that speaks the Messages API.
    final server = await HttpServer.bind(InternetAddress.loopbackIPv4, 0);
    addTearDown(() => server.close(force: true));
    final asked = <Map<String, dynamic>>[];
    final keys = <String?>[];
    var answer = 'refuse';
    Completer<void>? hold;
    var replies = <String>[];
    server.listen((q) async {
      final r = q.response;
      // Not Ollama.
      if (q.uri.path == '/api/version') {
        r.statusCode = 404;
        return r.close();
      }
      keys.add(q.headers.value('x-api-key'));
      if (q.uri.path == '/v1/models') {
        r.write(
          jsonEncode({
            'data': [
              {'id': 'small-model'},
              {'id': 'large-model'},
            ],
          }),
        );
        return r.close();
      }
      asked.add(jsonDecode(await utf8.decodeStream(q)) as Map<String, dynamic>);
      if (answer == 'refuse') {
        r.statusCode = 401;
        r.write(
          jsonEncode({
            'type': 'error',
            'error': {'type': 'authentication_error', 'message': 'no such key'},
          }),
        );
        return r.close();
      }
      void event(Map<String, Object?> e) => r.write('event: ${e['type']}\ndata: ${jsonEncode(e)}\n\n');
      r.bufferOutput = false;
      for (final part in (replies.isEmpty ? answer : replies.removeAt(0)).split('|')) {
        event({
          'type': 'content_block_delta',
          'index': 0,
          'delta': {'type': 'text_delta', 'text': part},
        });
      }
      await hold?.future;
      event({
        'type': 'message_delta',
        'delta': {'stop_reason': 'end_turn'},
      });
      event({'type': 'message_stop'});
      return r.close();
    });

    // Off: nothing of it is seen, and the menu leads to its settings.
    expect(find.byTooltip('Ask AI for a query'), findsNothing);
    askAi(t.element(find.byType(WorkspaceView)), app, w).ignore();
    await t.pump();
    await t.pump(const Duration(milliseconds: 400));
    expect(find.byType(AssistantSettings), findsOneWidget);
    await app.setAssistant(Assistant(on: true, address: 'http://127.0.0.1:${server.port}'));
    await t.pump();
    await t.enterText(find.widgetWithText(TextField, 'Key, if it wants one'), 'a-key');
    await t.reach(find.text('Keep and try'));
    await t.until('its models', () => find.text('It answers, with 2 models.').evaluate().isNotEmpty);
    expect(app.assistant.model, 'small-model');
    expect(keys.single, 'a-key');
    // A key is for the address it was given for.
    expect(await const Assistant(address: 'http://127.0.0.1:1').key(), isNull);
    Navigator.of(t.element(find.byType(AssistantSettings))).pop();
    await t.pump();
    await t.pump(const Duration(milliseconds: 400));

    await t.tap(find.byTooltip('Ask AI for a query'));
    await t.pump();
    await t.pump(const Duration(milliseconds: 400));
    final field = find.widgetWithText(TextField, 'What do you want to know?');
    await t.enterText(field, 'Hány vevő van?');
    await t.pump();
    await t.reach(find.text('Ask'));
    await t.until('why not', () => find.textContaining('no such key').evaluate().isNotEmpty);
    // It is there to be asked again.
    expect(find.text('Hány vevő van?'), findsOneWidget);
    answer = 'Ennyi:\n```sql\nSELECT count(*)| AS n\nFROM customers\n```\nMindenkit számol.';
    hold = Completer();
    await t.reach(find.text('Ask'));
    await t.until('the first of it', () => find.text('Ennyi:').evaluate().isNotEmpty);
    hold.complete();
    await t.until('all of it', () => find.text('Mindenkit számol.').evaluate().isNotEmpty);
    // The tables, and no row of them; and no field that others may not know.
    final sent = jsonEncode(asked.last);
    expect(sent, contains('customers'));
    expect(sent, contains('Hány vevő van?'));
    expect(sent, contains("INSERT INTO customers VALUES (0, '…')"));
    expect(sent, isNot(contains('Somebody Real')), reason: sent);
    expect(asked.last.keys, isNot(contains('fallbacks')));
    await t.reach(find.text('Put it in the editor'));
    expect(w.sql.text, endsWith('SELECT count(*) AS n\nFROM customers'));
    w.executeEditor();
    await t.until('its rows', () => w.phase == 'done' && w.hasResult);

    // Refused by the database, which is told of once; and what comes then.
    final before = asked.length;
    replies = ['```sql\nSELECT nme FROM customers\n```', '```sql\nSELECT name FROM customers\n```'];
    await t.tap(find.byTooltip('Ask AI for a query'));
    await t.pump();
    await t.pump(const Duration(milliseconds: 400));
    await t.enterText(find.widgetWithText(TextField, 'What do you want to know?'), 'Their names?');
    await t.pump();
    await t.reach(find.text('Ask'));
    final form = t.state<AssistantFormState>(find.byType(AssistantForm));
    await t.until(
      'the second',
      () => find.textContaining('The database understands it').evaluate().isNotEmpty,
      told: () => '${form.verdicts}, ${form.said}, ${form.busy}',
    );
    expect(asked.length, before + 2);
    expect('${(asked.last['messages'] as List).last}', contains('The database does not take that statement'));
    expect(find.textContaining('the AI is told why'), findsOneWidget);
    // Told of once, not for ever.
    replies = ['```sql\nSELECT nme FROM customers\n```', '```sql\nSELECT nam FROM customers\n```', 'never'];
    await t.enterText(find.widgetWithText(TextField, 'What should be different?'), 'Again.');
    await t.pump();
    await t.reach(find.text('Ask'));
    await t.until(
      'that it is wrong',
      () => find.textContaining('The database does not take it: ').evaluate().isNotEmpty,
    );
    expect(replies, ['never']);
    replies = [];
    await t.tap(find.text('Close').last);
    await t.pump();
    await t.pump(const Duration(milliseconds: 400));

    // In a notebook: the question over its statement, run and drawn.
    NotebookPage.show(t.element(find.byType(WorkspaceView)), app, w).ignore();
    await t.pump();
    await t.pump(const Duration(milliseconds: 400));
    final page = t.state<NotebookPageState>(find.byType(NotebookPage));
    page.cells[1].text.clear();
    replies = ['```sql\nSELECT name, id FROM customers UNION ALL SELECT name, 7 FROM customers\n```'];
    await t.reach(find.text('Ask AI…'));
    await t.pump(const Duration(milliseconds: 400));
    await t.enterText(find.widgetWithText(TextField, 'What do you want to know?'), 'Who has which number?');
    await t.pump();
    await t.reach(find.text('Ask'));
    await t.until('its answer', () => find.textContaining('The database understands it').evaluate().isNotEmpty);
    await t.reach(find.text('Put it in the notebook'));
    await t.until('its rows', () => page.cells.last.answer != null);
    expect(page.cells.map((c) => c.text.text).toList().sublist(1), [
      '## Who has which number?',
      'SELECT name, id FROM customers UNION ALL SELECT name, 7 FROM customers',
    ]);
    page.cells.last.text.text = 'SELECT nme FROM customers';
    await page.run(page.cells.last);
    expect(page.cells.last.error, contains('nme'));
    replies = ['```sql\nSELECT 5 AS five\n```'];
    await t.pump();
    // The cell's own menu, not the page's.
    await t.reach(
      find
          .descendant(
            of: find.byType(ReorderableListView).evaluate().isEmpty
                ? find.byType(ListView)
                : find.byType(ReorderableListView),
            matching: find.byTooltip('More'),
          )
          .last,
    );
    await t.tap(find.text('Ask AI why').last);
    await t.pump();
    await t.pump(const Duration(milliseconds: 400));
    await t.reach(find.text('Ask'));
    await t.until('its answer', () => find.textContaining('The database understands it').evaluate().isNotEmpty);
    await t.reach(find.text('Put it in its place'));
    await t.until('its row', () => page.cells.last.answer?.columns.single.name == 'five');
    app.guards.clear();
    Navigator.of(t.element(find.byType(NotebookPage))).pop();
    await t.pump();
    await t.pump(const Duration(milliseconds: 400));

    // Why one failed, and stopped in the middle.
    await t.run('SELECT nme FROM customers', phase: 'failed');
    await t.pump();
    hold = Completer();
    await t.tap(find.text('Ask AI why'));
    await t.pump();
    await t.pump(const Duration(milliseconds: 400));
    await t.reach(find.text('Ask'));
    await t.until('the first of it', () => find.text('Ennyi:').evaluate().isNotEmpty);
    expect('${(asked.last['messages'] as List).single}', contains('SELECT nme FROM customers'));
    await t.reach(find.text('Stop').last);
    expect(find.text('Stopped.'), findsOneWidget);
    hold.complete();
    await t.tap(find.text('Cancel').last);
    await t.pump();
    await t.pump(const Duration(milliseconds: 400));
    await app.setAssistant(const Assistant());
  });

  testWidgets('an AI on this computer found by itself', (t) async {
    await start(t);
    final app = t.app;
    // Free and here is what it is set to; and off.
    expect(app.assistant.on, isFalse);
    expect(app.assistant.address, nearby);
    final before = Assistant.ports;
    addTearDown(() => Assistant.ports = before);
    final asked = <String>[];
    final server = await HttpServer.bind(InternetAddress.loopbackIPv4, 0);
    addTearDown(() => server.close(force: true));
    server.listen((q) {
      asked.add(q.uri.path);
      q.response.write('{"data": [{"id": "large:cloud"}, {"id": "a-local-model"}]}');
      q.response.close();
    });
    final none = await ServerSocket.bind(InternetAddress.loopbackIPv4, 0);
    final closed = none.port;
    await none.close();
    Assistant.ports = [closed];
    SettingsPage.show(t.element(find.byType(Scaffold).first), app, at: 'AI in the editor').ignore();
    await t.pump();
    await t.pump(const Duration(milliseconds: 400));
    expect(asked, isEmpty);
    await t.reach(find.text('Ask an AI from the editor'));
    await t.until('that there is none', () => find.textContaining('No model answers').evaluate().isNotEmpty);
    Assistant.ports = [closed, server.port];
    await t.reach(find.text('Look again'));
    await t.until('it', () => app.assistant.model == 'a-local-model');
    await t.until('that it answers', () => find.text('It answers, with 1 models.').evaluate().isNotEmpty);
    expect(app.assistant.address, 'http://localhost:${server.port}');
    // Its models, and whether it is Ollama: nothing else.
    expect(asked.toSet(), {'/v1/models', '/api/version'});
    Navigator.of(t.element(find.byType(AssistantSettings))).pop();
    await t.pump();
    await t.pump(const Duration(milliseconds: 400));
    await app.setAssistant(const Assistant());
  });

  testWidgets('a model downloaded through Ollama, and asked in its way', (t) async {
    await start(t);
    final app = t.app;
    final real = const String.fromEnvironment('OLLAMA');
    final had = <String>[];
    final chats = <Map<String, dynamic>>[];
    var gone = false;
    var go = Completer<void>();
    final server = await HttpServer.bind(InternetAddress.loopbackIPv4, 0);
    addTearDown(() => server.close(force: true));
    server.listen((q) async {
      final r = q.response..bufferOutput = false;
      final body = await utf8.decodeStream(q);
      void line(Map<String, Object?> j) => r.write('${jsonEncode(j)}\n');
      switch (q.uri.path) {
        case '/api/version':
          line({'version': '0.40.26'});
        case '/v1/models':
          line({
            'data': [
              for (final m in had) {'id': m},
            ],
          });
        case '/api/pull':
          final name = (jsonDecode(body) as Map)['model'] as String;
          line({'status': 'pulling manifest'});
          if (!name.startsWith('qwen')) {
            line({'error': 'pull model manifest: file does not exist'});
            break;
          }
          line({'status': 'pulling 1', 'digest': 'sha256:1', 'total': 900000000});
          line({'status': 'pulling 1', 'digest': 'sha256:1', 'total': 900000000, 'completed': 300000000});
          line({'status': 'pulling 2', 'digest': 'sha256:2', 'total': 100000000, 'completed': 100000000});
          r.done.then((_) {}, onError: (_) {}).ignore();
          await go.future;
          try {
            line({'status': 'pulling 1', 'digest': 'sha256:1', 'total': 900000000, 'completed': 900000000});
            line({'status': 'verifying sha256 digest'});
            line({'status': 'success'});
            had.add(name);
          } on Object {
            gone = true;
          }
        case '/api/chat':
          chats.add(jsonDecode(body) as Map<String, dynamic>);
          line({
            'message': {'role': 'assistant', 'content': 'Ennyi: '},
            'done': false,
          });
          line({
            'message': {'role': 'assistant', 'content': '42.'},
            'done': false,
          });
          line({
            'message': {'role': 'assistant', 'content': ''},
            'done': true,
            'done_reason': 'stop',
          });
        default:
          r.statusCode = 404;
      }
      try {
        await r.close();
      } on Object {
        gone = true;
      }
    });
    final before = Assistant.ports;
    addTearDown(() => Assistant.ports = before);
    Assistant.ports = [server.port];

    // Ollama is there without a model: one can be got.
    SettingsPage.show(t.element(find.byType(Scaffold).first), app, at: 'AI in the editor').ignore();
    await t.pump();
    await t.pump(const Duration(milliseconds: 400));
    await t.reach(find.text('Ask an AI from the editor'));
    await t.until('what there is', () => find.text('Download a model').evaluate().isNotEmpty);
    await t.until('which suits', () => find.textContaining('suits this computer best').evaluate().length == 1);
    // No such model.
    await t.enterText(find.widgetWithText(TextField, 'Another, by its name'), 'nonsense');
    await t.pump();
    await t.reach(find.byTooltip('Download'));
    await t.until('that there is none', () => find.textContaining('file does not exist').evaluate().isNotEmpty);
    // Stopped on its way, and begun again.
    await t.reach(find.byTooltip('Download qwen2.5-coder:7b'));
    await t.until('how far', () => find.text('qwen2.5-coder:7b: 400 MB of 1.0 GB').evaluate().isNotEmpty);
    await t.reach(find.text('Stop').last);
    expect(app.pull.busy, isFalse);
    expect(app.assistant.model, isEmpty);
    go.complete();
    go = Completer();
    await t.reach(find.byTooltip('Download qwen2.5-coder:7b'));
    await t.until('how far', () => find.text('qwen2.5-coder:7b: 400 MB of 1.0 GB').evaluate().isNotEmpty);
    // It goes on while the settings are closed.
    Navigator.of(t.element(find.byType(AssistantSettings))).pop();
    await t.pump();
    await t.pump(const Duration(milliseconds: 400));
    go.complete();
    await t.until('it to come', () => app.assistant.model == 'qwen2.5-coder:7b');
    expect(app.pull.busy, isFalse);
    expect(gone || had.isNotEmpty, isTrue);

    // Asked in Ollama's way: all of a long text, or an error.
    final short = await app.assistant.ask('Tables', [
      {'role': 'user', 'content': 'How many?'},
    ]).join();
    expect(short, 'Ennyi: 42.');
    expect(chats.last['truncate'], isFalse);
    expect(chats.last['options'], {'num_ctx': 8192});
    expect((chats.last['messages'] as List).first, {'role': 'system', 'content': 'Tables'});
    await app.assistant.ask('t' * 60000, [
      {'role': 'user', 'content': 'How many?'},
    ]).join();
    expect(chats.last['options'], {'num_ctx': 32768});

    if (real.isNotEmpty) {
      const small = 'qwen2.5-coder:0.5b';
      final it = Assistant(on: true, address: real, model: small);
      final steps = await it.pull(small).toList();
      expect(steps.last.$1, steps.last.$2);
      final said = await it.ask('The secret word is PELICAN.\n${'table t (id integer)\n' * 1500}', [
        {'role': 'user', 'content': 'What is the secret word?'},
      ]).join();
      expect(said, contains('PELICAN'));
      await expectLater(it.pull('no-such-model-xyz').toList(), throwsA(isA<CoreError>()));
    }
    await app.setAssistant(const Assistant());
  });

  test('which model suits a computer', () async {
    const gib = 1 << 30;
    expect(suited(null), isNull);
    expect(suited(2 * gib)?.name, offered.first.name);
    expect(suited(16 * gib)?.name, 'qwen2.5-coder:7b');
    expect(suited(64 * gib)?.name, offered.last.name);
    if (!Platform.isAndroid && !Platform.isIOS) expect(await memoryHere(), greaterThan(gib));
  });

  test('an answer in its parts, and keys only over https', () async {
    expect(partsOf('a\n```sql\nSELECT 1\n```\nb'), [
      (sql: false, text: 'a'),
      (sql: true, text: 'SELECT 1'),
      (sql: false, text: 'b'),
    ]);
    // Still coming.
    expect(partsOf('a\n```sql\nSELECT').last, (sql: true, text: 'SELECT'));
    const far = Assistant(on: true, address: 'http://example.invalid');
    await far.setKey('k');
    await expectLater(far.models(), throwsA(isA<CoreError>().having((e) => e.message, 'why', contains('https'))));
    await far.setKey('');
    expect(const Assistant(address: 'nonsense').wrong, isNotNull);
  });

  test('a notebook as a file', () {
    const file = '''
# Orders

What **sells**:

```python
```sql
not ours
```

```sql chart={"kind":"bars","along":0,"values":[1],"split":null,"together":"sum"}
SELECT city, count(*) AS n
FROM customers GROUP BY city
```

And then

```sql
SELECT 1
```
''';
    final cells = cellsOf(file, null);
    expect([for (final c in cells) c.sql], [false, true, false, true]);
    expect(cells[0].text.text, contains('not ours'));
    expect(cells[1].plan!.kind, ChartKind.bars);
    expect(cells[1].text.text, endsWith('GROUP BY city'));
    expect(notebookText(cells), file);
    // What a hand wrote wrong is still read.
    expect(cellsOf('```sql chart={nonsense\nSELECT 1\n```', null).single.plan, isNull);
    // Backticks in a statement do not end it.
    final odd = [Cell(null, sql: true, text: 'SELECT `a`\n```\n, 1')];
    expect(cellsOf(notebookText(odd), null).single.text.text, odd.single.text.text);
  });

  testWidgets('a notebook run, drawn, saved and opened again', (t) async {
    await start(t);
    final app = t.app;
    final w = app.scratch('Shop');
    await t.pump();
    await t.run('CREATE TABLE customers (id int PRIMARY KEY, city text, email text)');
    await t.run(
      "INSERT INTO customers VALUES (1, 'Pécs', 'a@example.com'), (2, 'Pécs', 'b@example.com'), (3, 'Győr', '<b>')",
    );
    NotebookPage.show(t.element(find.byType(WorkspaceView)), app, w).ignore();
    await t.pump();
    await t.pump(const Duration(milliseconds: 400));
    final page = t.state<NotebookPageState>(find.byType(NotebookPage));
    expect(page.edited, isFalse);
    page.cells[1].text.text = 'SELECT city, count(*) AS n FROM customers GROUP BY city ORDER BY city';
    await t.pump();
    await t.reach(find.text('Add a statement'));
    page.cells[2].text.text = 'SELECT id, email FROM customers ORDER BY id';
    await t.reach(find.text('Run all'));
    await t.until('both', () => page.cells.where((c) => c.sql).every((c) => c.answer != null));
    expect(page.cells[1].answer!.rows, [
      ['Győr', '1'],
      ['Pécs', '2'],
    ]);
    await t.reach(find.byTooltip('Show it as a chart').first);
    expect(find.byType(Chart), findsOneWidget);
    expect(page.edited, isTrue);

    // What is about people is hidden on the page, and in what is saved of it.
    await app.setVeil(true);
    page.run(page.cells[2]).ignore();
    await t.until('it again', () => !page.cells[2].busy);
    final html = notebookHtml('Shop', page.cells);
    expect(html, contains('<svg'));
    expect(html, isNot(contains('example.com')));
    await app.setVeil(false);
    final open = notebookHtml('Shop <1>', page.cells);
    expect(open, contains('a@example.com'));
    expect(open, contains('&lt;b&gt;'));
    expect(open, contains('Shop &lt;1&gt;'));

    // Nothing is changed from here.
    page.cells[2].text.text = 'DELETE FROM customers';
    await page.run(page.cells[2]);
    // Said under the cell, which a small window may not show.
    expect(page.cells[2].error, contains('only statements that read'));
    page.cells[2].text.text = 'SELECT 1 AS one';

    final path = '${Directory.systemTemp.createTempSync('wb-nb').path}/shop.md';
    expect(await page.saveAt(path), isTrue);
    await t.pump();
    expect(page.edited, isFalse);
    expect(File(path).readAsStringSync(), isNot(contains('Pécs')));
    Navigator.of(t.element(find.byType(NotebookPage))).pop();
    await t.pump();
    await t.pump(const Duration(milliseconds: 400));
    NotebookPage.show(t.element(find.byType(WorkspaceView)), app, w, path: path).ignore();
    await t.pump();
    await t.pump(const Duration(milliseconds: 400));
    final again = t.state<NotebookPageState>(find.byType(NotebookPage));
    await t.until('its cells', () => again.cells.length == 3);
    await t.reach(find.text('Run all'));
    await t.until('its chart', () => find.byType(Chart).evaluate().isNotEmpty);
    await t.until('all of it', () => find.text('Run all').evaluate().isNotEmpty);
    Navigator.of(t.element(find.byType(NotebookPage))).pop();
    await t.pump();
    await t.pump(const Duration(milliseconds: 400));
  });

  test('how many of the nearest were found', () {
    expect(recall([1, 2, 3], [1, 2, 3]), 1);
    expect(recall([1, 2, 3], [1, 3, 4]), closeTo(2 / 3, 1e-9));
    // As far as each other: either is right.
    expect(recall([1, 2, 2], [1, 2, 2.0000000001]), 1);
    // Fewer than were asked for are not made up for.
    expect(recall([1, 2, 3, 4], [1, 2]), 0.5);
    expect(recall([], []), 1);
  });

  testWidgets('rows alike, and what an index finds of them', (t) async {
    await start(t);
    final app = t.app;
    final w = app.scratch('Vectors');
    await t.pump();
    await t.run('CREATE TABLE things (id int PRIMARY KEY, title text, v vector(4))');
    // On a circle: the nearest of one are its neighbours.
    await t.run(
      "INSERT INTO things SELECT g, 'thing ' || g, ('[' || cos(g / 5000.0) || ',' || sin(g / 5000.0) || ',0,0]')::vector FROM generate_series(1, 14000) g",
    );
    await t.until('its vectors', () => w.hasVectors);
    SimilarPage.show(t.element(find.byType(WorkspaceView)), app, w).ignore();
    await t.pump();
    await t.pump(const Duration(milliseconds: 400));
    final page = t.state<SimilarPageState>(find.byType(SimilarPage));
    await t.until('a row to begin with', () => page.of.text.isNotEmpty);
    page.of.text = '300';
    await page.find();
    await t.pump();
    expect(page.error, isNull);
    expect(page.index, '');
    expect(page.found, 1);
    expect({for (final r in page.answer!.rows.take(4)) r.first}, {'299', '301', '298', '302'});
    expect(find.text('thing 299'), findsOneWidget);

    // With an index, it is told which, and how well it does.
    final conn = await Core.slow({'op': 'beside', 'conn': w.conn, 'temp': Directory.systemTemp.path}) as int;
    await Core.slow({'op': 'ask', 'conn': conn, 'sql': page.search.index});
    await Core.slow({'op': 'ask', 'conn': conn, 'sql': 'ANALYZE things'});
    Core.disconnect(conn);
    await page.find();
    await t.pump();
    expect(page.index, isNotEmpty);
    expect(page.found, greaterThan(0.8));
    await page.measure();
    await t.pump();
    expect(page.error, isNull);
    expect([for (final r in page.reached) r.ef], [10, 20, 40, 80, 160, 320, null]);
    expect(page.reached[5].found, greaterThan(0.95));

    // What is typed is a value, never a part of the statement.
    page.of.text = "1' OR '1'='1";
    await page.find();
    await t.pump();
    expect(page.error, isNotNull);
    page.by = 'vector';
    page.of.text = "[1,0,0,0]' --";
    await page.find();
    await t.pump();
    expect(page.error, contains('A vector looks like'));
    Navigator.of(t.element(find.byType(SimilarPage))).pop();
    await t.pump();
    await t.pump(const Duration(milliseconds: 400));
  });

  // What it downloads is put in place by Rust's own tests: a build of a
  // developer is never replaced.
  testWidgets('servers on this computer, and going between their databases', skip: newer == 0, (t) async {
    ServersHere.ports = '$newer';
    addTearDown(() => ServersHere.ports = null);
    await start(t);
    final found = find.text('nucleus $newer');
    await t.until('the server here', () => found.evaluate().isNotEmpty);
    await t.reach(found);
    expect(find.byType(ConnectionForm), findsOneWidget);
    expect(find.widgetWithText(TextField, '$newer'), findsOneWidget);
    Navigator.of(t.element(find.byType(ConnectionForm))).pop();
    await t.pumpUntilSettled();

    final target = await both.last.$3();
    final app = t.app;
    final (:id, warning: _) = await app.save(name: 'Here', favourite: false, target: target, password: null);
    addTearDown(() => app.forget(app.saved.firstWhere((c) => c.id == id)));
    await t.until('it is known', () => found.evaluate().isEmpty);
    expect(find.byTooltip('The server’s databases'), findsOneWidget);

    app.connect('Here', target: target);
    await t.until('it', () => t.workspace.linkState == 'ready');
    await t.run('DROP DATABASE IF EXISTS wbd_beside');
    await t.run('CREATE DATABASE wbd_beside');
    final first = t.workspace;
    final field = find.descendant(of: find.byType(DatabaseSwitch), matching: find.text('nucleus'));
    await t.until('the database', () => field.evaluate().isNotEmpty);
    await t.tap(field);
    await t.until('the others', () => find.text('wbd_beside').evaluate().isNotEmpty);
    await t.pumpUntilSettled();
    await t.tap(find.text('wbd_beside'));
    await t.until('a page in it', () => t.workspace != first && t.workspace.linkState == 'ready');
    await t.pumpUntilSettled();
    expect(t.workspace.openedDatabase, 'wbd_beside');
    expect(find.descendant(of: find.byType(DatabaseSwitch), matching: find.text('wbd_beside')), findsOneWidget);

    await t.tap(find.descendant(of: find.byType(DatabaseSwitch), matching: find.byTooltip('The server’s databases')));
    await t.until('the list', () => find.textContaining('this one').evaluate().isNotEmpty);
    expect(find.byType(DatabasesView), findsOneWidget);
    Navigator.of(t.element(find.byType(ServerPage))).pop();
    await t.pumpUntilSettled();
    app.close(t.workspace);
    app.show(first);
    await t.pumpUntilSettled();
    await t.run('DROP DATABASE wbd_beside');
  });

  testWidgets('a newer version is told of, once it is known for ours', (t) async {
    // Signed with a key made for this test and thrown away.
    const text =
        '{"version": "99.0.0", "files": {"macos-aarch64": {"name": "nucleus-workbench-99.0.0-test.tar.gz", "size": 14, "sha256": "6bbf954ab0045bc546f16a6db16c95afef820dccd807348411ea924dabb972e9"}, "macos-x86_64": {"name": "nucleus-workbench-99.0.0-test.tar.gz", "size": 14, "sha256": "6bbf954ab0045bc546f16a6db16c95afef820dccd807348411ea924dabb972e9"}, "linux-x86_64": {"name": "nucleus-workbench-99.0.0-test.tar.gz", "size": 14, "sha256": "6bbf954ab0045bc546f16a6db16c95afef820dccd807348411ea924dabb972e9"}, "linux-aarch64": {"name": "nucleus-workbench-99.0.0-test.tar.gz", "size": 14, "sha256": "6bbf954ab0045bc546f16a6db16c95afef820dccd807348411ea924dabb972e9"}, "windows-x86_64": {"name": "nucleus-workbench-99.0.0-test.tar.gz", "size": 14, "sha256": "6bbf954ab0045bc546f16a6db16c95afef820dccd807348411ea924dabb972e9"}}}';
    const signature =
        '9117e00717a9ecbf1a990f21de032128995434b321bbf5b5f598ed2c77161b6228c9282b47a416cb6b7fff9b7e2ce9c0e3af20073879d83ed71c4574b9e9b707';
    var news = jsonEncode({'text': text, 'signature': signature});
    final server = await HttpServer.bind(InternetAddress.loopbackIPv4, 0);
    final asked = <String>[];
    server.listen((r) {
      asked.add(r.uri.path);
      if (r.uri.path.endsWith('/latest/update.json')) {
        r.response.write(news);
      } else {
        r.response.statusCode = 403;
      }
      r.response.close().ignore();
    });
    final here = Channel(
      name: 'here',
      server: 'http://127.0.0.1:${server.port}',
      key: 'dafafdf712a2d614b999d48121be935db85aca3c3f60a2d6a266e7bdc9ae2885',
      page: 'http://127.0.0.1:${server.port}/{0}',
    );
    Updates.instead = here;
    addTearDown(() async {
      Updates.instead = null;
      await server.close(force: true);
    });
    await t.pumpWidget(const WorkbenchApp());
    await t.pumpUntilSettled();
    final u = t.app.updates;

    // Something of it was changed on the way.
    final good = news;
    news = jsonEncode({'text': text.replaceFirst('99.0.0', '99.0.1'), 'signature': signature});
    expect(await t.runAsync(u.look), isFalse);
    expect(u.error, contains('signature'));
    expect(u.version, isNull);

    news = good;
    expect(await t.runAsync(u.look), isTrue);
    await t.pumpUntilSettled();
    expect(find.text('Version 99.0.0 is out.'), findsOneWidget);
    // By hand here, so it is not a button that would fail.
    expect(u.byHand, isNotNull);
    expect(find.text('Download'), findsOneWidget);

    // The server refuses the package: told, and it can be tried again.
    await t.runAsync(u.fetch);
    await t.pumpUntilSettled();
    expect(asked.last, '/releases/v99.0.0/nucleus-workbench-99.0.0-test.tar.gz');
    expect(find.textContaining('The server answered 403'), findsOneWidget);
    expect(u.step, UpdateStep.offered);

    await t.tap(find.byTooltip('Not now'));
    await t.pumpUntilSettled();
    expect(find.textContaining('99.0.0'), findsNothing);
    expect((Core.ask({'op': 'setting', 'name': 'updates'}) as Map)['passed'], '99.0.0');

    // Another edition in this one's place: only by its own key, and put off
    // it is forgotten.
    Channel edition(String? key) => Channel(name: 'Other', server: '${here.server}/other', key: key, page: here.page);
    Future<String?> change(String? key) => t.runAsync<String?>(() async {
      try {
        await u.change(edition(key));
        return null;
      } on CoreError catch (e) {
        return e.message;
      }
    });
    // Signed by a stranger, as to the workbench's key.
    expect(await change(null), contains('signature'));
    expect((u.changes, u.version, u.step), (false, null, UpdateStep.none));
    expect(await change(here.key), isNull);
    expect(asked.last, '/other/latest/update.json');
    await t.pumpUntilSettled();
    expect(find.text('Other 99.0.0 can take the place of this one.'), findsOneWidget);
    await t.runAsync(u.fetch);
    expect(asked.last, '/other/releases/v99.0.0/nucleus-workbench-99.0.0-test.tar.gz');
    await t.pumpUntilSettled();
    await t.tap(find.byTooltip('Not now'));
    await t.pumpUntilSettled();
    expect((u.changes, u.version, u.step), (false, null, UpdateStep.none));
    expect(await t.runAsync(u.look), isTrue);
    expect(asked.last, '/latest/update.json');

    // It is still told of where one looks for it.
    SettingsPage.show(t.element(find.byType(Home)), t.app, at: 'About').ignore();
    await t.pumpUntilSettled();
    expect(find.textContaining('nucleus workbench 0.'), findsOneWidget);
    expect(find.textContaining('Version 99.0.0'), findsOneWidget);
  });
}
