// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

// Pictures of the network's page, of servers that are made up; a layout that
// overflows fails here on its own.

import 'dart:io';
import 'dart:ui' as ui;

import 'package:flutter/gestures.dart' show PointerDeviceKind;
import 'package:flutter/rendering.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:integration_test/integration_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:workbench/core.dart';
import 'package:workbench/main.dart';
import 'package:workbench/marks.dart';
import 'package:workbench/model.dart';
import 'package:workbench/network.dart';
import 'package:workbench/ui.dart';
import 'package:workbench/words.dart';

import 'support.dart';

const shots = String.fromEnvironment('SHOTS');

/// The names in the pictures, where the app speaks English.
const _english = {
  'Raktár': 'Warehouse',
  'Könyvelés': 'Accounting',
  'Webshop másolat': 'Webshop copy',
  'keszlet': 'stock',
  'beszallitok': 'suppliers',
  'archivum': 'archive',
  'hirlevel': 'newsletter',
  'naplo': 'journal',
  'statisztika': 'statistics',
  'teszt': 'trial',
  'szamlak': 'invoices',
  'raktar': 'warehouse',
  'berszamfejtes': 'payroll',
  'konyveles': 'accounting',
  'meresek': 'metrics',
  'Mérések': 'Measurements',
  'Elemzés': 'Analytics',
  'Webáruház': 'Webshop',
  'Vállalatirányítás': 'ERP',
  'Bér és HR': 'HR',
  'Események': 'Events',
  'Adattó': 'Data lake',
  'Riportok': 'Reports',
  'elemzes': 'analytics',
  'bolt': 'shop',
  'metrika': 'metrics',
  'esemenyek': 'events',
  'adatto': 'lake',
  'riportok': 'reports',
};
var _lang = 'hu';
String _w(String name) => _lang == 'en' ? _english[name] ?? name : name;

Map<String, Object?> _nucleus(String host, String database) => {
  'driver': 'nucleus',
  'host': host,
  'port': 20035,
  'user': 'nucleus',
  'database': database,
};

Map<String, dynamic> _told(
  List<String> bases, {
  String server = 'nucleus 0.5.0',
  List<Map<String, dynamic>> reads = const [],
  List<Map<String, dynamic>> nodes = const [],
  String? follows,
  int followers = 0,
}) => {
  'kind': 'nucleus',
  'server': server,
  'databases': [
    for (final (i, b) in bases.indexed) {'name': b, 'current': i == 0},
  ],
  'nodes': nodes,
  'follows': follows,
  'behind': follows == null ? null : 0.2,
  'followers': followers,
  'reads': reads,
};

Map<String, dynamic> _reads(String name, String host, String database, {bool postgres = false}) => {
  'name': name,
  'wrapper': postgres ? 'postgres' : 'nucleus',
  'kind': postgres ? 'postgres' : 'nucleus',
  'host': host,
  'port': postgres ? 5432 : 20035,
  'database': database,
  'attached': [name],
};

void _fill(AppState app, Network net) {
  app.saved = [
    for (final (i, (name, target)) in <(String, Map<String, Object?>)>[
      ('Webshop', _nucleus('10.0.0.11', 'webshop')),
      (_w('Raktár'), _nucleus('10.0.0.12', _w('keszlet'))),
      (
        _w('Könyvelés'),
        {'driver': 'jdbc', 'id': 'x', 'url': 'jdbc:postgresql://10.0.0.20:5432/${_w('konyveles')}', 'user': 'reader'},
      ),
      (_w('Webshop másolat'), _nucleus('10.0.0.31', 'webshop')),
      for (final n in [1, 2, 3]) ('${_w('Mérések')} $n', _nucleus('10.0.1.$n', _w('meresek'))),
    ].indexed)
      SavedConnection({'id': 'made-up-$i', 'name': name, 'favourite': false, 'target': target}),
  ];
  net.refresh();
  final nodes = [
    for (final n in [1, 2, 3])
      {
        'address': '10.0.1.$n:20035',
        'locality': 'zone=${'abc'[n - 1]}',
        'state': 'active',
        'leaders': 4 + n,
        'silent_ms': 40,
        'release': '0.5.0',
      },
  ];
  final told = {
    '10.0.0.11:20035': (
      'webshop',
      _told(
        ['webshop', _w('hirlevel'), _w('naplo'), _w('statisztika'), _w('teszt')],
        followers: 1,
        reads: [
          _reads(_w('raktar'), '10.0.0.12', _w('keszlet')),
          _reads(_w('szamlak'), '10.0.0.20', _w('konyveles'), postgres: true),
        ],
      ),
    ),
    '10.0.0.12:20035': (_w('keszlet'), _told([_w('keszlet'), _w('beszallitok'), _w('archivum')])),
    '10.0.0.20:5432': (_w('konyveles'), _told([_w('konyveles'), _w('berszamfejtes')], server: 'PostgreSQL 18.7')),
    '10.0.0.31:20035': ('webshop', _told(['webshop'], follows: '10.0.0.11:20035')),
    for (final n in [1, 2, 3])
      '10.0.1.$n:20035': (
        _w('meresek'),
        _told(
          [_w('meresek')],
          nodes: [
            for (final (i, x) in nodes.indexed) {...x, 'own': i == n - 1},
          ],
        ),
      ),
  };
  told.forEach((key, t) => net.servers[key]!.seen = {t.$1: t.$2});
  net
    ..refresh()
    ..add('10.0.0.44', 20035, {'host': '10.0.0.44', 'port': 20035, 'ms': 3, 'tls': true, 'release': ''});
}

/// The app put up at a size; what takes its pictures.
Future<Future<void> Function(String part)> _begin(
  WidgetTester t,
  String name,
  Size size,
  String lang,
  ThemeMode mode,
) async {
  forgetPages();
  _lang = lang;
  Core.ask({'op': 'set_setting', 'name': 'network', 'value': null});
  final key = GlobalKey();
  await t.pumpWidget(
    Align(
      alignment: Alignment.topLeft,
      child: OverflowBox(
        alignment: Alignment.topLeft,
        minWidth: size.width,
        maxWidth: size.width,
        minHeight: size.height,
        maxHeight: size.height,
        child: RepaintBoundary(
          key: key,
          child: MediaQuery(
            data: MediaQueryData(size: size),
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
  await t.pumpUntilSettled();
  await speak(lang);
  await DbMark.ready();
  themeMode.value = mode;
  return (part) async {
    // A mark is read from its file: not in the time of the test.
    await t.pump();
    await t.runAsync(() => Future<void>.delayed(const Duration(milliseconds: 200)));
    await t.pump(const Duration(milliseconds: 400));
    if (shots.isEmpty) return;
    final image = await (key.currentContext!.findRenderObject()! as RenderRepaintBoundary).toImage(pixelRatio: 1.5);
    final png = await image.toByteData(format: ui.ImageByteFormat.png);
    File('$shots/$name-network$part.png').writeAsBytesSync(png!.buffer.asUint8List());
  };
}

/// What could be made of them, for each thing it can be wanted for; and the
/// commands that come of it.
Future<void> _suggests(WidgetTester t, NetworkPageState page, Future<void> Function(String part) shot) async {
  SuggestPage.show(page.context, page.net).ignore();
  await t.pumpUntilSettled();
  await shot('-suggest');
  // A copy, and the other nodes of a cluster, have nothing of their own.
  expect(bestReader(page.net), (server: '10.0.0.11:20035', base: 'webshop'));
  final others = [for (final p in unseen(page.net, bestReader(page.net)!)) p.server];
  expect(others, isNot(contains('10.0.0.31:20035')));
  expect(others.where((s) => s.startsWith('10.0.1.')), hasLength(1));
  for (final goal in [Goal.guard, Goal.cluster]) {
    await t.tap(find.byWidgetPredicate((w) => w is RadioListTile<Goal> && w.value == goal));
    await t.pumpUntilSettled();
    await shot('-suggest-${goal.name}');
    // The window may be smaller than what is drawn: a tap would miss it.
    t.widget<FilledButton>(find.byType(FilledButton).last).onPressed!();
    await t.pumpUntilSettled();
    expect(find.byType(CommandsPage), findsOneWidget);
    await shot('-commands-${goal.name}');
    Navigator.of(t.element(find.byType(CommandsPage))).pop();
    await t.pumpUntilSettled();
  }
  Navigator.of(t.element(find.byType(SuggestPage))).pop();
  await t.pumpUntilSettled();
}

/// Systems of many makers beside each other.
void _mix(AppState app, Network net) {
  Map<String, Object?> jdbc(String url) => {'driver': 'jdbc', 'id': 'x', 'url': 'jdbc:$url', 'user': 'reader'};
  app.saved = [
    for (final (i, (name, target)) in <(String, Map<String, Object?>)>[
      ('Elemzés', jdbc('trino://10.0.2.10:8080/sajat')),
      ('Könyvelés', jdbc('postgresql://10.0.0.20:5432/konyveles')),
      ('Webáruház', jdbc('mysql://10.0.0.21:3306/bolt')),
      ('Vállalatirányítás', jdbc('sqlserver://10.0.0.22:1433;databaseName=erp')),
      ('Bér és HR', jdbc('oracle:thin:@//10.0.0.23:1521/hr')),
      ('Események', jdbc('clickhouse://10.0.0.24:8123/naplo')),
      ('Riportok', jdbc('duckdb:/adatok/riportok.duckdb')),
      ('Törzsadatok', jdbc('db2://10.0.0.25:50000/TORZS')),
      ('Archívum', jdbc('db2://10.0.0.26:50000/ARCHIV')),
      ('Raktár', _nucleus('10.0.0.12', 'keszlet')),
      ('Régi rendszer', jdbc('firebird://10.0.0.27:3050/regi')),
    ].indexed)
      SavedConnection({'id': 'made-up-$i', 'name': name, 'favourite': false, 'target': target}),
  ];
  net.refresh();
  Map<String, dynamic> to(String name, String kind, String host, int port, String base) => {
    'name': name,
    'wrapper': '',
    'kind': kind,
    'host': host,
    'port': port,
    'database': base,
    'attached': <String>[],
  };
  final books = to('konyveles', 'postgres', '10.0.0.20', 5432, 'konyveles');
  final shop = to('bolt', 'mysql', '10.0.0.21', 3306, 'bolt');
  final pay = to('hr', 'oracle', '10.0.0.23', 1521, 'hr');
  final told = <String, (String, String, List<String>, bool, List<Map<String, dynamic>>)>{
    '10.0.2.10:8080': (
      'sajat',
      'Trino 484',
      ['sajat'],
      true,
      [
        books,
        shop,
        to('erp', 'sqlserver', '10.0.0.22', 1433, 'erp'),
        to('naplo', 'clickhouse', '10.0.0.24', 8123, 'naplo'),
      ],
    ),
    '10.0.0.20:5432': (
      'konyveles',
      'PostgreSQL 18.7',
      ['konyveles', 'afa'],
      false,
      [to('keszlet', 'nucleus', '10.0.0.12', 20035, 'keszlet')],
    ),
    '10.0.0.21:3306': ('bolt', 'MySQL 9.7', ['bolt', 'blog'], true, []),
    '10.0.0.22:1433': ('erp', 'Microsoft SQL Server 17.00', ['erp', 'crm'], true, [pay]),
    '10.0.0.23:1521': ('hr', 'Oracle 23.9', ['hr'], false, []),
    '10.0.0.24:8123': ('naplo', 'ClickHouse 26.10', ['naplo', 'metrika'], true, []),
    '/adatok/riportok.duckdb:0': ('riportok', 'DuckDB 2.0', ['riportok'], false, [books, shop]),
    '10.0.0.25:50000': ('TORZS', 'DB2 v11.5', ['TORZS'], false, []),
    '10.0.0.26:50000': ('ARCHIV', 'DB2 v11.5', ['ARCHIV'], false, [to('TORZS', 'db2', '10.0.0.25', 50000, 'TORZS')]),
    '10.0.0.12:20035': ('keszlet', 'nucleus 0.5.0', ['keszlet', 'beszallitok'], false, []),
    '10.0.0.27:3050': ('regi', 'Firebird 5.0', ['regi'], false, []),
  };
  // PostgreSQL has no way to a nucleus; the nucleus has one to it.
  told['10.0.0.20:5432']!.$5.clear();
  told['10.0.0.12:20035']!.$5.add(books);
  told.forEach(
    (key, t) => net.servers[key]!.seen = {
      t.$1: {..._told(t.$3, server: t.$2, reads: t.$5), 'wide': t.$4},
    },
  );
  net.refresh();
}

/// One nucleus that reads the others' tables, whoever made them.
void _hub(AppState app, Network net) {
  Map<String, Object?> jdbc(String url) => {'driver': 'jdbc', 'id': 'x', 'url': 'jdbc:$url', 'user': 'reader'};
  app.saved = [
    for (final (i, (name, target)) in <(String, Map<String, Object?>)>[
      ('Elemzés', _nucleus('10.0.0.10', _w('elemzes'))),
      ('Könyvelés', jdbc('postgresql://10.0.0.20:5432/${_w('konyveles')}')),
      ('Webáruház', jdbc('mysql://10.0.0.21:3306/${_w('bolt')}')),
      ('Vállalatirányítás', jdbc('sqlserver://10.0.0.22:1433;databaseName=erp')),
      ('Bér és HR', jdbc('oracle:thin:@//10.0.0.23:1521/hr')),
      ('Események', jdbc('clickhouse://10.0.0.24:8123/${_w('esemenyek')}')),
      ('Adattó', jdbc('trino://10.0.0.25:8080/${_w('adatto')}')),
      ('Raktár', _nucleus('10.0.0.12', _w('keszlet'))),
    ].indexed)
      SavedConnection({'id': 'made-up-$i', 'name': _w(name), 'favourite': false, 'target': target}),
  ];
  net.refresh();
  Map<String, dynamic> to(String kind, String host, int port, String base) => {
    'name': base,
    'wrapper': '',
    'kind': kind,
    'host': host,
    'port': port,
    'database': base,
    'attached': <String>[],
  };
  final told = <String, (String, String, List<String>, bool, List<Map<String, dynamic>>)>{
    '10.0.0.10:20035': (
      _w('elemzes'),
      'nucleus 0.5.0',
      [_w('elemzes'), _w('riportok')],
      false,
      [
        to('postgres', '10.0.0.20', 5432, _w('konyveles')),
        to('mysql', '10.0.0.21', 3306, _w('bolt')),
        to('sqlserver', '10.0.0.22', 1433, 'erp'),
        to('clickhouse', '10.0.0.24', 8123, _w('esemenyek')),
        to('trino', '10.0.0.25', 8080, _w('adatto')),
        to('nucleus', '10.0.0.12', 20035, _w('keszlet')),
      ],
    ),
    '10.0.0.20:5432': (_w('konyveles'), 'PostgreSQL 18.7', [_w('konyveles')], false, []),
    '10.0.0.21:3306': (_w('bolt'), 'MySQL 9.7', [_w('bolt'), 'blog'], true, []),
    '10.0.0.22:1433': (
      'erp',
      'Microsoft SQL Server 17.00',
      ['erp', 'crm'],
      true,
      [to('oracle', '10.0.0.23', 1521, 'hr')],
    ),
    '10.0.0.23:1521': ('hr', 'Oracle 23.9', ['hr'], false, []),
    '10.0.0.24:8123': (_w('esemenyek'), 'ClickHouse 26.10', [_w('esemenyek'), _w('metrika')], true, []),
    '10.0.0.25:8080': (_w('adatto'), 'Trino 484', [_w('adatto')], true, []),
    '10.0.0.12:20035': (_w('keszlet'), 'nucleus 0.5.0', [_w('keszlet'), _w('beszallitok')], false, []),
  };
  told.forEach(
    (key, t) => net.servers[key]!.seen = {
      t.$1: {..._told(t.$3, server: t.$2, reads: t.$5), 'wide': t.$4},
    },
  );
  net.refresh();
}

/// Attached, the tables are written only where that is asked for.
Future<void> _writes(WidgetTester t, String lang) async {
  final list = find.descendant(of: find.byType(LinkPage), matching: find.byType(Scrollable)).first;
  final only = find.widgetWithText(SwitchListTile, lang == 'hu' ? 'Csak olvasás' : 'Only reading');
  Future<String> sql() async {
    await t.scrollUntilVisible(find.byType(SqlView), 200, scrollable: list);
    return t.widget<SqlView>(find.byType(SqlView)).sql;
  }

  expect(await sql(), allOf(contains('ATTACH SERVER'), isNot(contains('writable'))));
  await t.scrollUntilVisible(only, -200, scrollable: list);
  await t.tap(only);
  await t.pumpUntilSettled();
  expect(await sql(), contains("writable 'true'"));
  // Imported, each has rights of its own.
  final import = find.byWidgetPredicate((w) => w is RadioListTile<String> && w.value == 'import');
  await t.scrollUntilVisible(import, -200, scrollable: list);
  await t.ensureVisible(import);
  await t.pumpUntilSettled();
  await t.tap(import);
  await t.pumpUntilSettled();
  expect(await sql(), allOf(contains('IMPORT FOREIGN SCHEMA'), isNot(contains('writable'))));
  expect(only, findsNothing);
}

void main() {
  IntegrationTestWidgetsFlutterBinding.ensureInitialized();
  setUpAll(useOwnFolder);

  for (final (name, size, lang, mode) in const [
    ('hu', Size(1440, 900), 'hu', ThemeMode.light),
    ('dark', Size(1440, 900), 'hu', ThemeMode.dark),
    ('desktop', Size(1440, 900), 'en', ThemeMode.light),
    ('phone', Size(390, 844), 'hu', ThemeMode.light),
  ]) {
    testWidgets('The network, $name', (t) async {
      final shot = await _begin(t, name, size, lang, mode);
      final app = t.app, saved = app.saved;
      addTearDown(() => app.saved = saved);
      NetworkPage.show(t.element(find.byType(Home)), app).ignore();
      await t.pumpUntilSettled();
      final page = t.state<NetworkPageState>(find.byType(NetworkPage));
      await t.until('the network', () => page.net.ready);
      _fill(app, page.net);
      await t.pumpUntilSettled();
      if (size.width < 700) {
        await shot('-list');
        await t.tap(find.byIcon(Icons.hub_outlined).last);
        await t.pumpUntilSettled();
        page.pick((server: '10.0.0.11:20035', base: null));
        await shot('');
        await _suggests(t, page, shot);
        return;
      }
      page.pick((server: '10.0.0.11:20035', base: null));
      await shot('');
      if (name == 'dark') return;
      final mouse = await t.createGesture(kind: PointerDeviceKind.mouse);
      await mouse.addPointer(location: Offset.zero);
      await mouse.moveTo(page.onScreen((server: '10.0.1.2:20035', base: null)));
      await shot('-hover');
      await mouse.moveTo(Offset.zero);
      await mouse.removePointer();
      // One database pulled to another.
      final from = page.onScreen((server: '10.0.0.12:20035', base: _w('keszlet')));
      final to = page.onScreen((server: '10.0.0.20:5432', base: _w('berszamfejtes')));
      final pull = await t.startGesture(from);
      for (var i = 1; i <= 10; i++) {
        await pull.moveTo(Offset.lerp(from, to, i / 10)!);
        await t.pump(const Duration(milliseconds: 16));
      }
      await shot('-pull');
      await pull.up();
      await t.pumpUntilSettled();
      expect(find.byType(LinkPage), findsOneWidget);
      await shot('-link');
      await _writes(t, lang);
      Navigator.of(t.element(find.byType(LinkPage))).pop();
      await t.pumpUntilSettled();
      page.join((server: '10.0.0.11:20035', base: null), (server: '10.0.0.12:20035', base: null)).ignore();
      await t.pumpUntilSettled();
      await shot('-how');
      await t.tapAt(const Offset(5, 5));
      await t.pumpUntilSettled();
      await t.tap(find.byIcon(Icons.view_list_outlined));
      await t.pumpUntilSettled();
      await shot('-list');
      await t.tap(find.byIcon(Icons.radar));
      await t.pumpUntilSettled();
      await shot('-search');
      // Ports in ranges; a wrong one is told, and nothing is searched.
      final ports = find.byType(TextField).last;
      await t.enterText(find.byType(TextField).first, '127.0.0.1');
      await t.enterText(ports, '20150-20130');
      await t.tap(find.byType(MainButton));
      await t.pumpUntilSettled();
      expect(t.widget<TextField>(ports).decoration!.errorText, isNotNull);
      await t.tap(ports);
      await t.pumpUntilSettled();
      await t.enterText(ports, '1-9, 6553*');
      await t.pumpUntilSettled();
      expect(t.widget<TextField>(ports).decoration!.errorText, isNull);
      await t.tap(find.byType(MainButton));
      await t.until('the search', () => find.byType(SearchDialog).evaluate().isEmpty);
      await t.pumpUntilSettled();
      await t.tap(find.byIcon(Icons.radar));
      await t.pumpUntilSettled();
      await t.tapAt(const Offset(5, 5));
      await t.pumpUntilSettled();
      await _suggests(t, page, shot);
    });
  }

  for (final (name, mode) in const [('mix', ThemeMode.light), ('mixdark', ThemeMode.dark)]) {
    testWidgets('The network of many makers, $name', (t) async {
      final shot = await _begin(t, name, const Size(1440, 1060), 'hu', mode);
      final app = t.app, saved = app.saved;
      addTearDown(() => app.saved = saved);
      NetworkPage.show(t.element(find.byType(Home)), app).ignore();
      await t.pumpUntilSettled();
      final page = t.state<NetworkPageState>(find.byType(NetworkPage));
      await t.until('the network', () => page.net.ready);
      _mix(app, page.net);
      await t.pumpUntilSettled();
      page.pick((server: '10.0.2.10:8080', base: null));
      await shot('');
      if (mode == ThemeMode.dark) return;
      const books = (server: '10.0.0.20:5432', base: 'konyveles'), pay = (server: '10.0.0.23:1521', base: 'hr');
      for (final (part, reader, other) in const [
        ('-pg-oracle', books, pay),
        ('-pg-mysql', books, (server: '10.0.0.21:3306', base: 'bolt')),
        ('-sqlserver-oracle', (server: '10.0.0.22:1433', base: 'crm'), pay),
        ('-trino-oracle', (server: '10.0.2.10:8080', base: 'sajat'), pay),
        ('-clickhouse-mysql', (server: '10.0.0.24:8123', base: 'naplo'), (server: '10.0.0.21:3306', base: 'blog')),
      ]) {
        page.join(reader, other).ignore();
        await t.pumpUntilSettled();
        expect(find.byType(LinkPage), findsOneWidget);
        expect(find.textContaining('Előbb kapcsolódj'), findsNothing);
        await shot(part);
        Navigator.of(t.element(find.byType(LinkPage))).pop();
        await t.pumpUntilSettled();
      }
      // One not known is told so, and nothing breaks.
      page.join(books, (server: '10.0.0.27:3050', base: 'regi')).ignore();
      await t.pumpUntilSettled();
      expect(find.textContaining('innen nem köthető össze'), findsOneWidget);
      Navigator.of(t.element(find.byType(LinkPage))).pop();
      await t.pumpUntilSettled();
      await t.tap(find.byIcon(Icons.view_list_outlined));
      await t.pumpUntilSettled();
      await shot('-list');
    });
  }

  for (final (name, lang, mode) in const [
    ('hub-en', 'en', ThemeMode.light),
    ('hub-en-dark', 'en', ThemeMode.dark),
    ('hub-hu', 'hu', ThemeMode.light),
    ('hub-hu-dark', 'hu', ThemeMode.dark),
  ]) {
    testWidgets('One nucleus over the others, $name', (t) async {
      final shot = await _begin(t, name, const Size(1200, 760), lang, mode);
      final app = t.app, saved = app.saved;
      addTearDown(() => app.saved = saved);
      NetworkPage.show(t.element(find.byType(Home)), app).ignore();
      await t.pumpUntilSettled();
      final page = t.state<NetworkPageState>(find.byType(NetworkPage));
      await t.until('the network', () => page.net.ready);
      _hub(app, page.net);
      await t.pumpUntilSettled();
      page.pick((server: '10.0.0.10:20035', base: null));
      await shot('');
    });
  }
}
