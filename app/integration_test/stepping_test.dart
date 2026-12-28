// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:integration_test/integration_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:workbench/core.dart';
import 'package:workbench/main.dart';
import 'package:workbench/routines.dart';
import 'package:workbench/stepping.dart';

import 'support.dart';

void main() {
  IntegrationTestWidgetsFlutterBinding.ensureInitialized();
  setUpAll(useOwnFolder);

  testWidgets('a function gone through step by step', (t) async {
    forgetPages();
    await t.pumpWidget(const WorkbenchApp());
    await t.pump(const Duration(milliseconds: 200));
    final w = t.app.scratch('steps');
    await t.until('it', () => w.linkState == 'ready');
    await t.run('CREATE TABLE done (n int)');
    await t.run(r'''CREATE FUNCTION twice(x int) RETURNS int LANGUAGE plpgsql AS $$
BEGIN
  RETURN x * 2;
END $$''');
    await t.run(r'''CREATE FUNCTION total(upto int) RETURNS int LANGUAGE plpgsql AS $$
DECLARE
  sum int := 0; -- gyűjtő
BEGIN
  FOR i IN 1..upto LOOP
    sum := sum + twice(i);
  END LOOP;
  RAISE NOTICE 'made %', sum;
  INSERT INTO done VALUES (sum);
  RETURN sum;
END $$''');

    RoutinesPage.show(t.element(find.byType(Home)), t.app, w).ignore();
    await t.until('the functions', () => find.textContaining('total', findRichText: true).evaluate().isNotEmpty);
    await t.pumpUntilSettled();
    final line = find.ancestor(of: find.textContaining('total', findRichText: true), matching: find.byType(ListTile));
    await t.tap(find.descendant(of: line.first, matching: find.byTooltip('More')));
    await t.pumpUntilSettled();
    await t.tap(find.text('Step through…'));
    await t.pumpUntilSettled();
    await t.enterText(find.descendant(of: find.byType(CallForm), matching: find.byType(TextField)).first, '2');
    await t.pumpUntilSettled();
    await t.tap(find.widgetWithText(FilledButton, 'Step through'));
    await t.until('its steps', () => find.byType(SteppingPage).evaluate().isNotEmpty);
    final page = t.state<SteppingPageState>(find.byType(SteppingPage));
    await t.until('its steps', () => page.steps.isNotEmpty);
    await t.pumpUntilSettled();
    expect(page.error, null);

    Object? held(String name) =>
        (page.step!['variables'] as List).cast<List<dynamic>>().firstWhere((v) => v[0] == name)[1];
    String statement() => ((page.run!['routines'] as List)[page.step!['routine'] as int]['text'] as String).substring(
      page.step!['from'] as int,
      page.step!['to'] as int,
    );
    expect(statement(), 'FOR i IN 1..upto LOOP');
    expect(held('sum'), '0');
    await t.tap(find.byTooltip('A step on (→)'));
    await t.pumpUntilSettled();
    expect(statement(), 'sum := sum + twice(i);');
    // Into the one it calls, out of it, and over the next.
    await t.sendKeyEvent(LogicalKeyboardKey.arrowRight);
    await t.pumpUntilSettled();
    expect((statement(), held('x')), ('RETURN x * 2;', '1'));
    expect(find.textContaining('›'), findsOneWidget);
    await t.tap(find.byTooltip('Out, to what called it (↑)'));
    await t.pumpUntilSettled();
    expect((statement(), held('sum'), held('i')), ('sum := sum + twice(i);', '2', '2'));
    await t.tap(find.byTooltip('Over what it calls (↓)'));
    await t.pumpUntilSettled();
    expect((statement(), held('sum')), ("RAISE NOTICE 'made %', sum;", '6'));
    await t.tap(find.byTooltip('A step on (→)'));
    await t.pumpUntilSettled();
    expect(find.text('made 6'), findsOneWidget);
    // Backwards, which no debugger that holds the run could.
    await t.tap(find.byTooltip('A step back (←)'));
    await t.tap(find.byTooltip('To the end'));
    await t.pumpUntilSettled();
    expect(find.text('total: 6'), findsOneWidget);

    Navigator.of(t.element(find.byType(SteppingPage))).pop();
    await t.pumpUntilSettled();
    Navigator.of(t.element(find.byType(RoutinesPage))).pop();
    await t.pumpUntilSettled();
    await t.run('SELECT count(*) FROM done');
    expect(Core.window(w.run!, 0, 1, [0])!.text(0, 0), '0');
  });
}
