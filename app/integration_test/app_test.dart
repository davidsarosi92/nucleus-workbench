// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

// The whole app over the real core: a connection, a schema, suggestions, a
// large result scrolled while it arrives, an error, a stop.

import 'package:flutter/scheduler.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:integration_test/integration_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:workbench/grid.dart';
import 'package:workbench/main.dart';
import 'package:workbench/status_bar.dart';

const rows = int.fromEnvironment('ROWS', defaultValue: 1000000);

void main() {
  IntegrationTestWidgetsFlutterBinding.ensureInitialized();

  testWidgets('a session', (t) async {
    t.testTextInput.register(); // on its own only in debug builds
    await t.pumpWidget(const WorkbenchApp());
    await t.tap(find.text('Open a scratch database in memory'));
    await t.pump();
    final home = t.state<HomeState>(find.byType(Home));
    final w = home.workspace;
    Future<void> until(String what, bool Function() f) async {
      final from = DateTime.now();
      while (!f()) {
        if (DateTime.now().difference(from).inSeconds > 50) fail('never: $what (${StatusBar.describe(w)})');
        await t.pump(const Duration(milliseconds: 20));
      }
    }

    Future<void> run(String sql) async {
      home.sql.value = TextEditingValue(
        text: sql,
        selection: TextSelection.collapsed(offset: sql.length),
      );
      home.run();
      await until('the end of $sql', () => !w.running);
    }

    await until('the connection', () => w.linkState == 'ready' && w.tables.isEmpty);
    await run('CREATE TABLE customers (id int PRIMARY KEY, name text)');
    await run('CREATE TABLE orders (id int PRIMARY KEY, customer_id int REFERENCES customers(id))');
    await until('the tables', () => w.tables.length == 2);

    // A join offered whole, from the foreign key.
    if (find.text('Query').evaluate().isNotEmpty) await t.tap(find.text('Query'));
    await t.pump();
    await t.enterText(find.byType(TextField), 'SELECT * FROM customers c JOIN ');
    await t.pump();
    final join = find.text('orders ON orders.customer_id = c.id');
    expect(join, findsOneWidget);
    await t.tap(join);
    await t.pump();
    expect(home.sql.text, endsWith('JOIN orders ON orders.customer_id = c.id'));

    await run('SELECT * FROM nowhere');
    await t.pump();
    expect(find.textContaining('SQLSTATE 42P01'), findsOneWidget);

    // Frames while the rows arrive and the grid is thrown about.
    final frames = <FrameTiming>[];
    void keep(List<FrameTiming> f) => frames.addAll(f);
    const sql =
        "SELECT i AS id, 'Customer ' || i::text AS name, i % 97 AS region, i * 1.5::float8 AS total, "
        "TIMESTAMP '2024-01-01' + i * INTERVAL '1 second' AS placed, i % 3 = 0 AS paid "
        'FROM generate_series(1, $rows) AS g(i)';
    home.sql.value = const TextEditingValue(text: sql, selection: TextSelection.collapsed(offset: 5));
    home.run();
    await until('rows', () => w.rows > 100000);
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

    position.jumpTo(position.maxScrollExtent);
    await t.pump(const Duration(milliseconds: 100));

    // Stopped in the middle, and usable after.
    home.sql.value = const TextEditingValue(
      text: 'SELECT * FROM generate_series(1, 1000000000)',
      selection: TextSelection.collapsed(offset: 5),
    );
    home.run();
    await until('rows', () => w.phase == 'receiving');
    await t.pump();
    await t.tap(find.text('Stop'));
    await until('the stop', () => w.phase == 'cancelled');
    await run('SELECT 1 AS one');
    expect(w.phase, 'done');
    w.disconnect();
    await t.pump();
    expect(find.text('Connect to nucleus'), findsOneWidget);
  });
}
