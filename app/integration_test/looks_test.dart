// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

// Pictures of the app at a desktop's and a phone's size, written to SHOTS;
// a layout that overflows fails here on its own.

import 'dart:async';
import 'dart:io';
import 'dart:ui' as ui;

import 'package:flutter/rendering.dart';
import 'package:flutter/gestures.dart' show PointerDeviceKind;
import 'package:flutter_test/flutter_test.dart';
import 'package:integration_test/integration_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:workbench/agents.dart';
import 'package:workbench/alike.dart';
import 'package:workbench/assistant.dart';
import 'package:workbench/cells.dart';
import 'package:workbench/compare.dart';
import 'package:workbench/connections.dart';
import 'package:workbench/core.dart';
import 'package:workbench/costs.dart';
import 'package:workbench/dashboard.dart';
import 'package:workbench/databases.dart';
import 'package:workbench/design.dart';
import 'package:workbench/diagram.dart';
import 'package:workbench/dictionary.dart';
import 'package:workbench/editing.dart';
import 'package:workbench/edits.dart';
import 'package:workbench/export.dart';
import 'package:workbench/files.dart';
import 'package:workbench/finding.dart';
import 'package:workbench/grid.dart';
import 'package:workbench/main.dart';
import 'package:workbench/migrate.dart';
import 'package:workbench/model.dart';
import 'package:workbench/notebook.dart';
import 'package:workbench/palette.dart';
import 'package:workbench/queries.dart';
import 'package:workbench/reaching.dart';
import 'package:workbench/renaming.dart';
import 'package:workbench/result_chart.dart';
import 'package:workbench/roles.dart';
import 'package:workbench/routines.dart';
import 'package:workbench/schedules.dart';
import 'package:workbench/server.dart';
import 'package:workbench/settings.dart';
import 'package:workbench/similar.dart';
import 'package:workbench/status_bar.dart' show small;
import 'package:workbench/timed.dart';
import 'package:workbench/tour.dart';
import 'package:workbench/ui.dart';
import 'package:workbench/updates.dart';
import 'package:workbench/watch.dart';
import 'package:workbench/words.dart';

import 'package:workbench/map.dart';
import 'package:workbench/stepping.dart';

import 'support.dart';

const shots = String.fromEnvironment('SHOTS');

/// A nucleus server on this machine with the demo tables: pictures of it too.
const server = int.fromEnvironment('SERVER');

/// A PostgreSQL's address and its driver's jar: the same through JDBC.
const jdbc = String.fromEnvironment('JDBC');
const jar = String.fromEnvironment('JAR');

const join = '''
SELECT o.id, c.name, c.city, o.placed, o.paid,
       sum(l.quantity * p.price) AS total
FROM orders o
JOIN customers c ON c.id = o.customer_id
JOIN order_lines l ON l.order_id = o.id
JOIN products p ON p.id = l.product_id
GROUP BY o.id, c.name, c.city, o.placed, o.paid
ORDER BY total DESC''';

/// Tables, and what each refers to.
const company = {
  'country': '',
  'currency': '',
  'department': '',
  'role': '',
  'vat_rate': '',
  'unit': '',
  'carrier': '',
  'setting': '',
  'city': 'country',
  'address': 'city',
  'person': 'address',
  'employee': 'person department role',
  'leave': 'employee',
  'payslip': 'employee currency',
  'skill': '',
  'employee_skill': 'employee skill',
  'partner': 'address currency',
  'contact': 'partner person',
  'contract': 'partner employee currency',
  'category': '',
  'product': 'category vat_rate unit',
  'product_price': 'product currency',
  'product_image': 'product',
  'warehouse': 'address employee',
  'shelf': 'warehouse',
  'stock': 'shelf product',
  'stock_move': 'stock employee',
  'sales_order': 'partner employee contract',
  'order_line': 'sales_order product',
  'shipment': 'sales_order carrier warehouse',
  'shipment_line': 'shipment order_line',
  'invoice': 'partner sales_order currency',
  'invoice_line': 'invoice product vat_rate',
  'bank_account': 'partner currency',
  'reminder': 'invoice employee',
  'project': 'partner employee',
  'milestone': 'project',
  'task': 'milestone employee',
  'task_comment': 'task employee',
  'worklog': 'task employee',
  'ticket': 'project contact',
  'ticket_reply': 'ticket employee',
  'lead': 'contact employee',
  'campaign': 'employee',
  'campaign_lead': 'campaign lead',
  'newsletter': 'campaign',
  'vehicle': 'department',
  'trip': 'vehicle employee',
  'fuel': 'vehicle currency',
  'room': '',
  'meeting': 'room employee',
  'attendee': 'meeting person',
  'asset': 'employee room',
  'asset_service': 'asset partner',
  'document': 'contract',
  'document_version': 'document employee',
  'audit_log': '',
  'translation': '',
  'job_queue': '',
  'contract_line': 'contract product',
  'payment': 'invoice bank_account',
};

const _colours = '''
-- Who spent the most
WITH big AS (
  SELECT customer_id, sum(total) AS spent
  FROM orders WHERE total > 100 AND paid IS NOT NULL
  GROUP BY customer_id
)
SELECT c.name, upper(c.city), b.spent::numeric(10,2)
FROM customers c JOIN big b ON b.customer_id = c.id
WHERE c.city IN ('Pécs', 'Győr');
UPDATE customers SET city = NULL WHERE (id = 42)''';

void main() {
  IntegrationTestWidgetsFlutterBinding.ensureInitialized();
  useOwnFolder();
  for (final (name, width, height) in [('desktop', 1200.0, 760.0), ('phone', 390.0, 800.0)]) {
    testWidgets(name, (t) async {
      forgetPages();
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
                child: ValueListenableBuilder(
                  valueListenable: themeMode,
                  builder: (_, mode, _) => MaterialApp(
                    debugShowCheckedModeBanner: false,
                    theme: workbenchTheme(Brightness.light),
                    darkTheme: workbenchTheme(Brightness.dark),
                    themeMode: mode,
                    home: const Home(),
                  ),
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

      for (final (n, favourite, target) in <(String, bool, Map<String, Object?>)>[
        ('Webshop (éles)', true, {'driver': 'nucleus', 'host': 'db.example.com', 'port': 20035, 'user': 'reader'}),
        ('Webshop (teszt)', false, {'driver': 'nucleus', 'host': '127.0.0.1', 'port': 20035, 'user': 'nucleus'}),
      ]) {
        // Asked of the core: the app may not have read them yet.
        final kept = Core.ask({'op': 'saved'}) as List;
        if (!kept.any((c) => (c as Map)['name'] == n)) await t.app.save(name: n, favourite: favourite, target: target);
      }
      if (shots.isNotEmpty) await t.app.setExport(t.app.export.having('folder', '/Users/me/Exports'));
      themeMode.value = ThemeMode.light;
      await t.pump();
      await shot('connections');
      final app = t.app;
      t.testTextInput.register();
      if (server != 0) {
        app.connect(
          'Webshop',
          target: {'driver': 'nucleus', 'host': '127.0.0.1', 'port': server, 'user': 'nucleus', 'password': 'nucleus'},
        );
        await t.until('the tables', () => t.workspace.tables.isNotEmpty);
        await t.run(join);
        await shot('server');
        // Another page, and a branch: each with a session of its own.
        final first = t.workspace;
        app.another(first);
        await t.until('the page', () => t.workspace.linkState == 'ready');
        first.execute('SELECT * FROM generate_series(1, 1000000000)');
        await t.run('SELECT count(*) FROM orders');
        expect(first.running, isTrue);
        final page = t.workspace;
        app.show(first);
        await t.until('the sign of work', () => first.working);
        await shot('working');
        app.show(null);
        await t.pump();
        await t.tap(find.descendant(of: find.byType(ConnectionsPage), matching: find.text('Webshop')));
        await t.pump(const Duration(milliseconds: 300));
        await shot('sessions');
        app.show(page);
        first.stop();
        await t.until('the stop', () => !first.running);
        if (!first.branches.contains('proba')) {
          first.execute('CREATE BRANCH proba');
          await t.until('the branch', () => first.branches.contains('proba'));
        }
        app.another(first, branch: 'proba');
        await t.until('its tables', () => t.workspace.branch == 'proba' && t.workspace.tables.isNotEmpty);
        t.workspace.sql.text = join;
        t.workspace.explain(measure: true);
        await t.until('the plan', () => !t.workspace.running);
        await shot('plan');
        t.workspace.sql.text = 'SELECT * FROM orders WHERE customer_id = 5';
        t.workspace.examine();
        await t.until('the findings', () => !t.workspace.running);
        await shot('findings');
        t.workspace.follow('SELECT id, name FROM customers ORDER BY id LIMIT 50');
        await t.until('it is live', () => t.workspace.live);
        await shot('live');
        themeMode.value = ThemeMode.dark;
        await t.pump(const Duration(milliseconds: 500));
        await shot('dark-live');
        showMigrate(t.element(find.byType(WorkspaceView)), app, first);
        await t.until('the form', () => find.byType(MigrateForm).evaluate().isNotEmpty);
        await t.pump(const Duration(milliseconds: 500));
        await shot('dark-copy');
        Navigator.pop(t.element(find.byType(MigrateForm)));
        await t.pump(const Duration(milliseconds: 500));
        t.workspace.stop();
        await t.until('its end', () => !t.workspace.running);
        await t.run(join);
        await shot('dark-server');
        app.show(null);
        await shot('dark-connections');
        themeMode.value = ThemeMode.light;
        await t.pump(const Duration(milliseconds: 500));
      }
      if (server == 0) {
        // What the pages after these are shown on.
        final w = app.scratch('Webshop');
        await t.until('it', () => w.linkState == 'ready');
        await t.run('CREATE TABLE customers (id int PRIMARY KEY, name text, city text)');
        await t.run(
          'CREATE TABLE orders (id int PRIMARY KEY, customer_id int REFERENCES customers (id), paid boolean)',
        );
        await t.run("INSERT INTO customers SELECT i, 'Customer ' || i, 'Pécs' FROM generate_series(1, 300) AS g(i)");
        await t.until('its tables', () => w.tables.length == 2);
      }
      if (jdbc.isNotEmpty) {
        final d = await Core.slow({
          'op': 'driver_add',
          'files': [jar],
        }) as Map<String, dynamic>;
        app.connect('Postgres', target: {'driver': 'jdbc', 'id': d['id'], 'url': jdbc, 'user': 'wb'});
        await t.until('the schemas', () => t.workspace.schemas.isNotEmpty);
        t.workspace.chooseSchema('sales');
        await t.until('the schema', () => t.workspace.schema == 'sales');
        expect(t.workspace.tables.where((x) => x.schema.isEmpty).map((x) => x.name), contains('invoices'));
        await t.run('SELECT * FROM invoices');
        t.part.show(name == 'phone' ? 0 : 2);
        await shot('jdbc');
        // Nothing of nucleus's own is offered for another database.
        final pg = t.workspace;
        expect([pg.canLive, pg.canPast, pg.canCheck, pg.canBranch], everyElement(isFalse));
        expect([pg.canExplain, pg.canMeasure, pg.canReceive], everyElement(isTrue));
        for (final (icon, others) in [
          (Icons.more_vert, ['Follow its changes', 'As it was…']),
          (Icons.more_horiz, ['Keep up to date', 'Examine', 'Slowest statements']),
        ]) {
          final menu = find.descendant(of: find.byType(WorkspaceView), matching: find.byIcon(icon));
          if (menu.evaluate().isEmpty) continue; // on the phone it is in the bar
          final button = find.ancestor(of: menu.first, matching: find.byWidgetPredicate((x) => x is PopupMenuButton));
          final items = t.widget<PopupMenuButton<VoidCallback>>(button.first).itemBuilder(t.element(button.first));
          final names = [
            for (final i in items)
              if (i is PopupMenuItem) ((i as PopupMenuItem).child! as Text).data,
          ];
          expect(names, isNotEmpty);
          for (final o in others) {
            expect(names, isNot(contains(o)));
          }
        }
        const made = [
          r"CREATE OR REPLACE FUNCTION sales.with_vat(net numeric, vat integer DEFAULT 27) RETURNS numeric LANGUAGE sql IMMUTABLE AS $$ SELECT round(net * (100 + vat) / 100, 2) $$",
          "COMMENT ON FUNCTION sales.with_vat IS 'What a customer pays'",
          r"CREATE OR REPLACE PROCEDURE sales.close_month(month date, INOUT closed integer DEFAULT 0) LANGUAGE sql AS $$ SELECT 12 $$",
          r"CREATE OR REPLACE FUNCTION sales.note_change() RETURNS trigger LANGUAGE plpgsql SECURITY DEFINER AS $$ BEGIN RETURN NULL; END $$",
          'CREATE OR REPLACE TRIGGER noted AFTER INSERT OR UPDATE ON sales.invoices FOR EACH ROW EXECUTE FUNCTION sales.note_change()',
          'CREATE OR REPLACE TRIGGER not_deleted BEFORE DELETE ON sales.invoices FOR EACH STATEMENT EXECUTE FUNCTION sales.note_change()',
          'ALTER TABLE sales.invoices DISABLE TRIGGER not_deleted',
        ];
        for (final sql in made) {
          await t.run(sql);
        }
        RoutinesPage.show(t.element(find.byType(Home)), app, pg).ignore();
        await t.pump();
        await t.pump(const Duration(milliseconds: 500));
        final listed = t.state<RoutinesPageState>(find.byType(RoutinesPage));
        await t.until('them', () => listed.all != null);
        await t.pump(const Duration(milliseconds: 500));
        await shot('routines');
        listed.call(listed.all!.firstWhere((r) => r.plain == 'with_vat')).ignore();
        await t.pump(const Duration(milliseconds: 500));
        await t.enterText(find.descendant(of: find.byType(CallForm), matching: find.byType(TextField)).first, '1200');
        await t.pump(const Duration(milliseconds: 400));
        await shot('routine-run');
        Navigator.pop(t.element(find.byType(CallForm)));
        await t.pump(const Duration(milliseconds: 400));
        Navigator.pop(t.element(find.byType(RoutinesPage)));
        await t.pump(const Duration(milliseconds: 500));
        SchedulesPage.show(t.element(find.byType(Home)), app, pg).ignore();
        await t.pump();
        await t.pump(const Duration(milliseconds: 500));
        final timed = t.state<SchedulesPageState>(find.byType(SchedulesPage));
        await t.until('them', () => timed.all != null);
        Schedule clock(String name, String line, String sql, {bool on = true, String result = 'succeeded'}) =>
            Schedule({
              'name': name,
              'id': name,
              'when': {'how': 'cron', 'line': line},
              'sql': sql,
              'on': on,
              'state': '',
              'comment': '',
              'zone': 'GMT',
              'last': on ? '2026-12-26 03:00:00' : '',
              'next': '',
              'result': on ? result : '',
            });
        timed.show([
          clock('close_the_month', '0 3 1 * *', 'CALL close_month(current_date - 1)'),
          clock('old_drafts_gone', '30 2 * * 1-5', "DELETE FROM drafts WHERE made < now() - interval '90 days'"),
          clock('refresh_totals', '*/15 * * * *', 'REFRESH MATERIALIZED VIEW totals', result: 'failed'),
          clock('yearly_archive', '0 4 1 1 *', 'CALL archive()', on: false),
        ]);
        await t.pump(const Duration(milliseconds: 400));
        await shot('schedules');
        showDialog<void>(
          context: t.element(find.byType(SchedulesPage)),
          builder: (_) => ScheduleForm(pg, of: timed.all![1], zone: 'GMT'),
        ).ignore();
        await t.pump(const Duration(milliseconds: 500));
        await shot('schedule-change');
        Navigator.pop(t.element(find.byType(ScheduleForm)));
        await t.pump(const Duration(milliseconds: 400));
        Navigator.pop(t.element(find.byType(SchedulesPage)));
        await t.pump(const Duration(milliseconds: 500));
        for (final sql in [
          'DROP TRIGGER noted ON sales.invoices',
          'DROP TRIGGER not_deleted ON sales.invoices',
          'DROP FUNCTION sales.note_change()',
          'DROP PROCEDURE sales.close_month(date, integer)',
          'DROP FUNCTION sales.with_vat(numeric, integer)',
        ]) {
          await t.run(sql);
        }
        // One holds a row, another waits for it.
        final (holds, waits) = (app.another(pg), app.another(pg));
        for (final x in [holds, waits]) {
          await t.until('it', () => x.linkState == 'ready');
        }
        holds.execute('BEGIN');
        await t.until('its end', () => !holds.running);
        holds.execute("UPDATE sales.invoices SET id = id WHERE id = (SELECT min(id) FROM sales.invoices)");
        await t.until('its end', () => !holds.running);
        waits.execute("UPDATE sales.invoices SET id = id WHERE id = (SELECT min(id) FROM sales.invoices)");
        app.show(pg);
        await t.pump(const Duration(milliseconds: 300));
        unawaited(ServerPage.show(t.element(find.byType(Home)), app, pg));
        await t.pump();
        await t.pump(const Duration(milliseconds: 500));
        final looked = t.state<ServerPageState>(find.byType(ServerPage));
        await t.until('the one that waits', () => looked.server.waiting.isNotEmpty);
        await t.until('some looks', () => (looked.server.history['commits'] ?? const []).length > 7);
        looked.go('Load');
        await shot('load');
        looked.go('Sessions');
        await shot('who-waits');
        looked.go('Databases');
        await t.pump();
        await t.until('the databases', () => find.text('postgres').evaluate().isNotEmpty);
        await shot('databases');
        await t.tap(find.text('postgres').last);
        await t.pump();
        await t.until('who may enter', () => find.text('Who may enter').evaluate().isNotEmpty);
        await shot('database');
        Navigator.of(t.element(find.byType(DatabasePage))).pop();
        await t.pump(const Duration(milliseconds: 500));
        await t.until('it gone', () => find.byType(DatabasePage).evaluate().isEmpty);
        looked.go('Users and roles');
        await t.pump();
        await t.until('the roles', () => find.text('wb').evaluate().isNotEmpty);
        await shot('roles');
        await t.tap(find.descendant(of: find.byType(RolesView), matching: find.text('wb')).last);
        await t.pump();
        await t.pump(const Duration(milliseconds: 500));
        await t.pump(const Duration(milliseconds: 500));
        await shot('user');
        await t.drag(
          find.descendant(of: find.byType(RolePage), matching: find.byType(Scrollable)).first,
          const Offset(0, -230),
        );
        await t.pump(const Duration(milliseconds: 500));
        await shot('user-scrolled');
        Navigator.of(t.element(find.byType(RolePage))).pop();
        await t.pump();
        await t.pump(const Duration(milliseconds: 500));
        looked.go('Tables');
        await t.pump();
        await t.until('the tables', () => find.byType(CircularProgressIndicator).evaluate().isEmpty);
        await shot('server-tables');
        looked.go('Statements');
        await t.pump();
        await t.pump(const Duration(milliseconds: 400));
        await t.until('their figures', () => t.state<CostsViewState>(find.byType(CostsView)).shown.isNotEmpty);
        await t.pump(const Duration(milliseconds: 500));
        await shot('statements');
        final costs = t.state<CostsViewState>(find.byType(CostsView));
        costs.tell(costs.shown.first, costs.shown).ignore();
        await t.pump();
        await t.pump(const Duration(milliseconds: 500));
        await shot('statement');
        Navigator.of(t.element(find.byType(AlertDialog))).pop();
        await t.pump();
        await t.pump(const Duration(milliseconds: 500));
        expect(await looked.server.onSession('end_session', looked.server.holding.first), isNull);
        await t.until('the other to go on', () => !waits.running);
        expect(waits.phase, 'done');
        Navigator.of(t.element(find.byType(ServerPage))).popUntil((r) => r.isFirst);
        await t.pump(const Duration(milliseconds: 500));
        app
          ..close(holds)
          ..close(waits)
          ..show(pg);
        await t.pump(const Duration(milliseconds: 300));
        showConnectionForm(t.element(find.byType(WorkspaceView)), app);
        await t.pump(const Duration(milliseconds: 500));
        await shot('form-nucleus');
        await t.enterText(find.widgetWithText(TextField, 'Port'), '$server');
        await t.enterText(find.widgetWithText(TextField, 'Password'), 'nucleus');
        await t.tap(find.text('Test connection'));
        await t.until('it answers', () => find.textContaining('It works: ').evaluate().isNotEmpty);
        await shot('form-tested');
        await t.enterText(find.widgetWithText(TextField, 'Password'), 'wrong');
        await t.tap(find.text('Test connection'));
        await t.until('why not', () => find.byType(NoConnection).evaluate().isNotEmpty);
        await shot('form-unreached');
        await t.tap(find.text('Other database'));
        await t.pump(const Duration(milliseconds: 500));
        await shot('form');
        Navigator.pop(t.element(find.byType(ConnectionForm)));
        await t.pump(const Duration(milliseconds: 500));
      }
      app.show(app.open.firstWhere((w) => w.tour == null && w.tables.any((x) => x.name == 'customers')));
      await t.pump(const Duration(milliseconds: 300));
      // A new row by the query's WHERE, and a cell's menu.
      await t.run("SELECT id, name, city FROM customers WHERE city = 'Pécs' ORDER BY id LIMIT 6");
      final fresh = t.workspace;
      t.part.show(2);
      await t.pump(const Duration(milliseconds: 300));
      addRow(t.element(find.byType(DataGrid)), fresh);
      final last = fresh.rowsOf(fresh.run);
      fresh.setCell(fresh.run!, last, 0, '200001');
      fresh.setCell(fresh.run!, last, 1, 'Kiss Anna');
      fresh.setCells(fresh.run!, CellRange((1, 2), (1, 2)), Emptied.nothing);
      fresh.setCells(fresh.run!, CellRange((2, 1), (2, 1)), Emptied.text);
      await t.pump(const Duration(milliseconds: 600));
      if (!small(t.element(find.byType(WorkspaceView)))) {
        final on = t.element(find.byType(DataGrid));
        final where = t.getTopLeft(find.byType(DataGrid)) + const Offset(700, 60);
        showCellMenu(on, fresh, fresh.run!, where, (last, 2), CellRange((last, 2), (last, 2))).ignore();
        await t.pump(const Duration(milliseconds: 500));
      }
      await shot('new-row');
      if (!small(t.element(find.byType(WorkspaceView)))) {
        Navigator.of(t.element(find.byType(DataGrid))).pop();
        await t.pump(const Duration(milliseconds: 500));
      }
      fresh.discardEdits(fresh.run!);
      await t.run('SELECT id, name, city FROM customers ORDER BY id LIMIT 200');
      final changed = t.workspace;
      changed.toggleFilter(changed.run!);
      changed.setCell(changed.run!, 1, 2, 'Pécs');
      changed.toggleDeleted(changed.run!, 3);
      t.part.show(2);
      await t.pump(const Duration(milliseconds: 300));
      if (!small(t.element(find.byType(WorkspaceView)))) {
        // Several cells, as they are copied and drawn on; the lower ones are
        // outside of the test's window.
        final at = t.getTopLeft(find.byType(DataGrid));
        final g = await t.startGesture(at + const Offset(200, 43), kind: PointerDeviceKind.mouse);
        await g.moveBy(const Offset(10, 5));
        await t.pump();
        await g.moveTo(at + const Offset(370, 95));
        await t.pump();
        await g.up();
        await t.pump();
      }
      await shot('changed');
      lookOver(t.element(find.byType(WorkspaceView)), changed, changed.run!).ignore();
      await t.pump(const Duration(milliseconds: 500));
      await shot('looked-over');
      Navigator.pop(t.element(find.byType(AlertDialog)));
      await t.pump(const Duration(milliseconds: 500));
      final file = File('${Directory.systemTemp.createTempSync('wb-looks').path}/new customers.csv')
        ..writeAsStringSync(
          'id;name;city;born;balance\n901;Kovács Anna;Pécs;1984.03.12.;12 500,50\n902;Szabó Márton;Szeged;1991.11.02.;-300\n',
        );
      askImport(t.element(find.byType(WorkspaceView)), t.app, changed, file.path).ignore();
      await t.until(
        'a look',
        () =>
            find.byType(ImportForm).evaluate().isNotEmpty &&
            t.state<ImportFormState>(find.byType(ImportForm)).looked != null,
      );
      await t.pump(const Duration(milliseconds: 500));
      await shot('import');
      Navigator.of(t.element(find.byType(WorkspaceView)), rootNavigator: true).pop();
      await t.pump(const Duration(milliseconds: 500));
      changed.discardEdits(changed.run!);
      t.part.show(1);
      changed.sql.text = 'select c.name, count(*) as orders, sum(l.quantity * p.price) as total from customers c join orders o on o.customer_id = c.id join order_lines l on l.order_id = o.id join products p on p.id = l.product_id where c.city in (\'Pécs\', \'Szeged\') and o.id > 100 group by c.name order by total desc limit 20';
      changed.sql.layOut();
      changed.sql.look('id');
      await t.pump(const Duration(milliseconds: 300));
      await shot('laid-out');
      changed.sql.look(null);
      final like = app.scratch('Like it');
      await t.until('it', () => like.linkState == 'ready');
      await t.run('CREATE TABLE customers (id integer PRIMARY KEY, name text)');
      await t.run('CREATE TABLE no_longer_used (id integer PRIMARY KEY)');
      ComparePage.show(t.element(find.byType(Home)), app, like).ignore();
      await t.until('the page', () => find.byType(ComparePage).evaluate().isNotEmpty);
      await t.pump(const Duration(milliseconds: 500));
      await t.tap(find.text('Compare'));
      final compare = t.state<ComparePageState>(find.byType(ComparePage));
      await t.until('the differences', () => !compare.busy && compare.found != null);
      await t.pump(const Duration(milliseconds: 300));
      await shot('compare');
      Navigator.pop(t.element(find.byType(ComparePage)));
      await t.pump(const Duration(milliseconds: 500));
      await app.save(
        name: 'Webshop',
        favourite: true,
        target: {'driver': 'local', 'path': ':memory:shop-of-agents', 'agents': 'ask', 'mark': 'production'},
      );
      final webshop = app.connect('Webshop', saved: app.saved.firstWhere((c) => c.name == 'Webshop').id);
      await t.until('it', () => webshop.linkState == 'ready');
      await t.run('CREATE TABLE products (id int PRIMARY KEY, name text, price numeric, stock int)');
      await t.run("INSERT INTO products SELECT i, 'Product ' || i, i * 3, i % 50 FROM generate_series(1, 400) AS g(i)");
      await app.agents.turn(true, port: 0);
      await agent(app.agents, 'query', {
        'connection': 'Webshop',
        'sql': 'SELECT count(*), avg(price) FROM products WHERE stock = 0',
      });
      final asked = agent(app.agents, 'execute', {
        'connection': 'Webshop',
        'sql': 'UPDATE products\nSET price = round(price * 0.9, 2)\nWHERE stock > 40;',
        'why': 'You asked for 10 % off what there is too much of.',
      });
      await t.until('the request', () => app.agents.waiting.isNotEmpty);
      AgentsPage.show(t.element(find.byType(Home)), app).ignore();
      await t.pump();
      await t.pump(const Duration(milliseconds: 500));
      if (name == 'desktop') await shot('agents');
      app.agents.answer(app.agents.waiting.first['id'] as String, true);
      await asked;
      await app.agents.turn(false);
      Navigator.pop(t.element(find.byType(AgentsPage)));
      await app.forget(app.saved.firstWhere((c) => c.name == 'Webshop'));
      app.close(webshop);
      await t.pump(const Duration(milliseconds: 500));
      app.close(like);
      app.show(changed);
      await t.pump(const Duration(milliseconds: 300));
      await Tour.start(app);
      await t.until('the tour', () => t.workspace.linkState == 'ready');
      t.workspace.tour!.at = 1;
      t.workspace.sql.text = t.workspace.tour!.step.sql;
      t.workspace.executeAll();
      await t.until('the step', () => !t.workspace.running);
      t.part.show(name == 'phone' ? 1 : 2);
      await shot('tour');
      final shop = app.open.first;
      app.show(shop);
      await t.pump(const Duration(milliseconds: 300));
      DiagramPage.show(t.element(find.byType(Home)), app, shop);
      await t.pump();
      await t.pump(const Duration(milliseconds: 500));
      final drawn = t.state<DiagramPageState>(find.byType(DiagramPage));
      await t.until('the drawing', () => drawn.drawing != null);
      await t.pump(const Duration(milliseconds: 300));
      await shot('diagram');
      Navigator.pop(t.element(find.byType(DiagramPage)));
      await t.pump(const Duration(milliseconds: 500));
      // Of the demonstration's own tables; without them builder_test has it.
      if (server != 0) {
        BuilderPage.show(t.element(find.byType(Home)), app, shop).ignore();
        await t.until('the page', () => find.byType(BuilderPage).evaluate().isNotEmpty);
        await t.pump(const Duration(milliseconds: 500));
        final built = t.state<BuilderPageState>(find.byType(BuilderPage));
        built.add([
          for (final n in const ['orders', 'customers', 'order_lines']) shop.tables.firstWhere((x) => x.name == n),
        ]);
        built
          ..toggle(1, 'name')
          ..toggle(0, 'id')
          ..toggle(2, 'quantity')
          ..change(() {
            built.asked.fields[1]['made'] = 'count_distinct';
            built.asked.fields[2]
              ..['made'] = 'sum'
              ..['sort'] = 'down';
            built.asked.conditions.add({'table': 1, 'column': 'city', 'is': 'one_of', 'value': 'Pécs, Szeged'});
          });
        // On the phone it is further down, not in the picture.
        if (name != 'phone') await t.enterText(find.widgetWithText(TextField, 'At most this many rows'), '20');
        await t.pump(const Duration(milliseconds: 500));
        await shot('query-built');
        Navigator.pop(t.element(find.byType(BuilderPage)));
        await t.pump(const Duration(milliseconds: 500));
      }
      FindPage.show(t.element(find.byType(Home)), app, shop).ignore();
      await t.until('the page', () => find.byType(FindPage).evaluate().isNotEmpty);
      await t.pump(const Duration(milliseconds: 500));
      await t.enterText(find.widgetWithText(TextField, 'What to look for'), '12');
      final looked = t.state<FindPageState>(find.byType(FindPage));
      await looked.find();
      await t.pump(const Duration(milliseconds: 500));
      await shot('found');
      Navigator.pop(t.element(find.byType(FindPage)));
      await t.pump(const Duration(milliseconds: 500));
      await t.pump(const Duration(milliseconds: 500));
      // A company's worth of tables.
      final large = app.scratch('Company');
      await t.until('it', () => large.linkState == 'ready');
      final script = StringBuffer();
      company.forEach((table, to) {
        script.write('CREATE TABLE $table (id int PRIMARY KEY, ');
        for (final r in to.split(' ').where((r) => r.isNotEmpty)) {
          script.write('${r}_id int REFERENCES $r (id), ');
        }
        script.write('name text, note text, created timestamptz);');
      });
      large.sql.text = '$script';
      large.executeAll();
      await t.until('the tables', () => !large.running && large.tables.length == company.length);
      DiagramPage.show(t.element(find.byType(Home)), app, large);
      await t.pump();
      await t.pump(const Duration(milliseconds: 500));
      final whole = t.state<DiagramPageState>(find.byType(DiagramPage));
      await t.until('the drawing', () => whole.drawing != null);
      await t.pump(const Duration(milliseconds: 300));
      await shot('diagram-large');
      whole.go('contract');
      await t.pump(const Duration(milliseconds: 300));
      await shot('diagram-chosen');
      Navigator.pop(t.element(find.byType(DiagramPage)));
      await t.pump(const Duration(milliseconds: 500));
      final int = large.design!['types'][0] as String;
      Json table(String name, List<String> fields, List<String> to) => {
        'name': name,
        'columns': [
          {'name': 'id', 'type_name': int},
          for (final f in fields)
            {'name': f.split(' ').first, 'type_name': f.split(' ').skip(1).join(' '), 'nullable': true},
          for (final x in to) {'name': '${x}_id', 'type_name': int},
        ],
        'key': ['id'],
        'foreign_keys': [
          for (final x in to)
            {
              'columns': ['${x}_id'],
              'to': x,
              'to_columns': ['id'],
              'on_delete': 'no action',
              'on_update': 'no action',
            },
        ],
      };
      DesignerPage.show(
        t.element(find.byType(Home)),
        app,
        large,
        plan: Plan('nucleus', [
          PlanTable(table('author', ['name text', 'born date'], []), const Offset(10, 40)),
          PlanTable(
            table('book', ['title text', 'published date', 'price numeric(12,2)'], ['author']),
            const Offset(300, 10),
          ),
          PlanTable(table('member', ['name text', 'joined date'], []), const Offset(300, 240)),
          PlanTable(
            table('loan', ['since timestamptz', 'back timestamptz'], ['book', 'member']),
            const Offset(620, 110),
          ),
        ]),
      ).ignore();
      await t.pump();
      await t.pump(const Duration(milliseconds: 500));
      await shot('designer');
      final designer = t.state<DesignerPageState>(find.byType(DesignerPage));
      designer.line = 0;
      designer.change(() {});
      await t.pump(const Duration(milliseconds: 300));
      if (find.text('Properties…').evaluate().isNotEmpty) {
        await t.tap(find.text('Properties…'));
        await t.pump();
      }
      await t.pump(const Duration(milliseconds: 500));
      await shot('designer-relation');
      if (find.byType(BottomSheet).evaluate().isNotEmpty) Navigator.pop(t.element(find.byType(BottomSheet)));
      designer.line = null;
      designer.change(() {});
      await t.pump(const Duration(milliseconds: 500));
      designer.addTable(const Offset(620, 330));
      await t.pump(const Duration(milliseconds: 300));
      await t.enterText(find.byType(TextField), 'shelf');
      await t.testTextInput.receiveAction(TextInputAction.done);
      await t.pump(const Duration(milliseconds: 300));
      await t.enterText(find.byType(TextField), 'floor in');
      await t.pump(const Duration(milliseconds: 300));
      await shot('designer-typing');
      designer.undo();
      if (designer.plan.of('shelf') case final t?) designer.change(() => designer.plan.drop(t));
      designer.plan.spread(['library', 'people'], 'library');
      designer.move(designer.plan.of('member')!, 'people');
      await t.pump(const Duration(milliseconds: 600));
      final lent = PlanTable({
        'name': 'lent_out',
        'schema': 'library',
        'sql':
            'SELECT b.title, m.name AS member, l.since\n'
            'FROM library.loan l\n'
            'JOIN library.book b ON l.book_id = b.id\n'
            'JOIN people.member m ON l.member_id = m.id\n'
            'WHERE l.back IS NULL',
      }, designer.plan.of('loan')!.place + const Offset(260, 60));
      designer.change(() => designer.plan.tables.add(lent));
      await t.pump(const Duration(milliseconds: 600));
      await shot('designer-schemas');
      designer.query(lent).ignore();
      await t.pump(const Duration(milliseconds: 500));
      await shot('designer-view');
      Navigator.of(t.element(find.byType(AlertDialog))).pop();
      await t.pump(const Duration(milliseconds: 500));
      Navigator.of(t.element(find.byType(DesignerPage))).pop();
      await t.pump(const Duration(milliseconds: 500));
      await t.pump(const Duration(milliseconds: 500));
      app
        ..close(large)
        ..show(shop);
      await t.pump(const Duration(milliseconds: 300));
      DesignPage.show(t.element(find.byType(Home)), app, shop, table: shop.tables.last.name);
      await t.pump();
      await t.pump(const Duration(milliseconds: 500));
      final made = t.state<DesignPageState>(find.byType(DesignPage));
      await t.until('the table', () => made.draft != null);
      await t.pump(const Duration(milliseconds: 500));
      await t.enterText(find.widgetWithText(TextFormField, 'Default').first, '1');
      await t.until('the change', () => made.statements.isNotEmpty);
      await t.pump(const Duration(milliseconds: 300));
      await shot('design');
      Navigator.of(t.element(find.byType(DesignPage))).popUntil((r) => r.isFirst);
      await t.pump(const Duration(milliseconds: 500));
      await t.pump(const Duration(milliseconds: 500));
      SettingsPage.show(t.element(find.byType(Home)), app);
      await t.pump();
      await t.pump(const Duration(milliseconds: 500));
      await t.pump(const Duration(milliseconds: 500));
      await shot('settings');
      await speak('hu');
      await t.pump(const Duration(milliseconds: 500));
      await shot('settings-hungarian');
      await speak('en');
      await t.pump(const Duration(milliseconds: 500));
      await t.tap(find.text('Quick export'));
      await t.pump(const Duration(milliseconds: 500));
      await shot('settings-export');
      Navigator.of(t.element(find.byType(SettingsPage))).popUntil((r) => r.isFirst);
      await t.pump(const Duration(milliseconds: 500));
      await t.pump(const Duration(milliseconds: 500));
      app.updates
        ..version = '0.10.0'
        ..step = UpdateStep.offered;
      await app.updates.setOn(true);
      await t.pump(const Duration(milliseconds: 500));
      await shot('update');
      SettingsPage.show(t.element(find.byType(Home)), app, at: 'About').ignore();
      await t.pump();
      await t.pump(const Duration(milliseconds: 500));
      await t.pump(const Duration(milliseconds: 500));
      await shot('about');
      app.updates
        ..version = null
        ..step = UpdateStep.none;
      await app.updates.setOn(true);
      Navigator.of(t.element(find.byType(SettingsPage))).popUntil((r) => r.isFirst);
      await t.pump(const Duration(milliseconds: 500));
      await t.pump(const Duration(milliseconds: 500));
      final w = app.connect('Scratch database', target: {'driver': 'local', 'path': ':memory:looks'});
      await t.pump();
      await t.run('CREATE TABLE customers (id int PRIMARY KEY, name text, joined date)');
      await t.run('CREATE TABLE orders (id int PRIMARY KEY, customer_id int REFERENCES customers(id), total numeric)');
      await t.run(
        "SELECT i AS id, CASE WHEN i % 7 = 0 THEN NULL ELSE 'Customer ' || i::text END AS name, i * 1.25 AS total, "
        "TIMESTAMP '2024-01-01' + i * INTERVAL '1 hour' AS placed, i % 3 = 0 AS paid FROM generate_series(1, 200000) AS g(i)",
      );
      await shot('result');
      await speak('hu');
      await t.pump(const Duration(milliseconds: 500));
      await shot('hungarian');
      await speak('en');
      await t.pump(const Duration(milliseconds: 500));
      await t.workspace.sort(2);
      await t.workspace.sort(2);
      await shot('sorted');
      if (name != 'phone') {
        showExport(t.element(find.byType(WorkspaceView)), app, w);
        await t.pump(const Duration(milliseconds: 500));
        await shot('export');
        await t.tap(find.descendant(of: find.byType(ExportForm), matching: find.text('CSV')));
        await t.pump(const Duration(milliseconds: 500));
        await t.tap(find.text('SQL (INSERT)').last);
        await t.pump(const Duration(milliseconds: 500));
        await shot('export-sql');
        Navigator.pop(t.element(find.byType(ExportForm)));
        await t.pump(const Duration(milliseconds: 500));
        unawaited(showBackup(t.element(find.byType(WorkspaceView)), app, w));
        await t.pump(const Duration(milliseconds: 500));
        await shot('backup');
        Navigator.pop(t.element(find.byType(BackupForm)));
        await t.pump(const Duration(milliseconds: 500));
        unawaited(
          showDialog<void>(
            context: t.element(find.byType(WorkspaceView)),
            builder: (_) => RestoreForm(w, '/backups/webshop.sql.gz', const {
              'about': {'what': 'all', 'schemas': <String>[]},
              'tables': [
                {'schema': '', 'name': 'customers', 'rows': 5000, 'there': true, 'differs': <String>[]},
                {
                  'schema': '',
                  'name': 'orders',
                  'rows': 200000,
                  'there': true,
                  'differs': ['note is not in the backup'],
                },
                {'schema': '', 'name': 'order_lines', 'rows': 600000, 'there': false, 'differs': <String>[]},
                {'schema': '', 'name': 'products', 'rows': 500, 'there': false, 'differs': <String>[]},
              ],
            }),
          ),
        );
        await t.pump(const Duration(milliseconds: 500));
        await shot('restore');
        Navigator.pop(t.element(find.byType(RestoreForm)));
        await t.pump(const Duration(milliseconds: 500));
      }
      for (final (name, tags, sql) in [
        (
          'Egy vevő rendelései',
          ['webshop', 'support'],
          'SELECT * FROM orders WHERE customer_id = :customer AND total > :least',
        ),
        ('Új vevők egy naptól', ['webshop', 'havi'], 'SELECT * FROM customers WHERE joined >= :from ORDER BY joined'),
      ]) {
        if (!app.queries.any((q) => q.name == name)) await app.saveQuery(SavedQuery(name: name, tags: tags, sql: sql));
      }
      await t.run(
        "INSERT INTO customers SELECT i, 'Customer ' || i, DATE '2024-01-01' + i FROM generate_series(1, 90) AS g(i)",
      );
      await t.run('INSERT INTO orders SELECT i, 42 - i % 2, i * 12.5 FROM generate_series(1, 60) AS g(i)');
      w.sql.clear();
      openQuery(app, w, app.queries.first);
      for (final (p, v) in [(w.params[0], '42'), (w.params[1], '100')]) {
        w.gave(p..value = v);
      }
      w.executeEditor();
      await t.until('its rows', () => !w.running && w.rows > 0);
      t.part.show(0);
      await t.pump();
      t.state<SidePanelState>(find.byType(SidePanel)).show(1);
      t.part.show(1);
      await t.pump();
      await shot('query');
      if (name == 'phone') {
        t.part.show(0);
        await shot('queries');
      }
      t.part.show(0);
      await t.pump();
      t.state<SidePanelState>(find.byType(SidePanel)).show(0);
      t.part.show(2);
      w.setQuery(null);
      w.sql.text = 'SELECT count(*) FROM customers;\nSELECT i, i * i AS square FROM generate_series(1, 12) AS g(i);\nSELECT 1 AS one';
      w.executeAll();
      await t.until('the three', () => !w.running && w.ended.length == 3);
      w.choose(w.results[1].run);
      await t.pump();
      await shot('results');
      w.sql.text = "SELECT region, sum(total) AS total FROM (VALUES ('Észak', 120), ('Dél', 80), ('Kelet', 95)) AS t(region, total) GROUP BY region ORDER BY region";
      w.executeAll();
      await t.until('the first', () => !w.running && w.ended.length == 1);
      w.pin(w.run!);
      w.sql.text = w.sql.text.replaceAll('80', '140');
      w.executeAll();
      await t.until('the second', () => !w.running && w.ended.length == 2);
      await t.pump();
      await shot('beside');
      w.pin(w.results.first.run);
      t.part.show(1); // set, not tapped: the window may be smaller than the picture
      await t.pump();
      await t.enterText(
        find.byWidgetPredicate((x) => x is TextField && x.controller == w.sql),
        'SELECT c.name, o.total\nFROM customers c\nJOIN ',
      );
      await shot('editor');
      // Everything the editor tells apart.
      w.sql.value = const TextEditingValue(
        text: _colours,
        selection: TextSelection.collapsed(offset: _colours.length),
      );
      await t.pump(const Duration(milliseconds: 300));
      await shot('colours');
      themeMode.value = ThemeMode.dark;
      await t.pump();
      await t.pump(const Duration(milliseconds: 400));
      await shot('colours-dark');
      themeMode.value = ThemeMode.light;
      await t.pump();
      // A result as a chart, light and dark.
      await t.run(
        "SELECT ('{Jan,Feb,Mar,Apr,May,Jun}'::text[])[m] AS month, region, "
        "1200 + 310 * m + (r * 7919 + m * 4001) % 900 AS revenue "
        "FROM generate_series(1, 6) AS a(m), (VALUES (1, 'North'), (2, 'South'), (3, 'West')) AS b(r, region) ORDER BY m, r",
      );
      w.toggleChart(w.run!);
      t.part.show(2);
      await t.pump(const Duration(milliseconds: 500));
      await shot('chart');
      themeMode.value = ThemeMode.dark;
      await t.pump();
      await t.pump(const Duration(milliseconds: 400));
      await shot('chart-dark');
      themeMode.value = ThemeMode.light;
      await t.pump();
      // What the data means, and the same hidden on the screen.
      await t.run("CREATE TABLE clients (id int PRIMARY KEY, name text, email text, phone text, city text)");
      await t.run(
        "INSERT INTO clients SELECT i, 'Client ' || i, 'client' || i || '@example.com', '+36 30 555 ' || 1000 + i, "
        "('{Pécs,Győr,Szeged}'::text[])[1 + i % 3] FROM generate_series(1, 40) AS g(i)",
      );
      w.reconnect();
      await t.until('the new table', () => w.private['clients'] != null);
      await w.note(Note(table: 'clients', text: 'Whoever ordered at least once'));
      await w.note(Note(table: 'clients', column: 'city', text: 'Where the last parcel went'));
      final clients = w.tables.firstWhere((x) => x.name == 'clients');
      DictionaryPage.show(t.element(find.byType(WorkspaceView)), w, table: clients).ignore();
      await t.pump();
      await t.pump(const Duration(milliseconds: 500));
      await shot('dictionary');
      Navigator.of(t.element(find.byType(DictionaryPage))).pop();
      await t.pump();
      await t.pump(const Duration(milliseconds: 500));
      await t.run('SELECT * FROM clients');
      await app.setVeil(true);
      await t.until('what is hidden', () => Core.veiled[w.run] != null);
      t.part.show(2);
      await shot('hidden');
      await app.setVeil(false);
      showPalette(t.element(find.byType(WorkspaceView)), app).ignore();
      await t.pump();
      await t.pump(const Duration(milliseconds: 400));
      await t.enterText(find.descendant(of: find.byType(Palette), matching: find.byType(TextField)), 'ord');
      await t.pump(const Duration(milliseconds: 400));
      await shot('palette');
      Navigator.of(t.element(find.byType(Palette))).pop();
      await t.pump();
      await t.pump(const Duration(milliseconds: 400));
      CostsPage.show(t.element(find.byType(WorkspaceView)), app, w).ignore();
      await t.pump();
      await t.pump(const Duration(milliseconds: 400));
      await t.until('the figures', () => t.state<CostsViewState>(find.byType(CostsView)).shown.isNotEmpty);
      await t.pump(const Duration(milliseconds: 500));
      await shot('statements-own');
      Navigator.of(t.element(find.byType(CostsPage))).pop();
      await t.pump();
      await t.pump(const Duration(milliseconds: 500));
      Future<void> settle() async {
        await t.pump();
        await t.pump(const Duration(milliseconds: 500));
      }

      // A notebook: words, a chart and rows on one page.
      NotebookPage.show(t.element(find.byType(WorkspaceView)), app, w).ignore();
      await settle();
      final book = t.state<NotebookPageState>(find.byType(NotebookPage));
      book.cells[0].text.text = '# Where the clients are\n\nCounted from **clients**, whoever ordered at least once.\n\n- one bar is one city\n- run it again for today’s figures';
      book.cells[1].text.text =
          'SELECT city, count(*) AS clients\nFROM clients GROUP BY city ORDER BY clients DESC, city';
      await book.runAll();
      book.cells[1].plan = ChartPlan.guess(book.cells[1].answer!.columns);
      await settle();
      await shot('notebook');
      book.cells.removeAt(0);
      Navigator.of(t.element(find.byType(NotebookPage))).pop();
      await settle();

      // A dashboard, what is scheduled, test data and what is odd in a table.
      final board = await Board.read(w);
      board.tiles
        ..clear()
        ..addAll([
          BoardTile(title: 'Clients', sql: 'SELECT count(*) FROM clients'),
          BoardTile(
            title: 'Clients by city',
            sql: 'SELECT city, count(*) AS clients FROM clients GROUP BY city ORDER BY clients DESC, city',
          ),
          BoardTile(
            title: 'Cities, as rows',
            sql: 'SELECT city, count(*) AS clients FROM clients GROUP BY city ORDER BY clients DESC, city',
            drawn: false,
          ),
        ]);
      await board.write(w);
      DashboardPage.show(t.element(find.byType(WorkspaceView)), app, w).ignore();
      await settle();
      await t.until('its answers', () => t.state<DashboardPageState>(find.byType(DashboardPage)).asked != null);
      await settle();
      await shot('dashboard');
      Navigator.of(t.element(find.byType(DashboardPage))).pop();
      await settle();
      app.timed
        ..add(Timed(w: w, name: 'Shop backup', folder: '/Users/you/backups', keep: 7))
        ..add(Timed(w: w, name: 'Clients', folder: '/Users/you/reports', sql: 'SELECT 1', every: Every.week, hour: 7));
      TimedPage.show(t.element(find.byType(WorkspaceView)), app).ignore();
      await settle();
      await shot('scheduled');
      Navigator.of(t.element(find.byType(TimedPage))).pop();
      await settle();
      for (final x in [...app.timed.all]) {
        app.timed.remove(x);
      }
      final filled = w.tables.firstWhere((x) => x.name == 'clients');
      showSeed(t.element(find.byType(WorkspaceView)), app, w, table: filled).ignore();
      await settle();
      await shot('test-data');
      Navigator.of(t.element(find.byType(SeedForm))).pop();
      await settle();
      await t.run(
        "CREATE TABLE guests AS SELECT g AS id, CASE WHEN g % 9 = 0 THEN 'pécs ' WHEN g % 2 = 0 THEN 'Pécs' ELSE 'Eger' END AS city, CASE WHEN g % 7 = 0 THEN '' ELSE 'note ' || g END AS note, CASE WHEN g = 50 THEN 90000 ELSE g % 10 END AS spent FROM generate_series(1, 200) g",
      );
      await t.until('the table', () => w.tables.any((x) => x.name == 'guests'));
      showQuality(
        t.element(find.byType(WorkspaceView)),
        app,
        w,
        w.tables.firstWhere((x) => x.name == 'guests'),
      ).ignore();
      await t.until('what is odd', () => find.byType(QualityPage).evaluate().isNotEmpty);
      await settle();
      await shot('data-check');
      Navigator.of(t.element(find.byType(QualityPage))).pop();
      await settle();
      await t.run('DROP TABLE guests');

      await t.run('CREATE TABLE prices (id int PRIMARY KEY, name text, price numeric(8,2), stock int)');
      await t.run(
        "INSERT INTO prices SELECT i, 'Product ' || i, i * 7 % 90 + 0.5, i % 40 FROM generate_series(1, 400) AS g(i)",
      );
      await t.run('CREATE TABLE prices_new (id int PRIMARY KEY, name text, price numeric(8,2), stock int)');
      await t.run(
        'INSERT INTO prices_new SELECT id, name, CASE WHEN id % 90 = 0 THEN price + 1 ELSE price END, stock FROM prices WHERE id > 2',
      );
      await t.run("INSERT INTO prices_new VALUES (401, 'Product 401', 19.90, 12), (402, 'Product 402', 24.50, 3)");
      await t.until('both', () => w.tables.where((x) => x.name.startsWith('prices')).length == 2);
      RowsPage.show(t.element(find.byType(Home)), app, w, w.tables.firstWhere((x) => x.name == 'prices')).ignore();
      await t.until('the page', () => find.byType(RowsPage).evaluate().isNotEmpty);
      final compared = t.state<RowsPageState>(find.byType(RowsPage));
      compared
        ..key.add('id')
        ..like = w
        ..other = w.tables.firstWhere((x) => x.name == 'prices_new');
      await compared.compare();
      await settle();
      await shot('rows');
      Navigator.of(t.element(find.byType(RowsPage))).pop();
      await settle();
      await t.run('CREATE VIEW cheap AS SELECT id, name FROM prices WHERE price < 20');
      await t.run(
        r'CREATE FUNCTION price_of(product int) RETURNS numeric LANGUAGE sql AS $$ SELECT price FROM prices WHERE id = product $$',
      );
      await t.until('the view', () => w.tables.any((x) => x.name == 'cheap'));
      RenamePage.show(t.element(find.byType(Home)), app, w, w.tables.firstWhere((x) => x.name == 'prices')).ignore();
      await t.until('the page', () => find.byType(RenamePage).evaluate().isNotEmpty);
      final renamed = t.state<RenamePageState>(find.byType(RenamePage));
      renamed.name.text = 'price_list';
      await renamed.look();
      await settle();
      await t.tap(find.text('price_of(integer)'));
      await settle();
      await shot('rename');
      Navigator.of(t.element(find.byType(RenamePage))).pop();
      await settle();
      await t.run('DROP FUNCTION price_of(int)');
      await t.run('DROP VIEW cheap');
      await t.run('DROP TABLE prices');
      await t.run('DROP TABLE prices_new');
      // Where its rows are, on a map.
      await t.run(
        "SELECT * FROM (VALUES ('Budapest', 47.498, 19.040, 'office', 1240), ('Debrecen', 47.532, 21.627, 'shop', 310), "
        "('Szeged', 46.253, 20.141, 'shop', 290), ('Pécs', 46.073, 18.232, 'shop', 220), "
        "('Győr', 47.687, 17.650, 'store', 260), ('Miskolc', 48.103, 20.778, 'shop', 180), "
        "('Vienna', 48.208, 16.372, 'office', 980), ('Bratislava', 48.149, 17.107, 'store', 340), "
        "('Zagreb', 45.815, 15.982, 'shop', 270), ('Kraków', 50.065, 19.945, 'store', 410)) "
        "AS t(name, latitude, longitude, kind, orders)",
      );
      w.toggleMap(w.run!);
      t.part.show(2);
      final map = find.byKey(const ValueKey('map'));
      await t.until('the map', () => map.evaluate().isNotEmpty);
      final places = t.state<ResultMapState>(find.byType(ResultMap));
      await t.until('its places', () => places.places == 10);
      await places.colourBy(3);
      await settle();
      await t.tapAt(t.getTopLeft(map) + places.marks[2].at);
      await settle();
      await shot('map');
      w.toggleMap(w.run!);
      await settle();
      // A function gone through step by step.
      await t.run(r'''CREATE FUNCTION discount(quantity int) RETURNS numeric LANGUAGE plpgsql AS $$
BEGIN
  IF quantity >= 10 THEN
    RETURN 0.15;
  END IF;
  RETURN 0;
END $$''');
      await t.run(
        r'''CREATE FUNCTION price_of_order(quantities int[], unit numeric) RETURNS numeric LANGUAGE plpgsql AS $$
DECLARE
  total numeric := 0;
  part  numeric;
  q     int;
BEGIN
  FOREACH q IN ARRAY quantities LOOP
    part := q * unit * (1 - discount(q));
    total := total + part;
  END LOOP;
  IF total > 100 THEN
    RAISE NOTICE 'sent for free';
  END IF;
  RETURN round(total, 2);
END $$''',
      );
      SteppingPage.show(t.element(find.byType(Home)), app, w, {
        'word': 'FUNCTION',
        'name': 'price_of_order(integer[], numeric)',
        'path': 'price_of_order(integer[], numeric)',
        'id': 'price_of_order(integer[], numeric)',
      }, "SELECT price_of_order('{2, 12, 5}', 4.90)").ignore();
      await t.until('the page', () => find.byType(SteppingPage).evaluate().isNotEmpty);
      final stepping = t.state<SteppingPageState>(find.byType(SteppingPage));
      await t.until('its steps', () => stepping.steps.isNotEmpty || stepping.error != null);
      expect(stepping.error, null);
      for (var i = 0; i < 6; i++) {
        stepping.over();
      }
      await settle();
      await shot('steps');
      Navigator.of(t.element(find.byType(SteppingPage))).pop();
      await settle();
      await t.run('DROP FUNCTION price_of_order(int[], numeric)');
      await t.run('DROP FUNCTION discount(int)');

      // Rows alike, with an index and what it finds.
      await t.run('CREATE TABLE songs (id int PRIMARY KEY, title text, mood vector(8))');
      await t.run(
        "INSERT INTO songs SELECT g, 'Song ' || g, ('[' || round((sin(g * 12.9898) * 0.9)::numeric, 4) || ',' || round((sin(g * 78.233) * 0.9)::numeric, 4) || ',' || round((sin(g * 37.719) * 0.9)::numeric, 4) || ',' || round((sin(g * 4.1414) * 0.9)::numeric, 4) || ',' || round((sin(g * 93.989) * 0.9)::numeric, 4) || ',' || round((sin(g * 67.345) * 0.9)::numeric, 4) || ',' || round((sin(g * 24.63) * 0.9)::numeric, 4) || ',' || round((sin(g * 51.127) * 0.9)::numeric, 4) || ']')::vector FROM generate_series(1, 14000) g",
      );
      await t.run(
        'CREATE INDEX songs_mood ON songs USING hnsw (mood vector_cosine_ops) WITH (m = 4, ef_construction = 16)',
      );
      await t.run('ANALYZE songs');
      await t.until('its vectors', () => w.hasVectors);
      SimilarPage.show(t.element(find.byType(WorkspaceView)), app, w).ignore();
      await settle();
      final alike = t.state<SimilarPageState>(find.byType(SimilarPage));
      await t.until('a row to begin with', () => alike.of.text.isNotEmpty);
      await alike.find();
      await alike.measure();
      await settle();
      await shot('alike');
      Navigator.of(t.element(find.byType(SimilarPage))).pop();
      await settle();

      // An alert that has gone off, and one that waits.
      for (final (name, sql, value) in [
        ('Orders not sent for a day', 'SELECT 12 AS waiting', '10'),
        ('Clients', 'SELECT count(*) AS clients FROM clients', '100'),
      ]) {
        app.watches.add(
          Watch(
            w: w,
            name: name,
            sql: sql,
            column: sql.contains('waiting') ? 'waiting' : 'clients',
            limit: Limit.above,
            value: value,
            every: const Duration(minutes: 5),
          ),
        );
      }
      await t.until('it goes off', () => app.watches.ringing.isNotEmpty);
      WatchesPage.show(t.element(find.byType(WorkspaceView)), app).ignore();
      await settle();
      await shot('alerts');
      Navigator.of(t.element(find.byType(WatchesPage))).pop();
      await settle();
      for (final x in [...app.watches.all]) {
        app.watches.remove(x);
      }
      await settle();

      // A free model for it, to be downloaded.
      final ollama = await anOllama();
      await app.setAssistant(Assistant(on: true, address: 'http://localhost:${ollama.port}'));
      SettingsPage.show(t.element(find.byType(WorkspaceView)), app, at: 'AI in the editor').ignore();
      await settle();
      await t.until('the models', () => find.textContaining('suits this computer best').evaluate().isNotEmpty);
      await t.ensureVisible(find.text('Another, by its name'));
      await settle();
      await shot('model-download');
      Navigator.of(t.element(find.byType(AssistantSettings))).pop();
      await settle();
      await ollama.close(force: true);

      // Asking an AI: what goes to it is told before it is sent.
      await app.setAssistant(
        const Assistant(on: true, address: 'http://localhost:11434', model: 'a-model-of-your-own'),
      );
      askAi(t.element(find.byType(WorkspaceView)), app, w).ignore();
      await settle();
      await t.enterText(
        find.descendant(of: find.byType(AssistantForm), matching: find.byType(TextField)).first,
        'Which cities have the most clients who ordered this month?',
      );
      await settle();
      await shot('ask-ai');
      Navigator.of(t.element(find.byType(AssistantForm))).pop();
      await settle();
      await app.setAssistant(const Assistant());
      await settle();
      await t.run('SELECT nme FROM customers', phase: 'failed');
      await shot('error');
      t.part.show(0);
      await shot('tables');
      t.part.show(3);
      await shot('log');
      for (final w in [...app.open]) {
        app.close(w);
      }
      await t.pump();
    });
  }
}
