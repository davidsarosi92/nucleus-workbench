// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

// Reports as PDF: of a notebook and of a dashboard, and those made by
// themselves. With --dart-define=REPORTS=<folder> they are left there.

import 'dart:convert';
import 'dart:io';
import 'dart:ui' as ui;

import 'package:flutter_test/flutter_test.dart';
import 'package:integration_test/integration_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:workbench/chart.dart';
import 'package:workbench/dashboard.dart';
import 'package:workbench/main.dart';
import 'package:workbench/model.dart';
import 'package:workbench/notebook.dart';
import 'package:workbench/report.dart';
import 'package:workbench/result_chart.dart';
import 'package:workbench/timed.dart';

import 'support.dart';

const _left = String.fromEnvironment('REPORTS');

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

  int pages(List<int> pdf) => RegExp(r'/Type\s*/Page\b(?!s)').allMatches(latin1.decode(pdf)).length;

  testWidgets('a report of a notebook, of a dashboard, and one made by itself', (t) async {
    await start(t);
    final app = t.app;
    final w = await open(t, 'reported');
    await t.run('CREATE TABLE sold (id int PRIMARY KEY, city text, n int, price numeric, note text)');
    await t.run(
      "INSERT INTO sold SELECT i, (ARRAY['Pécs','Győr','Szeged','Ősi'])[(i % 4 + 1)::int], i % 17, i * 1.25, "
      "'Árvíztűrő tükörfúrógép ' || i FROM generate_series(1, 400) AS g(i)",
    );
    final folder = _left.isEmpty ? Directory.systemTemp.createTempSync('wb-report') : Directory(_left);
    folder.createSync(recursive: true);

    final file = File('${folder.path}/shop.md');
    file.writeAsStringSync(
      notebookText([
        Cell(
          w.conn,
          sql: false,
          text:
              '# Eladások\n\nAz **első** hét *számai*, a `sold` táblából:\n\n- városonként\n- soronként\n\n${'Hosszú szöveg, amely több sorba törik. ' * 12}',
        ),
        Cell(
          w.conn,
          sql: true,
          text: 'SELECT city, sum(n) AS n, sum(price) AS price FROM sold GROUP BY city ORDER BY city',
          plan: ChartPlan(kind: ChartKind.columns, along: 0, values: [1]),
        ),
        Cell(w.conn, sql: true, text: 'SELECT * FROM sold ORDER BY id'),
        Cell(
          w.conn,
          sql: true,
          text: 'SELECT ${[for (var i = 0; i < 24; i++) "'value $i' AS a_long_name_$i"].join(', ')}',
        ),
      ]),
    );
    final notebook = '${folder.path}/notebook.pdf';
    await writeReport(app, w, 'Eladások', notebook, notebook: file.path, statements: true);
    final made = File(notebook).readAsBytesSync();
    expect(latin1.decode(made.sublist(0, 5)), '%PDF-');
    // Its 400 rows go on from page to page.
    expect(pages(made), greaterThan(8));
    expect(File('$notebook.part').existsSync(), isFalse);

    final board = Board([
      BoardTile(title: 'Összesen', sql: 'SELECT count(*) FROM sold'),
      BoardTile(title: 'Városok', sql: 'SELECT city, sum(n) AS n FROM sold GROUP BY city ORDER BY 2 DESC', drawn: true),
      BoardTile(
        title: 'A legjobbak',
        sql: 'SELECT id, city, price FROM sold ORDER BY price DESC LIMIT 10',
        drawn: false,
      ),
      BoardTile(title: '日本 🙂', sql: "SELECT NULL AS nothing, '日本語' AS other", drawn: false),
    ], 0);
    await board.write(w);
    final x = Timed(w: w, name: 'Every: week', folder: folder.path, report: '', every: Every.week, letter: true);
    app.timed.add(x);
    await app.timed.run(x);
    expect(x.error, isNull);
    expect(x.files.single, endsWith('.pdf'));
    expect(File(x.files.single).lengthSync(), greaterThan(5000));
    final again = Timed.from(w.asPlace, x.json);
    expect((again.report, again.letter, again.backup), ('', true, false));

    // With a logo, a header and a colour, on each of its pages.
    final drawn = ui.PictureRecorder();
    Canvas(drawn).drawOval(const Rect.fromLTWH(0, 0, 240, 80), Paint()..color = const Color(0xFF0B6E4F));
    final logo = await (await drawn.endRecording().toImage(240, 80)).toByteData(format: ui.ImageByteFormat.png);
    final looks = await reportPdf(
      Report(
        title: 'Havi jelentés',
        under: w.title,
        look: ReportLook(
          logo: logo!.buffer.asUint8List(),
          header: 'Minta Kft. · Őszi jelentés',
          accent: const Color(0xFF0B6E4F),
        ),
        parts: [
          const TitlePart('Városok'),
          RowsPart(
            const [('id', true), ('city', false)],
            [
              for (var i = 0; i < 90; i++) ['$i', 'Pécs'],
            ],
          ),
        ],
      ),
    );
    expect(pages(looks), greaterThan(1));
    expect(latin1.decode(looks), matches(RegExp(r'/Subtype\s*/Image')));
    if (_left.isNotEmpty) File('${folder.path}/looks.pdf').writeAsBytesSync(looks);

    // One that fails leaves no file.
    file.writeAsStringSync('```sql\nSELECT nothing FROM nowhere\n```\n');
    final wrong = Timed(w: w, name: 'Wrong', folder: folder.path, report: file.path);
    await app.timed.run(wrong);
    expect(wrong.error, contains('nowhere'));
    expect(folder.listSync().where((f) => f.path.contains('Wrong')), isEmpty);

    // From the page's own menu.
    DashboardPage.show(t.element(find.byType(Home)), app, w).ignore();
    await t.until('the dashboard', () => find.byTooltip('More').evaluate().isNotEmpty);
    await t.pumpUntilSettled();
    await t.tap(find.descendant(of: find.byType(AppBar), matching: find.byTooltip('More')));
    await t.pumpUntilSettled();
    await t.tap(find.text('Make a report regularly…'));
    await t.pumpUntilSettled();
    await t.tap(find.text('Schedule it'));
    await t.pumpUntilSettled();
    expect(app.timed.all.last.report, '');
    if (_left.isEmpty) folder.deleteSync(recursive: true);
  });
}
