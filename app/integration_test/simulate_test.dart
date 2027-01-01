// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

/// Simulated networks, with real servers. `--dart-define=SIMULATED=` names
/// nucleus's program, or is `fetch`: then it is downloaded as a user would.
/// With `SHOTS`, a folder, pictures of it are kept there.
library;

import 'dart:io';
import 'dart:ui' as ui;

import 'package:flutter/rendering.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:integration_test/integration_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:workbench/core.dart';
import 'package:workbench/main.dart';
import 'package:workbench/network.dart';
import 'package:workbench/simulate.dart';

import 'support.dart';

const _program = String.fromEnvironment('SIMULATED'), _shots = String.fromEnvironment('SHOTS');

const _sizes = [Size(320, 568), Size(390, 780), Size(480, 420), Size(700, 480), Size(1240, 820)];

void main() {
  IntegrationTestWidgetsFlutterBinding.ensureInitialized();
  setUpAll(useOwnFolder);

  testWidgets('a simulated network: made, seen, broken, tried, linked and ended', (t) async {
    addTearDown(t.view.reset);
    t.view
      ..devicePixelRatio = 1
      ..physicalSize = const Size(1240, 820);
    forgetPages();
    final paper = GlobalKey();
    await t.pumpWidget(RepaintBoundary(key: paper, child: const WorkbenchApp()));
    await t.pumpUntilSettled();
    final app = t.app, sim = app.simulation;
    addTearDown(() => Core.slow({'op': 'simulate_stop'}));

    /// In every size and language nothing is without room.
    Future<void> fits(String what) async {
      final was = t.view.physicalSize;
      final wrong = <String>{};
      var at = '';
      final before = FlutterError.onError;
      FlutterError.onError = (e) => wrong.add('$at: ${e.exceptionAsString().split('\n').first}');
      for (final lang in ['en', 'hu', 'de', 'fr', 'es', 'it']) {
        await app.setLanguage(lang);
        for (final size in _sizes) {
          at = '$what, $lang, $size';
          t.view.physicalSize = size;
          await t.pump();
          await t.pump(const Duration(milliseconds: 20));
        }
      }
      FlutterError.onError = before;
      expect(wrong, isEmpty);
      await app.setLanguage('en');
      t.view.physicalSize = was;
      await t.pumpUntilSettled();
    }

    Future<void> shot(String name) async {
      if (_shots.isEmpty) return;
      await t.pumpUntilSettled();
      final image = await (paper.currentContext!.findRenderObject()! as RenderRepaintBoundary).toImage(pixelRatio: 1.5);
      final bytes = await image.toByteData(format: ui.ImageByteFormat.png);
      File('$_shots/$name.png').writeAsBytesSync(bytes!.buffer.asUint8List());
    }

    await app.setLanguage('en');
    NetworkPage.show(t.element(find.byType(Home)), app).ignore();
    await t.pumpUntilSettled();
    final page = t.state<NetworkPageState>(find.byType(NetworkPage)), net = page.net;
    await t.until('the network', () => net.ready);
    await t.pumpUntilSettled();
    await t.tap(find.text('Simulated network…'));
    await t.pumpUntilSettled();
    await t.until('what it is made with', () => sim.program != null);
    await t.pumpUntilSettled();
    await fits('before');

    // One that is no nucleus is not taken.
    await sim.choose(Platform.isWindows ? r'C:\Windows\System32\where.exe' : '/bin/ls');
    expect(sim.error, isNotNull);
    if (_program != 'fetch') {
      await sim.choose(_program);
      expect((sim.error, sim.program!['path']), (null, _program));
    }
    await t.pumpUntilSettled();
    await shot('simulate-before');

    Future<void> begin(String kind) async {
      await t.reach(find.text(kind));
      await t.tap(find.textContaining('tart').last);
      await t.pump();
      for (var n = 0; n < 3 && sim.state == null && sim.error == null; n++) {
        await t.until('it', () => sim.state != null || sim.error != null || n < 2);
      }
      await t.until('the servers', () => sim.state != null || sim.error != null);
      expect(sim.error, isNull);
      await t.pumpUntilSettled();
    }

    await begin('A cluster');
    expect(find.text('Server 3'), findsOneWidget);
    await fits('a cluster');

    // Both views have all three, as one cluster.
    Navigator.pop(t.element(find.byType(SimulatePage)));
    await t.pumpUntilSettled();
    List<NetServer> servers() => net.servers.values.where((s) => s.sim != null).toList();
    await t.until('all told', () => servers().length == 3 && servers().every((s) => s.nodes.length == 3));
    expect(net.servers.length, 3, reason: 'no node is drawn twice: ${net.servers.keys}');
    expect(net.clusters.single.length, 3);
    await t.pumpUntilSettled();
    await shot('simulate-graph');
    final scheme = Theme.of(t.element(find.byType(NetworkPage))).colorScheme;
    final svg = NetDrawing(net, scheme, null).svg();
    expect(
      svg,
      allOf(startsWith('<?xml'), contains('Cluster of 3 nodes'), contains('simulated'), endsWith('</svg>\n')),
    );
    expect('Server '.allMatches(svg).length, 3);
    if (_shots.isNotEmpty) File('$_shots/network.svg').writeAsStringSync(svg);

    // They work together: asked from the panel.
    final keys = [for (final s in servers()) s.key];
    page.pick((server: keys[0], base: null));
    await t.pumpUntilSettled();
    await t.reach(find.text('Check them…'));
    await t.tap(find.text('Check'));
    await t.until('the check', () => find.text('Check again').evaluate().isNotEmpty);
    await t.pumpUntilSettled();
    expect(find.textContaining('has it, after'), findsNWidgets(2));
    expect(find.text('Every range has its leader and its copies'), findsOneWidget);
    expect(find.byIcon(Icons.error_outline), findsNothing);
    await fits('the check');
    await shot('simulate-check');
    await t.tap(find.text('Cancel'));
    await t.pumpUntilSettled();

    // Three are as few as there may be: said before one is taken out.
    await t.reach(find.text('Take out of the cluster…'));
    expect(find.textContaining('There are 3 nodes at work'), findsOneWidget);
    await fits('taking out');
    await t.tap(find.text('Cancel'));
    await t.pumpUntilSettled();

    // One is lost: seen in the graph and in the list, without asking.
    await sim.fault(2, 'stopped');
    final lost = keys.firstWhere((k) => net.servers[k]!.sim!['name'] == 'server 3');
    await t.until('it is missed', () => net.servers[lost]!.error != null);
    expect(net.servers.length, 3);
    page.pick((server: lost, base: null));
    await t.pumpUntilSettled();
    await shot('simulate-lost');
    expect(find.text('Stopped'), findsOneWidget);
    await t.tap(find.byIcon(Icons.view_list_outlined));
    await t.pumpUntilSettled();
    expect(find.textContaining('Stopped · simulated'), findsOneWidget);
    await t.tap(find.byIcon(Icons.hub_outlined));
    await t.pumpUntilSettled();
    await t.reach(find.text('Break it…'));
    await t.reach(find.text('Put right'));
    await t.until('it is back', () => sim.members[2]['fault'] == null);

    // The trial: one is stopped while money is moved.
    for (final f in ['Paused', 'Cut off', 'Slowed down']) {
      await t.reach(find.widgetWithText(FilterChip, f));
    }
    await t.reach(find.text('5 s'));
    await t.reach(find.text('Start the trial'));
    await t.until('the trial', () => sim.report != null || sim.error != null);
    await t.pumpUntilSettled();
    expect(sim.error, isNull);
    final r = sim.report!;
    final told = (r['lost'], r['adds_up'], (r['wrong'] as List).length, (r['faults'] as List).length);
    expect(told, (0, true, 0, 1), reason: '$r');
    await t.reach(find.text(verdict(r)));
    expect(reportText(r), contains('writes stood still for'));
    await fits('the report');
    await shot('simulate-report');

    await t.tap(find.text('End it…'));
    await t.pumpUntilSettled();
    await t.tap(find.text('End it'));
    await t.until('its end', () => sim.state == null);
    await t.pumpUntilSettled();

    // Two by themselves, a page in one, linked with the other.
    await begin('Servers by themselves');
    Navigator.pop(t.element(find.byType(SimulatePage)));
    await t.pumpUntilSettled();
    await t.until('both told', () => servers().length == 3 && servers().every((s) => s.seen.isNotEmpty));
    final [a, b, _] = [for (final m in sim.members) servers().firstWhere((s) => s.sim!['name'] == m['name'])];
    await Core.slow({
      'op': 'network_do',
      ...a.way('nucleus')!,
      'link': {
        'name': 'shop',
        'kind': 'nucleus',
        'host': '127.0.0.1',
        'port': b.port,
        'database': 'nucleus',
        'user': sim.state!['user'],
        'password': sim.state!['password'],
        'way': 'attach',
        'schema': 'public',
        'into': 'shop',
      },
    });
    await net.ask(a);
    await t.until('the link', () => net.links.any((l) => l.to.server == b.key));
    page.pick((server: a.key, base: null));
    await t.pumpUntilSettled();
    await shot('simulate-linked');
    await t.reach(find.text('Open a page'));
    await t.until('the page', () => app.active?.linkState == 'ready');
    await t.pumpUntilSettled();
    await t.run('SELECT count(*) FROM customers c JOIN shop.orders o ON o.customer_id = c.id');
    expect(Core.window(app.active!.run!, 0, 1, [0])!.text(0, 0), '4');

    // The app's end is theirs.
    final folder = sim.state!['folder'] as String;
    expect(Directory(folder).existsSync(), isTrue);
    await t.state<HomeState>(find.byType(Home)).leave();
    expect(sim.state, isNull);
    expect(Directory(folder).existsSync(), isFalse);
  }, skip: _program.isEmpty);
}
