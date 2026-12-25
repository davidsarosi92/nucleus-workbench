// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

// The whole app over the real core.

import 'dart:async';
import 'dart:io';

import 'package:flutter/scheduler.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:integration_test/integration_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:workbench/connections.dart';
import 'package:workbench/core.dart';
import 'package:workbench/export.dart';
import 'package:workbench/status_bar.dart';
import 'package:workbench/grid.dart';
import 'package:workbench/main.dart';
import 'package:workbench/model.dart';

import 'support.dart';

const rows = int.fromEnvironment('ROWS', defaultValue: 1000000);

void main() {
  IntegrationTestWidgetsFlutterBinding.ensureInitialized();
  useOwnFolder();

  testWidgets('a session: schema, suggestions, a large result, an error, a stop', (t) async {
    t.testTextInput.register(); // on its own only in debug builds
    forgetPages();
    await t.pumpWidget(const WorkbenchApp());
    await t.tap(find.text('Scratch database'));
    await t.pump();
    final w = t.workspace;
    await t.until('the connection', () => w.linkState == 'ready');
    await t.run('CREATE TABLE customers (id int PRIMARY KEY, name text)');
    await t.run('CREATE TABLE orders (id int PRIMARY KEY, customer_id int REFERENCES customers(id))');
    await t.until('the tables', () => w.tables.length == 2);

    // A join offered whole, from the foreign key.
    t.part.show(1);
    await t.pump();
    final editor = find.byWidgetPredicate((x) => x is TextField && x.controller == w.sql);
    await t.enterText(editor, 'SELECT * FROM customers c JOIN ');
    await t.pump();
    final join = find.text('orders ON orders.customer_id = c.id');
    expect(join, findsOneWidget);
    await t.tap(join);
    await t.pump();
    expect(w.sql.text, endsWith('JOIN orders ON orders.customer_id = c.id'));

    await t.run('SELECT * FROM nowhere', phase: 'failed');
    expect(find.textContaining('SQLSTATE 42P01'), findsOneWidget);

    // Frames while the rows arrive and the grid is thrown about.
    final frames = <FrameTiming>[];
    void keep(List<FrameTiming> f) => frames.addAll(f);
    w.execute(
      "SELECT i AS id, 'Customer ' || i::text AS name, i % 97 AS region, i * 1.5::float8 AS total, "
      "TIMESTAMP '2024-01-01' + i * INTERVAL '1 second' AS placed, i % 3 = 0 AS paid "
      'FROM generate_series(1, $rows) AS g(i)',
    );
    await t.until('rows', () => w.rows > 100000);
    SchedulerBinding.instance.addTimingsCallback(keep);
    final position = t
        .state<ScrollableState>(find.descendant(of: find.byType(DataGrid), matching: find.byType(Scrollable)).first)
        .position;
    var i = 0;
    while (w.running || i < 240) {
      // Flings, and jumps across the whole result.
      position.jumpTo(
        i % 20 == 0
            ? position.maxScrollExtent * ((i * 7919 % 1000) / 1000)
            : (position.pixels + 900).clamp(0, position.maxScrollExtent),
      );
      await t.pump(const Duration(milliseconds: 8));
      i++;
    }
    await Future<void>.delayed(const Duration(seconds: 1)); // timings come in batches
    SchedulerBinding.instance.removeTimingsCallback(keep);
    expect(w.rows, rows);
    int at(double p, Duration Function(FrameTiming) f) {
      final v = frames.map((x) => f(x).inMicroseconds).toList()..sort();
      return v[((v.length - 1) * p).round()];
    }

    for (final (name, f) in [
      ('build', (FrameTiming x) => x.buildDuration),
      ('raster', (FrameTiming x) => x.rasterDuration),
    ]) {
      // ignore: avoid_print
      print('MEASURED $name of ${frames.length} frames, µs: p50 ${at(.5, f)} p99 ${at(.99, f)} max ${at(1, f)}');
    }

    // Its heads sort it: up, down, as it came.
    final grid = find.byType(DataGrid);
    String top() => Core.window(w.run!, 0, 1, const [0])!.text(0, 0);
    final head = t.getTopLeft(grid) + const Offset(110, 12);
    for (final (order, first) in [((0, false), '1'), ((0, true), '$rows'), (null, '1')]) {
      await t.tapAt(head);
      await t.until('the order $order', () => w.order == order && w.job == null);
      await t.pump();
      expect(top(), first);
    }

    final one = w.sort(1);
    expect(await w.sort(1), contains('not over'));
    expect(await one, isNull);

    // In the order shown to a file, as the settings say, and copied.
    final folder = Directory.systemTemp.createTempSync('wb-out');
    await t.app.setExport(ExportOptions({'folder': folder.path, 'separator': ';'}));
    await t.run("SELECT * FROM (VALUES (2, 'é;b'), (1, NULL)) AS v(n, s)");
    await w.sort(0);
    await t.pump();
    // On a phone it is in the page's menu.
    if (small(t.element(find.byType(DataGrid)))) {
      unawaited(quickExport(t.element(find.byType(DataGrid)), t.app, w, kind: 'csv'));
    } else {
      await t.tap(find.text('CSV'));
    }
    await t.until('the file', () => folder.listSync().any((f) => f.path.endsWith('.csv')));
    expect((folder.listSync().single as File).readAsStringSync(), 'n;s\n1;\n2;"é;b"\n');
    expect(await w.copyText(header: false), '1\t\n2\té;b\n');
    expect(w.job, isNull);
    folder.deleteSync(recursive: true);

    // Stopped in the middle, and usable after.
    w.execute('SELECT * FROM generate_series(1, 1000000000)');
    await t.until('rows', () => w.phase == 'receiving');
    await t.pump();
    await t.tap(find.text('Stop'));
    await t.until('the stop', () => w.phase == 'cancelled');
    await t.run('SELECT 1 AS one');

    // How it would run; measuring is for what only reads.
    w.sql.text = 'SELECT * FROM orders';
    expect(w.explain(measure: true), isNull);
    await t.until('the plan', () => !w.running);
    await t.pump();
    expect(find.textContaining('Scan on orders'), findsOneWidget);
    w.sql.text = 'DELETE FROM orders';
    expect(w.explain(measure: true), contains('only a SELECT'));
    await t.run('SELECT 1 AS one');

    // All of it is in the log, and a statement comes back from there.
    t.part.show(3);
    await t.pump();
    expect(t.app.log.first.sql, 'SELECT 1 AS one');
    expect(t.app.log.map((e) => e.outcome), containsAll(['connected', 'done', 'failed', 'cancelled']));
    w.sql.clear();
    await t.tap(find.text('SELECT 1 AS one').last);
    expect(w.sql.text, 'SELECT 1 AS one');
    t.app.close(w);
    await t.pump();
    expect(find.byType(WorkspaceView), findsNothing);
  });

  testWidgets('connections side by side, saved, named and favourite', (t) async {
    t.testTextInput.register();
    forgetPages();
    await t.pumpWidget(const WorkbenchApp());
    final app = t.app;
    await t.until('what is saved', () => app.trouble == null && app.log.isNotEmpty);
    for (final n in ['one', 'two']) {
      await app.save(name: n, favourite: n == 'two', target: {'driver': 'local', 'path': ':memory:'});
    }
    await t.pump();
    expect(app.saved.map((c) => c.name), ['two', 'one']);
    expect(find.text('Favourites'), findsOneWidget);
    await t.tap(find.descendant(of: find.byType(ConnectionsPage), matching: find.text('one')));
    await t.until('its page', () => app.open.length == 1);
    final one = t.workspace;
    app.show(null);
    await t.pump();
    await t.tap(find.descendant(of: find.byType(ConnectionsPage), matching: find.text('two')));
    await t.until('its page', () => app.open.length == 2);
    final two = t.workspace;
    expect(app.open, [one, two]);
    await t.until('both', () => one.linkState == 'ready' && two.linkState == 'ready');

    // Work on one does not hold up the other, nor its editor's text.
    one.sql.text = 'first';
    one.execute('SELECT * FROM generate_series(1, 1000000000)');
    await t.until('rows', () => one.phase == 'receiving');
    await t.run('SELECT 2 AS two');
    expect(one.running, isTrue);
    // The page behind shows that it works; the one at rest does not.
    await t.until('the sign of work', () => one.working);
    await t.pump();
    if (!small(t.element(find.byType(WorkspaceView)))) expect(find.byType(CircularProgressIndicator), findsOneWidget);
    expect(find.byType(LinearProgressIndicator), findsNothing);
    app.show(one);
    await t.pump();
    expect(find.byType(LinearProgressIndicator), findsOneWidget);
    app.show(two);
    await t.pump();
    expect(one.sql.text, 'first');
    app.close(one);
    await t.pump();
    expect(app.active, two);
    app.close(two);
    await t.pump();

    // In a low window the form's buttons are still in sight.
    t.view.physicalSize = Size(700, 420) * t.view.devicePixelRatio;
    addTearDown(t.view.reset);
    await t.pump();
    await t.tap(find.text('New connection'));
    await t.pumpAndSettle();
    expect(t.getBottomLeft(find.text('Save and connect')).dy, lessThan(420));
    expect(t.takeException(), isNull);
    await t.tap(find.text('Cancel'));
    await t.pumpAndSettle();
    t.view.reset();
    await t.pumpAndSettle();

    // The form: what is missing is said, and nothing is saved.
    await t.tap(find.text('New connection'));
    await t.pumpAndSettle();
    await t.enterText(find.widgetWithText(TextField, 'Port'), 'x');
    await t.tap(find.text('Save and connect'));
    await t.pump();
    expect(find.textContaining('1 to 65535'), findsOneWidget);
    await t.tap(find.text('Cancel'));
    await t.pumpAndSettle();
    expect(app.saved.length, 2);

    // By its name where it has one, else by its address.
    final target = {'driver': 'nucleus', 'host': 'h', 'port': 1, 'user': 'u', 'database': 'd'};
    expect(app.nameOf(target), 'u@h:1');
    await app.save(name: 'Named', favourite: false, target: target);
    expect(app.nameOf({...target, 'password': 'p'}), 'Named');
    expect(app.nameOf({...target, 'database': 'other'}), 'u@h:1');

    // A server that is not there: said, and tried again when asked.
    final gone = app.connect('gone', target: {'driver': 'nucleus', 'host': '127.0.0.1', 'port': 1, 'user': 'u'});
    await t.until('the failure', () => gone.linkState == 'lost');
    await t.pump();
    expect(find.text('Reconnect'), findsOneWidget);
    expect(app.log.first.outcome, 'lost');
    app.close(gone);
    await t.pump();
  });
}
