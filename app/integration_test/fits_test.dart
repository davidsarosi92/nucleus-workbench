// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

/// Every page and dialog in windows from small to large, with letters of
/// the usual size and larger: nothing overflows, no button is out of sight.
library;

import 'dart:async';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:integration_test/integration_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:workbench/agents.dart';
import 'package:workbench/alike.dart';
import 'package:workbench/assistant.dart';
import 'package:workbench/cells.dart';
import 'package:workbench/closing.dart';
import 'package:workbench/compare.dart';
import 'package:workbench/connections.dart';
import 'package:workbench/costs.dart';
import 'package:workbench/dashboard.dart';
import 'package:workbench/databases.dart';
import 'package:workbench/design.dart';
import 'package:workbench/diagram.dart';
import 'package:workbench/dictionary.dart';
import 'package:workbench/editing.dart';
import 'package:workbench/export.dart';
import 'package:workbench/files.dart';
import 'package:workbench/finding.dart';
import 'package:workbench/grid.dart';
import 'package:workbench/main.dart';
import 'package:workbench/migrate.dart';
import 'package:workbench/migrations.dart';
import 'package:workbench/model.dart';
import 'package:workbench/notebook.dart';
import 'package:workbench/ollama.dart';
import 'package:workbench/palette.dart';
import 'package:workbench/past.dart';
import 'package:workbench/queries.dart';
import 'package:workbench/reaching.dart';
import 'package:workbench/renaming.dart';
import 'package:workbench/report.dart';
import 'package:workbench/result_chart.dart';
import 'package:workbench/roles.dart';
import 'package:workbench/routines.dart';
import 'package:workbench/schedules.dart';
import 'package:workbench/server.dart';
import 'package:workbench/settings.dart';
import 'package:workbench/similar.dart';
import 'package:workbench/timed.dart';
import 'package:workbench/tour.dart';
import 'package:workbench/types.dart';
import 'package:workbench/updates.dart';
import 'package:workbench/watch.dart';
import 'package:workbench/words.dart';

import 'package:workbench/stepping.dart';

import 'package:workbench/map.dart';

import 'support.dart';

final sizes = [
  Size(320, 568), // the smallest phone
  Size(390, 780),
  // A phone on its side; as low on macOS as a menu in the window leaves it.
  Size(780, Platform.isMacOS ? 350 : 390),
  Size(480, 420), // the smallest window
  Size(700, 480), // letters are a little higher on other systems
  Size(800, 600),
  Size(1240, 820),
];

/// Only those whose name has this in it, to look at one again quickly.
const only = String.fromEnvironment('ONLY');

void main() {
  IntegrationTestWidgetsFlutterBinding.ensureInitialized();
  setUpAll(useOwnFolder);

  testWidgets('everything fits', (t) async {
    addTearDown(t.view.reset);
    addTearDown(t.platformDispatcher.clearTextScaleFactorTestValue);
    t.view.devicePixelRatio = 1;
    t.view.physicalSize = sizes.last;
    forgetPages();
    await t.pumpWidget(const WorkbenchApp());
    await t.pump();
    final app = t.app;
    const long = 'A connection with quite a long name, as people give them';
    for (final n in [long, 'b']) {
      await app.save(
        name: n,
        favourite: n == 'b',
        target: {
          'driver': 'nucleus',
          'host': 'a-rather-long-host-name.of-a-company.example.com',
          'port': 20035,
          'user': 'u', //
        },
      );
    }
    final other = app.scratch('Other');
    await t.until('it', () => other.linkState == 'ready');
    final w = app.scratch(long);
    await t.run('CREATE TABLE a_table_with_a_very_long_name_for_a_narrow_panel (id int PRIMARY KEY, c int)');
    await t.run(
      'INSERT INTO a_table_with_a_very_long_name_for_a_narrow_panel SELECT i, i % 9 FROM generate_series(1, 20000) AS g(i)',
    );
    await t.until('the table', () => w.tables.isNotEmpty);
    await t.run('CREATE TABLE a_table_of_vectors (id int PRIMARY KEY, a_title_that_is_long text, v vector(2))');
    await t.run(
      "INSERT INTO a_table_of_vectors VALUES (1, 'one', '[1,0]'), (2, 'two', '[0,1]'), (3, 'three', '[1,1]')",
    );
    await t.until('its vectors', () => w.hasVectors);
    final vectors = w.tables.firstWhere((t) => t.columns.any((c) => isVector(c.type)));
    final table = w.tables.firstWhere((t) => t != vectors);

    final wrong = <String>{};
    var at = '';
    final before = FlutterError.onError;
    FlutterError.onError = (e) {
      // And where in the code, when it is told.
      final place = RegExp(r'lib/\w+\.dart:\d+').firstMatch('$e')?.group(0) ?? '';
      wrong.add('$at: ${e.exceptionAsString().split('\n').first} $place');
    };

    /// Looks at the window as it is, in every size.
    Future<void> look(String what) async {
      if (!what.contains(only)) return;
      // What it is about may be ready before its page has slid in.
      await t.until('$what in its place', () {
        for (final e in find.byWidgetPredicate((x) => x is ButtonStyleButton || x is IconButton).evaluate()) {
          final route = ModalRoute.of(e);
          if (route != null && route.isCurrent && !(route.animation?.isCompleted ?? true)) return false;
        }
        return true;
      });
      for (final scale in [1.0, 1.5]) {
        t.platformDispatcher.textScaleFactorTestValue = scale;
        for (final size in sizes) {
          at = '$what, ${size.width.round()}×${size.height.round()}, letters ×$scale';
          t.view.physicalSize = size;
          await t.pump();
          await t.pump(const Duration(milliseconds: 20));
          final window = (Offset.zero & size).inflate(0.5);
          // Those that can be scrolled to are in reach; the rest must be seen.
          for (final e in find.byWidgetPredicate((x) => x is ButtonStyleButton || x is IconButton).evaluate()) {
            if (Scrollable.maybeOf(e) != null) continue;
            // A page beneath the one that is looked at slides away while that comes.
            if (ModalRoute.of(e)?.isCurrent == false) continue;
            final box = e.renderObject! as RenderBox;
            final r = box.localToGlobal(Offset.zero) & box.size;
            if (window.expandToInclude(r) != window) {
              final text = find.descendant(of: find.byWidget(e.widget), matching: find.byType(Text)).evaluate();
              wrong.add('$at: ${text.isEmpty ? e.widget : (text.first.widget as Text).data} is out of sight at $r');
            }
          }
        }
      }
      // In the other languages, some of them wordier, where there is least room.
      t.view.physicalSize = sizes.first;
      // Letters are wider on some systems than on others: a tenth more, so that it is seen on each.
      t.platformDispatcher.textScaleFactorTestValue = 1.1;
      for (final l in languages.keys.skip(1)) {
        await speak(l);
        at = '$what, in ${languages[l]}';
        await t.pump();
        await t.pump(const Duration(milliseconds: 20));
      }
      await speak('en');
      t.view.physicalSize = sizes.last;
      t.platformDispatcher.textScaleFactorTestValue = 1;
      await t.pump(const Duration(milliseconds: 250));
    }

    Future<void> dialog(String what, void Function(BuildContext) open, {Future<void> Function()? then}) async {
      final context = t.element(find.byType(Home, skipOffstage: false));
      open(context);
      await t.pump();
      await t.pump(const Duration(milliseconds: 400));
      await then?.call();
      await look(what);
      // A page that asks before it is left is taken away all the same.
      final top = Navigator.of(context, rootNavigator: true);
      if (top.canPop()) top.pop();
      await t.pump();
      await t.pump(const Duration(milliseconds: 400));
    }

    // Given back whatever happens: else the test's own failure is not told.
    try {
      for (final part in [0, 1, 2, 3]) {
        t.part.show(part);
        await look('page, part $part');
      }
      w.sql.text = 'SELECT c, count(*) FROM ${table.sql} WHERE id > 5 GROUP BY c';
      w.explain(measure: true);
      await t.until('the plan', () => !w.running && w.rows > 0);
      t.part.show(2);
      await look('plan');
      w.sql.text = 'SELECT * FROM ${table.sql} WHERE c = 5';
      w.examine();
      await t.until('the findings', () => !w.running && w.rows > 0);
      await look('findings');
      w.follow('SELECT * FROM ${table.sql} WHERE id < 50');
      await t.until('it is live', () => w.live);
      await look('live');
      // As a new connection is made while another is at work.
      await dialog('new connection, one at work', (c) => showConnectionForm(c, app));
      w.stop();
      await t.until('its end', () => !w.running);
      await t.run('SELECT nothing_by_this_name FROM ${table.sql}', phase: 'failed');
      await look('error');
      await t.run('SELECT * FROM ${table.sql}');

      await dialog(
        'new connection, all open and an error',
        (c) => showConnectionForm(c, app),
        then: () async {
          await t.tap(find.text('Encryption and certificates'));
          await t.enterText(find.widgetWithText(TextField, 'Port'), 'x');
          await t.pump(const Duration(milliseconds: 400));
          await t.tap(find.text('Save and connect'));
        },
      );
      await dialog(
        'new connection, other database',
        (c) => showConnectionForm(c, app),
        then: () => t.tap(find.text('Other database')),
      );
      await dialog(
        'new connection, not reached',
        (c) => showConnectionForm(c, app),
        then: () async {
          await t.enterText(find.widgetWithText(TextField, 'Port'), '1');
          await t.tap(find.text('Test connection'));
          await t.until('why not', () => find.byType(NoConnection).evaluate().isNotEmpty);
        },
      );
      await dialog(
        'a saved connection, not reached',
        (c) => openPage(
          c,
          app,
          'Behind a rather long name',
          target: {'driver': 'nucleus', 'host': '127.0.0.1', 'port': 1, 'user': 'u'},
          edit: ({far = false}) {},
        ),
        then: () => t.until('why not', () => find.byType(NoConnection).evaluate().isNotEmpty),
      );
      await dialog('edit connection', (c) => showConnectionForm(c, app, edit: app.saved.first));
      await dialog(
        'a connection through SSH',
        (c) => showConnectionForm(
          c,
          app,
          edit: SavedConnection({
            'id': 'x',
            'name': 'behind a server',
            'favourite': false,
            'target': {
              'driver': 'nucleus',
              'host': '127.0.0.1',
              'port': 20035,
              'user': 'u',
              'ssh': {'host': 'gate.example', 'port': 22, 'user': 'anna', 'key': '/a/rather/long/path/to/some/file'},
            },
          }),
        ),
      );
      await dialog('export', (c) => showExport(c, app, w));
      await dialog(
        'export as SQL',
        (c) => showExport(c, app, w),
        then: () async {
          await t.tap(find.descendant(of: find.byType(ExportForm), matching: find.text('CSV')));
          await t.pump(const Duration(milliseconds: 400));
          await t.tap(find.text('SQL (INSERT)').last);
          await t.pump(const Duration(milliseconds: 400));
        },
      );
      await dialog('backup', (c) => showBackup(c, app, w));
      await dialog(
        'loading a backup',
        (c) => showDialog<void>(
          context: c,
          builder: (_) => RestoreForm(w, '/a/folder/a-backup-with-quite-a-long-name-as-people-give-them.sql.gz', {
            'about': {'what': 'all', 'schemas': <String>[]},
            'tables': [
              for (final n in [table.name, 'b'])
                {
                  'schema': '',
                  'name': n,
                  'rows': 123456789,
                  'there': true,
                  'differs': ['c is integer, in the backup character varying(200)', 'd is not there'],
                },
            ],
          }),
        ),
      );
      final rowsFile = File(
        '${Directory.systemTemp.createTempSync('wb-fit').path}/some-rows-with-quite-a-long-name.csv',
      )..writeAsStringSync('id;a_name_of_a_column_that_is_long;b\n1;a value that is long too, and goes on and on;2\n');
      for (final into in [null, table]) {
        await dialog(
          into == null ? 'an import' : 'an import into a table',
          (c) => showDialog<void>(
            context: c,
            builder: (_) => ImportForm(w, rowsFile.path, table: into),
          ),
          then: () => t.until('a look', () => t.state<ImportFormState>(find.byType(ImportForm)).looked != null),
        );
      }
      final never = Completer<void>();
      await dialog(
        'a backup under way',
        (c) => showDialog<void>(context: c, builder: (_) => JobDialog(Job('Backing up $long'), never.future)),
      );
      w.setFile(SqlFile('/a/folder/a-file-with-quite-a-long-name-as-people-give-them.sql', 'x'));
      w.sql.text = 'y';
      await look('page of a file');
      await dialog('closing a file', (c) => closeSql(c, app, w));
      w.setFile(null);
      w.sql.text = 'SELECT * FROM ${table.sql} WHERE id = :id AND c IN (:some) AND :a_day_with_a_long_name > :b';
      await t.pump();
      w.executeEditor();
      await look('values asked for');
      await dialog('a query kept', (c) => showQueryForm(c, app, w));
      await app.saveQuery(
        SavedQuery(name: long, tags: ['one', 'another'], sql: w.sql.text, params: [for (final p in w.params) p.json]),
      );
      t.part.show(0);
      await t.pump();
      t.state<SidePanelState>(find.byType(SidePanel)).show(1);
      await look('queries');
      t.state<SidePanelState>(find.byType(SidePanel)).show(0);
      t.part.show(1);
      w.sql.clear();
      for (final i in [1, 2, 3]) {
        await t.run('SELECT id FROM ${table.sql} WHERE c = $i');
      }
      await t.until('the offer', () => w.offer != null);
      t.part.show(1);
      await look('an offer');
      await dialog('an offer taken', (c) => showQueryForm(c, app, w, offer: w.offer));
      await t.run('SELECT * FROM ${table.sql}');
      w.sql.text = 'SELECT * FROM ${table.sql}; SELECT 1; SELECT c, count(*) FROM ${table.sql} GROUP BY c';
      w.executeAll();
      await t.until('the three', () => !w.running && w.results.length == 3 && w.ended.length == 3);
      w.pin(w.results.first.run);
      w.place(w.results.first.run, first: true);
      t.part.show(2);
      await look('two results');
      w.pin(w.results.first.run);
      await t.run('SELECT * FROM ${table.sql}');
      w.toggleFilter(w.run!);
      w.setCell(w.run!, 0, 1, '7');
      w.toggleDeleted(w.run!, 1);
      w.addRow(w.run!);
      t.part.show(2);
      await look('rows changed and looked for');
      await dialog('a value changed', (c) => showValue(c, w, w.run!, 0, 1));
      await dialog('a cell’s menu', (_) {
        final grid = t.element(find.byType(DataGrid).first);
        final at = (grid.findRenderObject()! as RenderBox).localToGlobal(const Offset(120, 60));
        showCellMenu(grid, w, w.run!, at, (0, 1), CellRange((0, 1), (0, 1))).ignore();
      });
      await dialog('changes looked over', (c) {
        w.setCell(w.run!, w.rowsOf(w.run), 0, '123456');
        lookOver(c, w, w.run!).ignore();
      });
      await dialog('asked before it is run', (_) => w.execute('DELETE FROM ${table.sql}'));
      w.discardEdits(w.run!);
      w.toggleFilter(w.run!);
      await t.run('BEGIN');
      await look('a transaction open');
      await t.run('ROLLBACK');
      await t.run('SELECT * FROM ${table.sql}');
      w.sql.text = 'SELECT c, c, c FROM ${table.sql} WHERE c = 5';
      w.sql.look('c');
      t.part.show(1);
      await look('looking for something');
      w.sql.look(null);
      await t.run('CREATE MATERIALIZED VIEW a_view_with_quite_a_long_name_for_a_panel AS SELECT 1 AS one');
      t.part.show(0);
      await t.pump();
      await t.tap(find.textContaining(RegExp(r'^(Materialized v|V)iews,')));
      await t.until('the view', () => find.textContaining('a_view_with').evaluate().isNotEmpty);
      await look('objects');
      await t.tap(find.textContaining(RegExp(r'^(Materialized v|V)iews,')));
      await t.run('DROP MATERIALIZED VIEW a_view_with_quite_a_long_name_for_a_panel');
      final like = app.scratch('Another with quite a long name');
      await t.until('it', () => like.linkState == 'ready');
      app.show(w);
      await t.pump();
      await dialog(
        'schemas compared',
        (c) => ComparePage.show(c, app, w),
        then: () async {
          await t.tap(find.text('Compare'));
          final page = t.state<ComparePageState>(find.byType(ComparePage));
          await t.until('the differences', () => !page.busy && page.found != null, told: () => '${page.error}');
          await page.choose(table.name, true);
        },
      );
      app.close(like);
      await t.pump();
      for (final c in [...app.saved]) {
        await app.save(id: c.id, name: c.name, favourite: c.favourite, target: {...c.target, 'agents': 'ask'});
      }
      await app.save(
        name: 'For agents, a name that is long too',
        favourite: false,
        target: {'driver': 'local', 'path': ':memory:for-agents', 'agents': 'ask', 'mark': 'production'},
      );
      await app.agents.turn(true, port: 0);
      expect(app.agents.trouble, isNull);
      final asked = agent(app.agents, 'execute', {
        'connection': 'For agents, a name that is long too',
        'sql': 'DROP TABLE IF EXISTS a_table_with_a_very_long_name_for_a_narrow_panel;\nDELETE FROM b',
        'why': 'A reason that goes on for longer than one line of a telephone, as reasons often do.',
      });
      await t.until('the request', () => app.agents.waiting.isNotEmpty);
      await look('an agent asks');
      await dialog('agents', (c) => AgentsPage.show(c, app));
      await dialog(
        'an agent refused',
        (c) => AgentsPage.show(c, app),
        then: () async {
          await t.ensureVisible(find.text('Refuse…'));
          await t.pump();
          await t.tap(find.text('Refuse…'));
          await t.pump();
        },
      );
      app.agents.answer(app.agents.waiting.first['id'] as String, false);
      await asked;
      await app.agents.turn(false);
      await dialog('as it was', (c) => showPast(c, w, table));
      await t.run('CREATE TABLE a_table_with_other_rows (id int PRIMARY KEY, c int)');
      await t.run('INSERT INTO a_table_with_other_rows SELECT i, i % 7 FROM generate_series(3, 40) AS g(i)');
      await t.run('CREATE VIEW a_view_of_other_rows AS SELECT id FROM a_table_with_other_rows');
      await t.until('the other table', () => w.tables.any((t) => t.name == 'a_table_with_other_rows'));
      await dialog(
        'rows compared',
        (c) => RowsPage.show(c, app, w, w.tables.firstWhere((t) => t.name == 'a_table_with_other_rows')),
        then: () async {
          final page = t.state<RowsPageState>(find.byType(RowsPage));
          page
            ..like = w
            ..other = w.tables.firstWhere((x) => x.sql == table.sql);
          await page.compare();
          await t.until('what differs', () => page.rows.isNotEmpty);
        },
      );
      await dialog(
        'renamed everywhere',
        (c) => RenamePage.show(c, app, w, w.tables.firstWhere((t) => t.name == 'a_table_with_other_rows')),
        then: () async {
          final page = t.state<RenamePageState>(find.byType(RenamePage));
          page.name.text = 'another_name_that_is_rather_long';
          await page.look();
          await t.until('what speaks of it', () => page.found != null);
        },
      );
      await t.run(
        r'''CREATE FUNCTION a_routine_with_a_rather_long_name(an_argument_of_it int) RETURNS int LANGUAGE plpgsql AS $$
DECLARE
  a_variable_with_a_long_name text := repeat('long ', 40);
BEGIN
  RAISE NOTICE '%', a_variable_with_a_long_name;
  RETURN an_argument_of_it;
END $$''',
      );
      await dialog(
        'a routine step by step',
        (c) => SteppingPage.show(c, app, w, {
          'word': 'FUNCTION',
          'name': 'a_routine_with_a_rather_long_name(integer)',
          'path': 'a_routine_with_a_rather_long_name(integer)',
          'id': 'a_routine_with_a_rather_long_name(integer)',
        }, 'SELECT a_routine_with_a_rather_long_name(1)'),
        then: () async {
          final page = t.state<SteppingPageState>(find.byType(SteppingPage));
          await t.until('its steps', () => page.steps.isNotEmpty || page.error != null);
          expect(page.error, null);
          page
            ..into()
            ..into();
        },
      );
      await t.run('DROP FUNCTION a_routine_with_a_rather_long_name(int)');
      await t.run('DROP VIEW a_view_of_other_rows');
      await t.run('DROP TABLE a_table_with_other_rows');
      await dialog(
        'a query built',
        (c) => BuilderPage.show(c, app, w),
        then: () async {
          final page = t.state<BuilderPageState>(find.byType(BuilderPage));
          page.add([table, vectors]);
          page.toggle(0, 'id');
          page.toggle(1, 'a_title_that_is_long');
          page.change(() => page.asked.conditions.add({'table': 0, 'column': 'id', 'is': 'more', 'value': '5'}));
        },
      );
      await dialog(
        'a query built, one of its conditions',
        (c) => BuilderPage.show(c, app, w),
        then: () async {
          unawaited(t.state<BuilderPageState>(find.byType(BuilderPage)).condition());
        },
      );
      Navigator.of(t.element(find.byType(BuilderPage))).pop();
      await t.pumpUntilSettled();
      await dialog(
        'a text in every table',
        (c) => FindPage.show(c, app, w),
        then: () async {
          await t.enterText(find.widgetWithText(TextField, 'What to look for'), 'one');
          await t.pump();
          final page = t.state<FindPageState>(find.byType(FindPage));
          await page.find();
          await t.until('what is found', () => page.found != null);
        },
      );
      await dialog('what the data means', (c) => DictionaryPage.show(c, w, table: table));
      await dialog(
        'anything found',
        (c) => showPalette(c, app),
        then: () => t.enterText(find.descendant(of: find.byType(Palette), matching: find.byType(TextField)), 'a'),
      );
      await dialog('what the statements cost', (c) => CostsPage.show(c, app, w));
      await dialog(
        'a statement and its cost',
        (c) => CostsPage.show(c, app, w),
        then: () async {
          final page = t.state<CostsViewState>(find.byType(CostsView));
          await t.until('its figures', () => page.shown.isNotEmpty);
          page.tell(page.shown.first, page.shown).ignore();
          await t.pump();
          await t.pump(const Duration(milliseconds: 400));
        },
      );
      // The page under it.
      Navigator.of(t.element(find.byType(Home, skipOffstage: false)), rootNavigator: true).pop();
      await t.pump();
      await t.pump(const Duration(milliseconds: 400));
      await t.run('SELECT c AS a_column_with_quite_a_long_name, count(*) AS n FROM ${table.sql} GROUP BY c ORDER BY c');
      w.toggleChart(w.run!);
      t.part.show(2);
      await look('a chart of a result');
      w.toggleChart(w.run!);
      await t.run(
        "SELECT * FROM (VALUES ('a kind with a rather long name of its own', 47.5, 19.0, repeat('long ', 60)), "
        "('another', 46.2, 20.1, 'x'), ('a third', 46.0, 18.2, 'y'), ('nowhere', NULL, NULL, 'z')) "
        "AS t(a_column_with_quite_a_long_name, latitude, longitude, note)",
      );
      w.toggleMap(w.run!);
      t.part.show(2);
      await t.until('its places', () {
        final m = find.byType(ResultMap).evaluate();
        return m.isNotEmpty && t.state<ResultMapState>(find.byType(ResultMap)).places == 3;
      });
      await t.state<ResultMapState>(find.byType(ResultMap)).colourBy(0);
      t.state<ResultMapState>(find.byType(ResultMap)).choose(0);
      await look('a result on a map');
      w.toggleMap(w.run!);
      await t.run('SELECT * FROM ${table.sql}');
      await dialog('joined with others', (c) => showGather(c, app, w));
      await dialog('copy tables', (c) => showMigrate(c, app, w));
      await t.enterText(find.byWidgetPredicate((x) => x is TextField && x.controller == w.sql), 'SELECT 1 AS one');
      await app.setAssistant(const Assistant(on: true, address: 'http://localhost:1', model: 'a-model-of-ones-own'));
      await t.pump();
      await look('with an AI to ask');
      await dialog('asking an AI', (c) => askAi(c, app, w));
      await dialog(
        'why it failed',
        (c) => askAi(c, app, w, failed: (sql: 'SELECT nme FROM customers', error: 'there is no column nme')),
      );
      await dialog(
        'rows alike',
        (c) => SimilarPage.show(c, app, w, vectors),
        then: () async {
          final page = t.state<SimilarPageState>(find.byType(SimilarPage));
          await t.until('a row to begin with', () => page.of.text.isNotEmpty);
          page.reached = [Reach(10, 0.812, 0.51), Reach(40, 0.98, 1.2), Reach(320, 1, 7.4), Reach(null, 1, 125)];
          await page.find();
          expect(page.error, isNull);
        },
      );
      await dialog(
        'a notebook',
        (c) => NotebookPage.show(c, app, w),
        then: () async {
          final page = t.state<NotebookPageState>(find.byType(NotebookPage));
          page.cells[1].text.text =
              'SELECT c AS a_column_with_quite_a_long_name, count(*) AS n FROM ${table.sql} GROUP BY c ORDER BY c';
          await page.run(page.cells[1]);
          expect(page.cells[1].error, isNull);
          page.cells[1].plan = ChartPlan.guess(page.cells[1].answer!.columns);
          page.cells.add(Cell(w.conn, sql: false, text: 'Words')..open = true);
          await t.pump();
        },
      );
      await dialog('the settings of the AI', (c) => SettingsPage.show(c, app, at: 'AI in the editor'));
      final ollama = await anOllama();
      await app.setAssistant(Assistant(on: true, address: 'http://localhost:${ollama.port}'));
      await dialog(
        'a model to download',
        (c) => SettingsPage.show(c, app, at: 'AI in the editor'),
        then: () => t.until('the models', () => find.byType(ModelDownloads).evaluate().isNotEmpty),
      );
      app.pull.start(app, offered.last.name);
      await t.until('some of it', () => app.pull.done > 0);
      await dialog(
        'a model on its way',
        (c) => SettingsPage.show(c, app, at: 'AI in the editor'),
        then: () => t.until('the models', () => find.byType(ModelDownloads).evaluate().isNotEmpty),
      );
      app.pull.stop();
      await ollama.close(force: true);
      await app.setAssistant(const Assistant());
      await dialog(
        'a new alert',
        (c) => askWatch(c, app, w),
        then: () => t.until('what it gives', () => find.byType(DropdownButtonFormField<Limit>).evaluate().isNotEmpty),
      );
      final watch = Watch(
        w: w,
        name: 'Orders that nobody has looked at for days',
        sql: 'SELECT 5 AS n',
        column: 'n',
        limit: Limit.above,
        value: '2',
      );
      app.watches.add(watch);
      await t.until('it rings', () => watch.rings);
      await look('an alert');
      await dialog('alerts', (c) => WatchesPage.show(c, app));
      app.watches.remove(watch);
      await dialog('test data', (c) => showSeed(c, app, w, table: table));
      await dialog(
        'a data check',
        (c) => showQuality(c, app, w, table),
        then: () async {
          await t.until('what is odd', () => find.byType(QualityPage).evaluate().isNotEmpty);
          await t.pumpUntilSettled();
        },
      );
      final board = await Board.read(w);
      board.tiles.addAll([
        BoardTile(title: 'Orders that nobody has looked at for days', sql: 'SELECT 123456789 AS n'),
        BoardTile(title: 'By day', sql: 'SELECT g AS day, g * 3 AS n FROM generate_series(1, 9) g'),
        BoardTile(title: 'Wrong', sql: 'SELECT nothing_of_this_name FROM nowhere_to_be_found'),
      ]);
      await board.write(w);
      await dialog(
        'a dashboard',
        (c) => DashboardPage.show(c, app, w),
        then: () => t.until('its answers', () => t.state<DashboardPageState>(find.byType(DashboardPage)).asked != null),
      );
      final timed = Timed(w: w, name: 'Everything of the shop, at night', folder: Directory.systemTemp.path)
        ..error = 'There is no room left on the device, or it is not there any more';
      app.timed.add(timed);
      await dialog('what is scheduled', (c) => TimedPage.show(c, app));
      app.timed.remove(timed);
      await dialog(
        'a scheduled report',
        (c) => showDialog<void>(
          context: c,
          builder: (_) => TimedForm(app, w, report: '', name: 'Dashboard'),
        ),
      );
      await dialog('a report', (c) => showDialog<void>(context: c, builder: (_) => const ReportForm('Dashboard')));
      await dialog('a scheduled backup', (c) => showDialog<void>(context: c, builder: (_) => TimedForm(app, w)));
      await dialog(
        'a scheduled export',
        (c) => showDialog<void>(
          context: c,
          builder: (_) => TimedForm(app, w, sql: 'SELECT * FROM orders'),
        ),
      );
      await dialog('migrations', (c) => MigrationsPage.show(c, app, w));
      await dialog('a migration saved', (c) => saveMigration(c, w, 'SELECT 1', down: () async => ''));
      await dialog(
        'copied',
        (c) => showMigrate(c, app, w),
        then: () async {
          await t.tap(find.text('Copy'));
          await t.until('the report', () => t.state<MigrateFormState>(find.byType(MigrateForm)).report != null);
        },
      );
      for (final name in ['Columns', 'Indexes', 'Relations', 'Checks']) {
        await dialog(
          'a table changed, $name',
          (c) => DesignPage.show(c, app, w, table: table.name),
          then: () async {
            await t.until('the table read', () => t.state<DesignPageState>(find.byType(DesignPage)).draft != null);
            await t.pump();
            await t.tap(find.textContaining(name).first);
            await t.pump(const Duration(milliseconds: 400));
            if (name != 'Columns') {
              await t.tap(
                find.text('Add ${name.substring(0, name.length - (name == 'Indexes' ? 2 : 1)).toLowerCase()}'),
              );
            }
            await t.pump(const Duration(milliseconds: 300));
          },
        );
      }
      await dialog(
        'diagram',
        (c) => DiagramPage.show(c, app, w),
        then: () async {
          final page = t.state<DiagramPageState>(find.byType(DiagramPage));
          await t.until('the drawing', () => page.drawing != null);
          page.go(table.name);
        },
      );
      await dialog(
        'diagram, schemas to show',
        (c) => DiagramPage.show(c, app, w),
        then: () async {
          final page = t.state<DiagramPageState>(find.byType(DiagramPage));
          await t.until('the drawing', () => page.drawing != null);
          w.schemas = ['public', for (var i = 0; i < 14; i++) 'a_schema_with_a_rather_long_name_$i'];
          page.chooseSchemas().ignore();
          await t.until('the choice', () => find.byType(CheckboxListTile).evaluate().isNotEmpty);
          w.schemas = [];
        },
      );
      Navigator.of(t.element(find.byType(Home, skipOffstage: false)), rootNavigator: true).pop();
      await t.pump(const Duration(milliseconds: 500));
      DesignerPageState designer() => t.state<DesignerPageState>(find.byType(DesignerPage));
      await dialog('designer, empty', (c) => DesignerPage.show(c, app, w));
      await dialog(
        'designer, tables to take',
        (c) => DesignerPage.show(c, app, w),
        then: () async {
          designer().take().ignore();
          await t.until('the question', () => find.text('All of them').evaluate().isNotEmpty);
          await t.pump(const Duration(milliseconds: 400));
        },
      );
      Navigator.of(t.element(find.byType(Home, skipOffstage: false)), rootNavigator: true).pop();
      await t.pump(const Duration(milliseconds: 500));
      Plan drawn() {
        final a = PlanTable({
          'name': table.name,
          'columns': [
            {'name': 'a_field_with_a_long_name_too', 'type_name': 'timestamp with time zone'},
          ],
          'key': ['a_field_with_a_long_name_too'],
        }, Offset.zero);
        final b = PlanTable({'name': 'b', 'key': <String>[]}, const Offset(500, 200));
        final p = Plan('nucleus', [a, b]);
        p.refer(b, a);
        return p;
      }

      for (final (what, column, act) in [
        ('a table chosen', null, null),
        ('a field chosen', 'a_field_with_a_long_name_too', null),
        ('a table to be tapped', null, 'Refers to…'),
        ('a field typed', 'a_field_with_a_long_name_too', 'Rename, retype'),
      ]) {
        await dialog(
          'designer, $what',
          (c) => DesignerPage.show(c, app, w, plan: drawn()),
          then: () async {
            await t.pump(const Duration(milliseconds: 300));
            final paper = t.getTopLeft(find.byType(DesignerPage)) + const Offset(0, kToolbarHeight);
            await t.tapAt(paper + designer().on(table.name, column) + const Offset(30, 0));
            await t.pump(const Duration(milliseconds: 100));
            expect(designer().chosen?.name, table.name);
            if (act != null) await t.tap(find.text(act));
            await t.pump(const Duration(milliseconds: 100));
          },
        );
      }
      await dialog(
        'designer, a type being chosen',
        (c) => DesignerPage.show(c, app, w, plan: drawn()),
        then: () async {
          await t.pump(const Duration(milliseconds: 300));
          designer().addTable(const Offset(0, 300));
          await t.pump(const Duration(milliseconds: 100));
          final line = find.descendant(of: find.byType(DesignerPage), matching: find.byType(TextField));
          await t.enterText(line, 'with_a_type');
          await t.testTextInput.receiveAction(TextInputAction.done);
          await t.pump(const Duration(milliseconds: 100));
          await t.enterText(line, 'since ');
          await t.pump(const Duration(milliseconds: 300));
          expect(find.byType(TypeList), findsOneWidget);
        },
      );
      await dialog(
        'designer, a relation chosen',
        (c) => DesignerPage.show(c, app, w, plan: drawn()),
        then: () async {
          await t.pump(const Duration(milliseconds: 300));
          designer().line = 0;
          designer().change(() {});
          await t.pump();
          // Beside the paper, or where there is no room on a sheet.
          if (find.text(tr('Properties…')).evaluate().isNotEmpty) {
            await t.tap(find.text(tr('Properties…')));
            await t.pump(const Duration(milliseconds: 400));
          }
          expect(find.text(tr('Turn it round')), findsOneWidget);
        },
      );
      // A view among them, in schemas with a frame each.
      Plan several() {
        final p = drawn();
        p.tables.add(
          PlanTable({
            'name': 'a_view_with_quite_a_long_name',
            'sql': 'SELECT * FROM ${table.name}',
          }, const Offset(500, 400)),
        );
        return p..spread(['public', 'another_schema_with_a_long_name'], 'public');
      }

      await dialog(
        'designer, a view chosen, in several schemas',
        (c) => DesignerPage.show(c, app, w, plan: several()),
        then: () async {
          await t.pump(const Duration(milliseconds: 300));
          final paper = t.getTopLeft(find.byType(DesignerPage)) + const Offset(0, kToolbarHeight);
          await t.tapAt(paper + designer().on('a_view_with_quite_a_long_name') + const Offset(30, 0));
          await t.pump(const Duration(milliseconds: 300));
          expect(find.text(tr('Its query…')), findsOneWidget);
        },
      );
      for (final (what, ask) in [
        ('a view written', (DesignerPageState p) => p.query(p.plan.views.first)),
        ('its schemas', (DesignerPageState p) => p.chooseSchemas()),
      ]) {
        await dialog(
          'designer, $what',
          (c) => DesignerPage.show(c, app, w, plan: several()),
          then: () async {
            await t.pump(const Duration(milliseconds: 300));
            ask(designer()).ignore();
            await t.pump(const Duration(milliseconds: 400));
            expect(find.byType(AlertDialog), findsOneWidget);
          },
        );
        Navigator.of(t.element(find.byType(Home, skipOffstage: false)), rootNavigator: true).pop();
        await t.pump(const Duration(milliseconds: 500));
      }
      Routine routine(String word, {bool? on}) => Routine({
        'word': word,
        'name': 'a_routine_with_quite_a_long_name(integer, timestamp with time zone)',
        'table': on == null ? '' : table.name,
        'path': 'a_routine_with_quite_a_long_name(integer, timestamp with time zone)',
        'id': '1$word',
        'broken': on == null,
        'returns': on == null ? 'TABLE(a integer, b timestamp with time zone)' : '',
        'language': 'plpgsql',
        'definer': true,
        'comment': 'What it is for, said by whoever made it in more words than a line has room for.',
        'args': [
          for (final n in on == null ? ['how_many_of_them', 'since_when_they_are_counted'] : <String>[])
            {'name': n, 'type_name': 'timestamp with time zone', 'mode': 'in', 'optional': n.startsWith('s')},
        ],
        'on': on,
        'fires': on == null
            ? null
            : {
                'moment': 'before',
                'events': ['insert', 'update of a_field_with_a_long_name', 'delete'],
                'each_row': true,
                'when': 'new.a_field_with_a_long_name > 1000',
                'calls': 'a_function_with_a_long_name',
              },
        'callable': on == null,
      });
      await dialog(
        'functions and triggers',
        (c) => RoutinesPage.show(c, app, w),
        then: () async {
          final page = t.state<RoutinesPageState>(find.byType(RoutinesPage));
          await t.until('them', () => page.all != null);
          page.all = [routine('FUNCTION'), routine('TRIGGER', on: true), routine('EVENT TRIGGER', on: false)];
          await t.tap(find.widgetWithText(ChoiceChip, tr('All')));
          await t.pump(const Duration(milliseconds: 300));
          expect(find.byType(Switch), findsWidgets);
        },
      );
      await dialog(
        'a function run',
        (c) => showDialog<void>(context: c, builder: (_) => CallForm(w, routine('FUNCTION'))),
      );
      await dialog(
        'a trigger made',
        (c) => showDialog<void>(
          context: c,
          builder: (_) => TriggerForm(
            w,
            functions: const ['a_function_with_a_long_name'],
            can: const {
              'moments': ['before', 'after', 'instead of'],
              'events': ['insert', 'update', 'delete', 'truncate'],
              'many': true,
              'statement': true,
              'row': true,
              'when': true,
              'calls': true,
            },
          ),
        ),
      );
      await dialog(
        'schedules',
        (c) => SchedulesPage.show(c, app, w),
        then: () async {
          final page = t.state<SchedulesPageState>(find.byType(SchedulesPage));
          await t.until('them', () => page.all != null || page.error != null);
          page.show(trouble: 'asleep', [
            for (final (on, result) in [(true, 'failed'), (false, '')])
              Schedule({
                'name': 'a_schedule_with_quite_a_long_name_$on',
                'id': '$on',
                'when': {'how': 'every', 'count': 15, 'unit': 'quarter', 'from': ''},
                'sql': 'DELETE FROM ${table.name} WHERE a_field_with_a_long_name < now()',
                'on': on,
                'state': '',
                'comment': 'What it is for, said by whoever made it in more words than a line has room for.',
                'zone': 'America/Argentina/Buenos_Aires',
                'last': '2026-12-26 03:00:00',
                'next': on ? '2026-12-27 03:00:00' : '',
                'result': result,
                'running': on ? '2026-12-27 03:00:00' : '',
                'finer': {'branch': 'a_branch_with_quite_a_long_name', 'skip': true, 'limit': '600000ms'},
              }),
          ]);
          await t.pump(const Duration(milliseconds: 300));
          expect(find.byType(Switch), findsWidgets);
        },
      );
      for (final how in ['cron', 'every', 'once', 'span']) {
        await dialog(
          'a schedule made: $how',
          (c) => showDialog<void>(
            context: c,
            builder: (_) => ScheduleForm(
              w,
              zone: 'GMT',
              can: const {
                'cron': true,
                'once': true,
                'units': ['day', 'quarter'],
                'from': true,
                'comment': true,
                'history': true,
                'zone': true,
                'finer': true,
                'run': true,
              },
              of: Schedule({
                'name': 'a_schedule_with_quite_a_long_name',
                'id': '1',
                'when': switch (how) {
                  'cron' => {'how': how, 'line': '*/15 2-4 * * mon-fri'},
                  'once' => {'how': how, 'at': '2027-01-31 03:00:00'},
                  'span' => {'how': how, 'text': '3 days 04:05:06'},
                  _ => {'how': how, 'count': 15, 'unit': 'quarter', 'from': '2027-01-31 03:00:00'},
                },
                'sql': 'DELETE FROM ${table.name} WHERE a_field_with_a_long_name < now()',
                'on': true,
                'comment': 'what for',
                'zone': 'America/Argentina/Buenos_Aires',
                'finer': {'branch': 'a_branch_with_quite_a_long_name', 'skip': true, 'limit': '600000ms'},
              }),
            ),
          ),
        );
      }
      await dialog(
        'a diagram applied',
        (c) => ComparePage.apply(c, app, w, drawn().drawing),
        then: () async {
          final page = t.state<ComparePageState>(find.byType(ComparePage));
          await t.until('the look', () => !page.busy && page.found != null, told: () => '${page.error}');
        },
      );
      await t.run('CREATE ROLE a_role_with_quite_a_long_name_for_a_window WITH LOGIN');
      ServerPageState page() => t.state<ServerPageState>(find.byType(ServerPage));
      for (final part in [null, 'Load', 'Sessions', 'Users and roles', 'Statements', 'Audit log']) {
        await dialog(
          'server, ${part ?? 'its parts'}',
          (c) => ServerPage.show(c, app, w),
          then: () async {
            await t.until('the load', () => page().server.history.length > 5);
            // As where one waits for another.
            page().server.sessions = [
              {'id': '12', 'user_name': 'u', 'app': long, 'state': 'idle in transaction', 'txn_seconds': '900'},
              {'id': '13', 'user_name': 'u', 'state': 'active', 'blocked_by': '12', 'statement': 'SELECT $long'},
            ];
            page().server.admin!['end'] = page().server.admin!['cancel'] = page().server.admin!['statements'] = true;
            page().go(part);
            await t.pump(const Duration(milliseconds: 300));
          },
        );
      }
      await dialog(
        'a user',
        (c) => ServerPage.show(c, app, w),
        then: () async {
          await t.until('the server', () => page().server.admin != null);
          final name = find.descendant(of: find.byType(RolesView), matching: find.textContaining('a_role_with'));
          page().go('Users and roles');
          await t.pump();
          await t.until('it', () => name.evaluate().isNotEmpty);
          await t.tap(name.first);
          await t.pump();
          await t.pump(const Duration(milliseconds: 500));
          await t.until('its rights', () => find.text('Rights').evaluate().isNotEmpty);
        },
      );
      if (find.byType(ServerPage).evaluate().isNotEmpty) {
        // As a PostgreSQL has them.
        final can = {
          for (final k in ['owner', 'limit', 'rename', 'enter', 'open', 'apart', 'force']) k: true,
        };
        final one = {
          'name': long,
          'owner': long,
          'current': false,
          'enter': true,
          'bytes': 7 << 30,
          'connections': 12,
          'limit': 100,
        };
        final server = page().server;
        for (final d in [null, one]) {
          await dialog(
            d == null ? 'a new database' : 'a database',
            (c) =>
                Navigator.of(c).push(MaterialPageRoute<void>(builder: (_) => DatabasePage(server, can, d, const []))),
            then: () async {
              if (d == null) await t.tap(find.byType(ChoiceChip).last);
              await t.pump(const Duration(milliseconds: 300));
            },
          );
        }
        await dialog(
          'rights',
          (c) => showDialog<void>(
            context: c,
            builder: (_) => RightsForm(
              long,
              w.tables,
              const ['SELECT', 'INSERT', 'UPDATE', 'DELETE', 'REFERENCES'],
              schema: '',
              whole: true,
            ),
          ),
        );
        Navigator.of(t.element(find.byType(ServerPage))).pop();
        await t.pump();
        await t.pump(const Duration(milliseconds: 400));
      }
      await dialog('settings', (c) => SettingsPage.show(c, app));
      // A newer version: offered, on its way, to be had by hand, failed.
      final u = app.updates;
      for (final (step, byHand, error) in [
        (UpdateStep.offered, null, null),
        (UpdateStep.coming, null, null),
        (UpdateStep.ready, null, null),
        (UpdateStep.offered, 'a folder of someone else cannot be written', 'The server answered 403.'),
      ]) {
        u
          ..version = '10.20.30'
          ..step = step
          ..byHand = byHand
          ..error = error
          ..done = 12345678
          ..total = 98765432;
        await u.setOn(true);
        await t.pump();
        await look('an update, ${step.name}');
        await dialog('about, ${step.name}', (c) => SettingsPage.show(c, app, at: 'About'));
      }
      u
        ..version = null
        ..error = null
        ..byHand = null
        ..step = UpdateStep.none;
      await u.setOn(true);
      for (final name in ['Quick export', 'Queries', 'Drivers']) {
        await dialog('settings, $name', (c) => SettingsPage.show(c, app), then: () => t.tap(find.text(name).last));
      }
      // Lost, connecting: the status bar with its ways out.
      app.connect('gone', target: {'driver': 'nucleus', 'host': '127.0.0.1', 'port': 1, 'user': 'u'});
      await t.until('the failure', () => t.workspace.linkState == 'lost');
      await look('lost');
      await Tour.start(app);
      await t.until('the tour', () => t.workspace.linkState == 'ready');
      t.workspace.executeAll();
      await t.until('its step', () => !t.workspace.running);
      for (final part in [1, 2]) {
        t.part.show(part);
        await look('tour, part $part');
      }
      app.show(null);
      t.app.held = [
        for (var i = 0; i < 2; i++)
          {
            'name': 'A connection with a rather long name',
            'target': {
              'driver': 'nucleus',
              'host': 'database.example.com',
              'port': 20035,
              'user': 'u',
              'database': 'd',
            },
            'locked': true,
            'sql': 'SELECT * FROM somewhere;\n' * 5,
          },
      ];
      t.app.changed();
      await t.pumpUntilSettled();
      await look('connections');
      await t.tap(find.byTooltip(tr('Discard')));
      await t.pumpUntilSettled();
      await look('pages of the last time discarded');
      await t.tap(find.widgetWithText(FilledButton, tr('Discard')));
      await t.pumpUntilSettled();
      // With a statement at work, and others that wait for it.
      other.sql.text =
          'SELECT count(*) FROM generate_series(1, 100000000000) AS a_long_name_for_the_rows; SELECT 1; SELECT 2';
      other.executeAll();
      await t.pump();
      await t.tap(find.descendant(of: find.byType(ConnectionsPage), matching: find.text('Other')));
      await t.pump(const Duration(milliseconds: 300));
      await look('a session opened');
      other.stop();
      await t.until('its end', () => !other.running);
      // What is asked before something is lost.
      app.show(other);
      await t.run('BEGIN');
      await dialog('closing a transaction', (c) => closePage(c, app, other));
    } catch (_) {
      printOnFailure('It was looking at: $at\n${wrong.join('\n')}');
      rethrow;
    } finally {
      FlutterError.onError = before;
    }
    for (final w in [...app.open]) {
      app.close(w);
    }
    await t.pump();
    expect(wrong, isEmpty, reason: '\n${wrong.join('\n')}');
  });
}
