// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

/// The servers one knows and those found on a network, their databases and
/// how they are linked: as a graph and as a list, with the same choice and
/// the same actions in both.
library;

import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:math';
import 'dart:ui' as ui;

import 'package:flutter/gestures.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import 'connections.dart';
import 'core.dart';
import 'design.dart' show Json;
import 'export.dart' show hasFiles;
import 'files.dart' show savePicture;
import 'marks.dart';
import 'model.dart';
import 'reaching.dart';
import 'simulate.dart';
import 'status_bar.dart' show size;
import 'ui.dart';
import 'words.dart';

part 'checking.dart';
part 'linking.dart';
part 'suggest.dart';

const _usual = {
  'nucleus': 20035,
  'postgresql': 5432,
  'mysql': 3306,
  'mariadb': 3306,
  'sqlserver': 1433,
  'oracle': 1521,
  'db2': 50000,
  'clickhouse': 8123,
  'trino': 8080,
};

typedef Place = ({String kind, String host, int port, String database, String via});

/// Where a connection leads; null: to no server, but a file or memory.
Place? placeOf(Map<String, Object?>? t) {
  if (t == null) return null;
  final ssh = t['ssh'] as Map?;
  final via = ssh == null ? '' : '${ssh['host']}';
  if (t['driver'] == 'nucleus') {
    return (
      kind: 'nucleus',
      host: '${t['host']}',
      port: (t['port'] as num?)?.toInt() ?? _usual['nucleus']!,
      database: '${t['database'] ?? 'nucleus'}',
      via: via,
    );
  }
  if (t['driver'] != 'jdbc') return null;
  // A file, but one that links to servers.
  if (RegExp(r'^jdbc:duckdb:([^;?]+)').firstMatch('${t['url']}')?[1] case final file? when file != ':memory:') {
    final name = file.split(RegExp(r'[/\\]')).last;
    return (kind: 'duckdb', host: file, port: 0, database: name.replaceFirst(RegExp(r'\.\w+$'), ''), via: '');
  }
  final m = RegExp(r'^jdbc:(\w+):(?:\w+:)*@?(?://)?(\[[^\]]+\]|[^:/;?@]+)(?::(\d+))?(?:[/:]([^?;]*))?')
      .firstMatch('${t['url']}');
  final said = m?[1]?.toLowerCase(), kind = said == 'ch' ? 'clickhouse' : said;
  // One not known is shown too, if its address says that it is a server.
  if (m == null || !_usual.containsKey(kind) && !'${t['url']}'.contains('://')) return null;
  final named = RegExp(r';\s*databaseName=([^;]+)', caseSensitive: false).firstMatch('${t['url']}')?[1];
  return (
    kind: kind!,
    host: m[2]!.replaceAll(RegExp(r'[\[\]]'), ''),
    port: int.tryParse(m[3] ?? '') ?? _usual[kind] ?? 0,
    database: Uri.decodeComponent(
      named ??
          switch (kind) {
            // What follows is a property, or a schema.
            'db2' => (m[4] ?? '').split(':').first,
            'trino' => (m[4] ?? '').split('/').first,
            _ => m[4] ?? '',
          },
    ),
    via: via,
  );
}

/// A host and port as others write it; an IPv6 address in brackets.
({String host, int port})? readAddress(String s, [int usual = 20035]) {
  final m = RegExp(r'^(?:\[([^\]]+)\]|([^:\s]+))(?::(\d+))?$').firstMatch(s.trim());
  if (m == null) return null;
  final port = m[3] == null ? usual : int.parse(m[3]!);
  return port < 1 || port > 65535 ? null : (host: m[1] ?? m[2]!, port: port);
}

bool _own(String host) => const {'127.0.0.1', '::1', 'localhost'}.contains(host.toLowerCase());

/// A server, or one of its databases.
typedef Pick = ({String server, String? base});

class NetServer {
  NetServer(this.key, this.host, this.port, this.kind, this.via);
  final String key, host, via;
  final int port;

  /// As in a JDBC address.
  String kind;

  final saved = <SavedConnection>[];
  final open = <Workspace>[];

  /// The databases there are connections to; and, once asked, all it tells.
  final reached = <String>{};
  List<String> bases = [];

  /// What it told, by the database asked.
  Map<String, Json> seen = {};
  String? error;
  bool asking = false;

  /// Put here by hand or found.
  bool added = false;

  /// What the simulated network says of it, if it is one of its servers.
  Json? sim;
  Map<String, Object?>? _simTarget;

  /// It announces itself on this network.
  bool near = false;
  int? ms;

  /// Whether it offers TLS, and its release, told without a login.
  bool? tls;
  String release = '';

  Offset? place;

  /// The user put it there: it stays.
  bool byHand = false;
  bool folded = false;

  bool get known => saved.isNotEmpty || open.isNotEmpty || sim != null;
  String get address => port == 0 ? host : '${host.contains(':') ? '[$host]' : host}:$port';
  String get name =>
      saved.firstOrNull?.name ??
      (sim == null ? null : serverName(sim!['name'] as String)) ??
      open.firstOrNull?.title ??
      address;
  Json? get told => seen.values.firstOrNull;
  String? get version => told?['server'] as String? ?? (release.isEmpty ? null : 'nucleus $release');
  List<Json> get nodes => (told?['nodes'] as List? ?? const []).cast();
  Json? get node => nodes.where((n) => n['own'] == true).firstOrNull;

  /// For [DbMark].
  Map<String, Object?> get mark =>
      kind == 'nucleus' ? const {'driver': 'nucleus'} : {'driver': 'jdbc', 'url': 'jdbc:$kind:'};

  /// As the core calls it.
  String get core => kind == 'postgresql' ? 'postgres' : kind;
  bool get familiar => kind == 'duckdb' || _usual.containsKey(kind);
  String get kindName => switch (kind) {
    'postgresql' => 'PostgreSQL',
    'mysql' => 'MySQL',
    'mariadb' => 'MariaDB',
    'sqlserver' => 'SQL Server',
    'oracle' => 'Oracle',
    'db2' => 'Db2',
    'duckdb' => 'DuckDB',
    'clickhouse' => 'ClickHouse',
    'trino' => 'Trino',
    'nucleus' => 'nucleus',
    _ => kind,
  };

  /// A database of it there is a connection to.
  String? get some => reached.where((b) => way(b) != null).firstOrNull;

  /// What the core is to ask to be in [base]; null: there is no connection.
  Map<String, Object?>? way(String base) {
    for (final w in open) {
      if (w.linkState != 'lost' && w.linkState != 'connecting' && placeOf(w.target)?.database == base) {
        return {'conn': w.conn};
      }
    }
    // What a DuckDB attaches is seen only in the page that did it.
    if (kind == 'duckdb') return null;
    final c = saved.where((c) => placeOf(c.target)?.database == base).firstOrNull;
    if (c != null) return {'saved': c.id};
    return sim != null && base == 'nucleus' ? {'target': _simTarget} : null;
  }

  /// What the core is to ask to link [base]; where links are the whole
  /// server's, a connection to any of its databases does.
  Map<String, Object?>? through(String base) {
    final own = way(base), one = some;
    if (own != null || one == null || !seen.values.any((v) => v['wide'] == true)) return own;
    return way(one);
  }

  String get state => asking
      ? tr('Being asked')
      : sim?['fault'] != null
      ? faultName(sim!['fault'] as String)
      : error != null
      ? tr('Does not answer')
      : seen.isNotEmpty
      ? tr('Answers')
      : known
      ? tr('Not asked yet')
      : tr('No connection to it yet');
}

/// `reads`: a database reads tables of another; `follows`: a server is a
/// copy of another.
class NetLink {
  NetLink(this.kind, this.from, this.to, this.told);
  final String kind;
  final Pick from, to;
  final Json told;

  String get name => told['name'] as String? ?? '';
  String get label => kind == 'reads' ? name : tr('copy');
  bool same(NetLink o) => kind == o.kind && from == o.from && name == o.name;
}

class Network extends ChangeNotifier {
  Network(this.app) {
    app.addListener(refresh);
    app.simulation.addListener(_simulated);
    unawaited(_begin());
    // What is done to a simulated server is seen without asking.
    _timer = Timer.periodic(const Duration(seconds: 3), (_) => _watch());
  }
  late final Timer _timer;
  final _quietly = <String>{};

  void _simulated() {
    refresh();
    _watch();
  }

  void _watch() {
    if (!ready || app.simulation.state == null) return;
    for (final s in [...servers.values]) {
      if (s.sim != null) unawaited(ask(s, quietly: true));
    }
  }

  final AppState app;
  final servers = <String, NetServer>{};
  List<NetLink> links = [];
  Map<String, Object?> _places = {};
  Set<String> _folded = {}, _unfolded = {};
  List<({String host, int port})> _added = [];

  /// Links made here whose server does not tell where they lead.
  List<Json> _made = [];

  /// Those that announce themselves; not kept, as they may be gone tomorrow.
  List<Json> _near = [];
  bool ready = false, _gone = false;

  @override
  void dispose() {
    _gone = true;
    _timer.cancel();
    app
      ..removeListener(refresh)
      ..simulation.removeListener(_simulated);
    super.dispose();
  }

  Future<void> _begin() async {
    try {
      final had = await Core.slow({'op': 'setting', 'name': 'network'});
      if (had is Map) {
        _places = (had['places'] as Map? ?? const {}).cast();
        _folded = {...(had['folded'] as List? ?? const []).cast<String>()};
        _unfolded = {...(had['unfolded'] as List? ?? const []).cast<String>()};
        _made = [...(had['made'] as List? ?? const []).cast<Json>()];
        _added = [
          for (final a in had['added'] as List? ?? const [])
            (host: (a as Map)['host'] as String, port: (a['port'] as num).toInt()),
        ];
      }
    } on CoreError {
      // Begins empty.
    }
    if (_gone) return;
    ready = true;
    refresh();
    unawaited(listen());
    // Only what is open already: nobody is logged in anywhere without asking.
    for (final s in [...servers.values]) {
      if (s.open.isNotEmpty) unawaited(ask(s));
    }
  }

  /// Hears who announces itself on this network. No network, or not let to:
  /// nobody is heard, and nothing is said of it.
  Future<void> listen() async {
    try {
      _near = (await Core.slow({'op': 'network_announced'}) as List).cast();
    } on CoreError {
      return;
    }
    if (_gone) return;
    refresh();
    for (final f in _near) {
      _told(f);
    }
    notifyListeners();
  }

  /// What a server said of itself without a login.
  void _told(Json f) => servers[keyOf(f['host'] as String, f['port'] as int)]
    ?..ms = f['ms'] as int?
    ..tls = f['tls'] as bool?
    ..release = f['release'] as String? ?? '';

  void keep() => unawaited(
    Core.slow({
      'op': 'set_setting',
      'name': 'network',
      'value': {
        'places': {
          ..._places,
          for (final s in servers.values)
            if (s.place case final p? when s.byHand) s.key: [p.dx.round(), p.dy.round()],
        },
        'folded': [..._folded],
        'unfolded': [..._unfolded],
        'made': _made,
        'added': [
          for (final a in _added) {'host': a.host, 'port': a.port},
        ],
      },
    }).then<void>((_) {}, onError: (_) {}),
  );

  static String keyOf(String host, int port, [String via = '']) =>
      '${via.isEmpty ? '' : '$via>'}${_own(host) ? '127.0.0.1' : host.toLowerCase()}:$port';

  NetServer _at(Map<String, NetServer> into, String host, int port, String kind, [String via = '']) =>
      into.putIfAbsent(keyOf(host, port, via), () => NetServer(keyOf(host, port, via), host, port, kind, via));

  /// From what the app knows now; what was told is kept.
  void refresh() {
    if (_gone || !ready) return;
    final all = <String, NetServer>{};
    void take(Place? p, void Function(NetServer) f) {
      if (p == null) return;
      final s = _at(all, p.host, p.port, p.kind, p.via);
      s.kind = p.kind;
      if (p.database.isNotEmpty) s.reached.add(p.database);
      f(s);
    }

    for (final c in app.saved) {
      take(placeOf(c.target), (s) => s.saved.add(c));
    }
    for (final w in app.open) {
      take(placeOf(w.target), (s) => s.open.add(w));
    }
    for (final a in _added) {
      _at(all, a.host, a.port, 'nucleus').added = true;
    }
    // Each is known to the others by other addresses than its own.
    final simulated = <String, NetServer>{};
    for (final m in app.simulation.members) {
      final s = _at(all, '127.0.0.1', m['port'] as int, 'nucleus')
        ..sim = m
        .._simTarget = app.simulation.target(m)
        ..reached.add('nucleus');
      for (final a in (m['addresses'] as List).cast<String>()) {
        simulated[a] = s;
      }
    }
    for (final f in _near) {
      _at(all, f['host'] as String, f['port'] as int, 'nucleus').near = true;
    }
    for (final s in all.values) {
      final old = servers[s.key];
      if (old == null) continue;
      s
        ..seen = old.seen
        ..error = old.error
        ..asking = old.asking
        ..ms = old.ms
        ..tls = old.tls
        ..release = old.release
        ..place = old.place
        ..byHand = old.byHand;
    }
    // Those the others tell of.
    links = [];
    for (final s in [...all.values]) {
      for (final MapEntry(key: base, value: told) in s.seen.entries) {
        final wide = told['wide'] == true;
        for (var r in (told['reads'] as List).cast<Json>()) {
          if ((r['host'] as String).isEmpty) {
            final had = _made.where((m) => m['at'] == s.key && m['name'] == r['name']).firstOrNull;
            if (had == null) continue;
            r = {...r, 'host': had['host'], 'port': had['port'], 'database': had['database'], 'kind': ?had['kind']};
          }
          final kind = switch (r['kind']) {
            'postgres' => 'postgresql',
            final String k => k,
            _ => null,
          };
          if (kind == null) continue;
          // An address of its own machine is of that machine, not of this.
          final host = _own(r['host'] as String) && s.port != 0 ? s.host : r['host'] as String;
          final to = _at(all, host, (r['port'] as num?)?.toInt() ?? _usual[kind]!, kind);
          final there = (r['database'] as String).isEmpty && kind == 'nucleus' ? 'nucleus' : r['database'] as String;
          if (there.isNotEmpty) to.reached.add(there);
          final l = NetLink(
            'reads',
            (server: s.key, base: wide ? null : base),
            (server: to.key, base: there.isEmpty ? null : there),
            r,
          );
          // Each of its databases tells of a server's links.
          if (!links.any(l.same)) links.add(l);
        }
      }
      if (s.told?['follows'] case final String at) {
        if (readAddress(at) case final a?) {
          final to = simulated[at] ?? _at(all, _own(a.host) ? s.host : a.host, a.port, s.kind);
          links.add(NetLink('follows', (server: s.key, base: null), (server: to.key, base: null), s.told!));
        }
      }
    }
    // A node is known to the others by an address that may not be the one
    // it takes logins at.
    final nodes = {
      ...simulated,
      for (final s in all.values)
        if (s.node case final n?) n['address'] as String: s,
    };
    for (final s in [...all.values]) {
      for (final n in s.nodes) {
        final at = n['address'] as String, a = readAddress(at);
        if (n['own'] != true && !nodes.containsKey(at) && a != null) nodes[at] = _at(all, a.host, a.port, 'nucleus');
      }
    }
    for (final s in all.values) {
      final told = [
        for (final t in s.seen.values)
          for (final d in (t['databases'] as List? ?? const []).cast<Json>()) d['name'] as String,
      ];
      s.bases = {...told, ...s.reached}.toList()..sort();
      s.folded = _folded.contains(s.key) || s.bases.length > 12 && !_unfolded.contains(s.key);
      if (s.place == null && _places[s.key] is List) {
        final p = (_places[s.key] as List).cast<num>();
        s
          ..place = Offset(p[0].toDouble(), p[1].toDouble())
          ..byHand = true;
      }
    }
    servers
      ..clear()
      ..addAll(all);
    notifyListeners();
  }

  /// The servers of each cluster.
  List<Set<String>> get clusters {
    final out = <Set<String>>[];
    for (final s in servers.values) {
      if (s.nodes.length < 2) continue;
      final own = {
        s.key,
        for (final n in s.nodes)
          if (_ofNode(n['address'] as String) case final o? when n['own'] != true) o.key,
      };
      final had = out.where((c) => c.intersection(own).isNotEmpty).firstOrNull;
      had == null ? out.add(own) : had.addAll(own);
    }
    return out;
  }

  NetServer? _ofNode(String address) {
    for (final s in servers.values) {
      if (s.node?['address'] == address) return s;
      if ((s.sim?['addresses'] as List?)?.contains(address) ?? false) return s;
    }
    final a = readAddress(address);
    return a == null ? null : servers[keyOf(a.host, a.port)];
  }

  /// What the cluster [s] is in says of it.
  Json? nodeOf(NetServer s) =>
      s.node ??
      [
        for (final o in servers.values)
          for (final n in o.nodes)
            if (_ofNode(n['address'] as String)?.key == s.key) n,
      ].firstOrNull;

  /// All nodes of its cluster, as one that answers tells.
  List<Json> nodesOf(NetServer s) => s.nodes.isNotEmpty
      ? s.nodes
      : [
              for (final o in servers.values)
                if (o.nodes.any((n) => _ofNode(n['address'] as String)?.key == s.key)) o,
            ].firstOrNull?.nodes ??
            const [];

  /// Those that are to have the same as [s]: its cluster's, or its copies
  /// and what it is a copy of.
  List<NetServer> fellows(NetServer s) {
    final keys = {s.key, ...?clusters.where((c) => c.contains(s.key)).firstOrNull};
    for (var had = 0; had < keys.length;) {
      had = keys.length;
      for (final l in links) {
        if (l.kind != 'follows') continue;
        if (keys.contains(l.from.server) || keys.contains(l.to.server)) keys.addAll([l.from.server, l.to.server]);
      }
    }
    return [for (final k in keys) ?servers[k]];
  }

  /// Asks each database there is a connection to; one after another.
  /// [quietly]: what was told before stays until there is an answer.
  Future<void> ask(NetServer s, {bool quietly = false}) async {
    if (s.asking || !s.known || quietly && !_quietly.add(s.key)) return;
    if (!quietly) {
      s
        ..asking = true
        ..error = null;
      notifyListeners();
    }
    final seen = <String, Json>{};
    String? why;
    for (final base in [...s.reached]) {
      final way = s.way(base);
      if (way == null) continue;
      try {
        seen[base] = await Core.slow({'op': 'network_look', ...way}) as Json;
      } on CoreError catch (e) {
        why = e.message;
      }
      if (_gone) return;
    }
    if (quietly) _quietly.remove(s.key);
    // It may be another object by now.
    final now = servers[s.key];
    if (now == null) return;
    now
      ..asking = quietly && now.asking
      ..seen = seen
      ..error = seen.isEmpty ? why ?? tr('There is no connection to it yet') : null;
    refresh();
  }

  Future<void> askAll() async {
    await Future.wait([
      for (final s in [...servers.values])
        if (s.known) ask(s),
    ]);
  }

  void add(String host, int port, [Json? told]) {
    final key = keyOf(host, port);
    if (!servers.containsKey(key)) _added.add((host: host, port: port));
    keep();
    refresh();
    if (told != null) _told(told);
  }

  /// Where a link leads, for a server that does not tell. No login is kept.
  /// [behind]: what is behind the bridge that the link names.
  void made(NetServer s, Json link, {NetServer? behind, String? base}) {
    forget(s, link['name'] as String);
    _made.add({
      'at': s.key,
      for (final k in const ['name', 'host', 'port', 'database']) k: link[k],
      if (behind != null) ...{'host': behind.host, 'port': behind.port, 'database': base, 'kind': behind.kind},
    });
    keep();
  }

  void forget(NetServer s, String name) => _made.removeWhere((m) => m['at'] == s.key && m['name'] == name);

  void remove(NetServer s) {
    _added.removeWhere((a) => keyOf(a.host, a.port) == s.key);
    keep();
    refresh();
  }

  void fold(NetServer s) {
    (s.folded ? _folded : _unfolded).remove(s.key);
    (s.folded ? _unfolded : _folded).add(s.key);
    keep();
    refresh();
  }

  /// The databases drawn: folded, those that are linked.
  List<String> shown(NetServer s) => !s.folded
      ? s.bases
      : [
          for (final b in s.bases)
            if (links.any((l) => l.from == (server: s.key, base: b) || l.to == (server: s.key, base: b))) b,
        ];

  double orbit(NetServer s) => max(98, shown(s).length * 62 / _arc);

  /// Of what the places were made.
  String _drawn = '';

  /// Gives a place to all that the user has not put somewhere, when there is
  /// something new; [anew]: to all. Whether anything has moved.
  bool arrange({bool anew = false}) {
    final now = [
      for (final s in servers.values) '${s.key} ${shown(s).length}',
      for (final l in links) '${l.from} ${l.to}',
      for (final c in clusters) c.join(' '),
    ].join('\n');
    if (now == _drawn && !anew) return false;
    _drawn = now;
    if (anew) _places = {};
    for (final s in servers.values) {
      if (anew) s.byHand = false;
      if (!s.byHand) s.place = null;
    }
    final free = [
      for (final s in servers.values)
        if (s.place == null) s,
    ];
    if (free.isEmpty) return false;
    var top = 0.0;
    for (final s in servers.values) {
      if (s.place case final p?) top = max(top, p.dy + orbit(s) + 150);
    }
    // Those linked, or of one cluster, stand together: around the one with
    // the most links.
    final near = <String, Set<String>>{for (final s in free) s.key: {}}, degree = <String, int>{};
    void join(String a, String b) {
      if (!near.containsKey(a) || !near.containsKey(b) || a == b) return;
      near[a]!.add(b);
      near[b]!.add(a);
    }

    for (final l in links) {
      join(l.from.server, l.to.server);
      if (l.from.server == l.to.server) continue;
      for (final k in [l.from.server, l.to.server]) {
        degree[k] = (degree[k] ?? 0) + 1;
      }
    }
    for (final c in clusters) {
      for (final k in c) {
        join(c.first, k);
      }
    }
    final left = {for (final s in free) s.key}, groups = <(List<NetServer>, Rect)>[];
    while (left.isNotEmpty) {
      final keys = <String>[], next = [left.first];
      while (next.isNotEmpty) {
        final k = next.removeLast();
        if (!left.remove(k)) continue;
        keys.add(k);
        next.addAll(near[k]!);
      }
      final all = [for (final k in keys) servers[k]!]..sort((a, b) => (degree[b.key] ?? 0) - (degree[a.key] ?? 0));
      final far = 2 * all.map(orbit).reduce(max) + 120;
      double ring(int n) => n < 2 ? 0 : max(far, far / (2 * sin(pi / n)));
      final linked = (degree[all.first.key] ?? 0) > 0;
      if (all.length < 3) {
        for (final (i, s) in all.indexed) {
          s.place = Offset(far * i, 0);
        }
      } else {
        final around = linked ? all.skip(1).toList() : all;
        if (linked) all.first.place = Offset.zero;
        // Without one in the middle they may stand closer.
        final r = linked ? ring(around.length) : far / (2 * sin(pi / around.length));
        for (final (i, s) in around.indexed) {
          s.place = Offset.fromDirection((linked ? -pi / 6 : -pi / 2) + i * 2 * pi / around.length, r);
        }
      }
      final box = all
          .map((s) => Rect.fromCircle(center: s.place!, radius: orbit(s) + 70))
          .reduce((a, b) => a.expandToInclude(b));
      groups.add((all, box));
    }
    groups.sort((a, b) => b.$2.height.compareTo(a.$2.height));
    final area = groups.fold(0.0, (n, g) => n + g.$2.width * g.$2.height);
    final width = max(sqrt(area * 1.9), groups.map((g) => g.$2.width).reduce(max));
    var (x, y, tall) = (0.0, top, 0.0);
    for (final (all, box) in groups) {
      if (x > 0 && x + box.width > width) (x, y, tall) = (0, y + tall, 0);
      for (final s in all) {
        s.place = s.place! - box.topLeft + Offset(x, y);
      }
      x += box.width;
      tall = max(tall, box.height);
    }
    return true;
  }

  /// Of the circle around a server, what is not needed for its name below.
  static const _arc = 290 * pi / 180;

  /// Where its databases stand around it: a linked one on the side of what
  /// it is linked to.
  Map<String, double> _angles(NetServer s) {
    final all = shown(s), middle = s.place ?? Offset.zero;
    final wanted = <String, double>{};
    for (final l in links) {
      for (final (me, other) in [(l.from, l.to), (l.to, l.from)]) {
        if (me.server != s.key || me.base == null || other.server == s.key) continue;
        wanted[me.base!] ??= ((servers[other.server]?.place ?? middle) - middle).direction;
      }
    }
    final step = _arc / max(1, all.length), begin = pi / 2 + (2 * pi - _arc) / 2 + step / 2;
    final free = [for (var i = 0; i < all.length; i++) begin + i * step], out = <String, double>{};
    double apart(double a, double b) => acos(cos(a - b).clamp(-1, 1));
    for (final b in [...all.where(wanted.containsKey), ...all.where((b) => !wanted.containsKey(b))]) {
      final to = wanted[b];
      if (to != null && all.length == 1) {
        // Alone it stands just there, unless its server's name does.
        out[b] = apart(to, pi / 2) < (2 * pi - _arc) / 2 ? (cos(to) < 0 ? begin - step / 2 : begin + step / 2) : to;
        continue;
      }
      final at = to == null ? free.first : free.reduce((x, y) => apart(y, to) < apart(x, to) ? y : x);
      free.remove(at);
      out[b] = at;
    }
    return out;
  }

  /// Where a server or a database stands.
  Offset at(Pick p) {
    final s = servers[p.server]!, middle = s.place ?? Offset.zero;
    if (p.base == null) return middle;
    final angle = _angles(s)[p.base];
    return angle == null ? middle : middle + Offset.fromDirection(angle, orbit(s));
  }

  Rect get bounds {
    Rect? out;
    for (final s in servers.values) {
      final r = Rect.fromCircle(center: s.place ?? Offset.zero, radius: orbit(s) + 60);
      out = out?.expandToInclude(r) ?? r;
    }
    return out ?? Rect.zero;
  }
}

const _ball = 42.0;
const _drum = Size(30, 34);

/// The graph, on the screen and in a file.
class NetDrawing {
  NetDrawing(this.net, ColorScheme c, this.current) : scheme = c, dark = c.brightness == Brightness.dark;
  final Network net;
  final ColorScheme scheme;
  final bool dark;
  final Pick? current;

  Color _hue(double h, [double s = 0.6, double? l]) => HSLColor.fromAHSL(1, h, s, l ?? (dark ? 0.62 : 0.42)).toColor();
  Color get linked => _hue(140);
  Color get here => _hue(32, 0.85, dark ? 0.6 : 0.45);

  void _say(
    Canvas canvas,
    String text,
    Offset top, {
    double size = 12,
    Color? color,
    bool bold = false,
    double width = 170,
  }) {
    final t = TextPainter(
      text: TextSpan(
        text: text,
        style: TextStyle(
          fontSize: size,
          height: 1.2,
          color: color ?? scheme.onSurface,
          fontWeight: bold ? FontWeight.w600 : null,
        ),
      ),
      textDirection: TextDirection.ltr,
      maxLines: 1,
      ellipsis: '…',
    )..layout(maxWidth: width);
    final at = top - Offset(t.width / 2, 0);
    // Lines run behind it.
    canvas.drawRRect(
      RRect.fromRectAndRadius((at & t.size).inflate(2), const Radius.circular(4)),
      Paint()..color = scheme.surface.withValues(alpha: 0.8),
    );
    t
      ..paint(canvas, at)
      ..dispose();
  }

  void _icon(Canvas canvas, IconData icon, Offset middle, double size, Color color) {
    final t = TextPainter(
      text: TextSpan(
        text: String.fromCharCode(icon.codePoint),
        style: TextStyle(fontFamily: icon.fontFamily, package: icon.fontPackage, fontSize: size, color: color),
      ),
      textDirection: TextDirection.ltr,
    )..layout();
    t
      ..paint(canvas, middle - t.size.center(Offset.zero))
      ..dispose();
  }

  /// What kind it is: its mark, or its name where the mark is not free to use.
  void _mark(Canvas canvas, NetServer s, Offset c) {
    if (s.kind == 'nucleus') {
      // Its own mark is a sphere already: the rings go around this one.
      Paint ring(double width, double seen) => Paint()
        ..style = PaintingStyle.stroke
        ..strokeWidth = width
        ..color = Colors.white.withValues(alpha: seen);
      final solid = Paint()..color = Colors.white.withValues(alpha: 0.92);
      canvas
        ..drawPath(_dashed(Path()..addOval(Rect.fromCircle(center: c, radius: 32)), 4, 4.4), ring(1.4, 0.4))
        ..drawCircle(c, 21, ring(2, 0.75))
        ..drawCircle(c, 8.5, solid)
        ..drawCircle(c + const Offset(21, 0), 3.6, solid);
      return;
    }
    if (!s.familiar) return _icon(canvas, Icons.dns_outlined, c, 28, Colors.white);
    // Those two are low and wide.
    final size = s.kind == 'mysql' || s.kind == 'mariadb' ? 54.0 : 40.0;
    if (DbMark.paint(canvas, s.kind, c, size, Colors.white)) return;
    final t = TextPainter(
      text: TextSpan(
        text: s.kindName.replaceAll(' ', '\n'),
        style: const TextStyle(fontSize: 16, height: 1.1, color: Colors.white, fontWeight: FontWeight.w700),
      ),
      textAlign: TextAlign.center,
      textDirection: TextDirection.ltr,
    )..layout();
    t
      ..paint(canvas, c - t.size.center(Offset.zero))
      ..dispose();
  }

  void _sphere(Canvas canvas, NetServer s) {
    final c = s.place!, ball = Rect.fromCircle(center: c, radius: _ball);
    final live = s.seen.isNotEmpty;
    final color = live ? _hue(226, 0.75, dark ? 0.6 : 0.55) : _hue(226, s.known ? 0.3 : 0.06, dark ? 0.45 : 0.62);
    canvas
      ..drawOval(
        Rect.fromCenter(center: c + const Offset(0, _ball + 3), width: _ball * 1.5, height: 11),
        Paint()
          ..color = Colors.black.withValues(alpha: dark ? 0.5 : 0.22)
          ..maskFilter = const MaskFilter.blur(BlurStyle.normal, 5),
      )
      ..drawCircle(
        c,
        _ball,
        Paint()
          ..shader = ui.Gradient.radial(
            c - const Offset(_ball * 0.35, _ball * 0.4),
            _ball * 1.45,
            [Color.lerp(color, Colors.white, 0.6)!, color, Color.lerp(color, Colors.black, 0.45)!],
            const [0, 0.45, 1],
          ),
      )
      ..drawOval(
        Rect.fromCenter(center: c - const Offset(_ball * 0.3, _ball * 0.58), width: _ball * 0.75, height: _ball * 0.36),
        Paint()
          ..color = Colors.white.withValues(alpha: 0.28)
          ..maskFilter = const MaskFilter.blur(BlurStyle.normal, 3),
      );
    _mark(canvas, s, c);
    if (!s.known) {
      canvas.drawPath(
        _dashed(Path()..addOval(ball.inflate(4))),
        Paint()
          ..style = PaintingStyle.stroke
          ..color = scheme.outline,
      );
    }
    if (s.error != null) {
      final at = c + const Offset(_ball * 0.72, -_ball * 0.72);
      canvas.drawCircle(at, 11, Paint()..color = scheme.error);
      _icon(canvas, Icons.priority_high, at, 14, scheme.onError);
    } else if (s.folded) {
      final at = c + const Offset(_ball * 0.72, -_ball * 0.72);
      canvas.drawCircle(at, 13, Paint()..color = scheme.secondaryContainer);
      _say(canvas, '${s.bases.length}', at - const Offset(0, 7), size: 11, bold: true);
    }
    _say(canvas, s.name, c + const Offset(0, _ball + 8), bold: true, width: 2 * net.orbit(s) - 34);
    if (s.name != s.address) {
      _say(canvas, s.address, c + const Offset(0, _ball + 24), size: 10.5, color: scheme.onSurfaceVariant);
    }
    if (s.sim != null) {
      canvas.drawPath(
        _dashed(Path()..addOval(ball.inflate(5))),
        Paint()
          ..style = PaintingStyle.stroke
          ..strokeWidth = 2
          ..color = here,
      );
      _say(canvas, _simulatedAs(s), c + const Offset(0, _ball + 38), size: 10.5, color: here, bold: true);
    }
  }

  String _simulatedAs(NetServer s) => switch (s.sim!['fault']) {
    final String f => '${tr('simulated')} · ${faultName(f).toLowerCase()}',
    _ => tr('simulated'),
  };

  void _cylinder(Canvas canvas, Offset c, String name, {required bool live, required bool current}) {
    final color = _hue(195, live ? 0.75 : 0.2, dark ? 0.5 : 0.48);
    final (w, h) = (_drum.width, _drum.height);
    const lid = 9.0;
    final box = Rect.fromCenter(center: c, width: w, height: h);
    final top = Rect.fromLTWH(box.left, box.top, w, lid), foot = Rect.fromLTWH(box.left, box.bottom - lid, w, lid);
    canvas
      ..drawPath(
        Path()
          ..moveTo(box.left, box.top + lid / 2)
          ..lineTo(box.left, box.bottom - lid / 2)
          ..arcTo(foot, pi, -pi, false)
          ..lineTo(box.right, box.top + lid / 2)
          ..close(),
        Paint()
          ..shader = ui.Gradient.linear(
            box.centerLeft,
            box.centerRight,
            [
              Color.lerp(color, Colors.black, 0.2)!,
              Color.lerp(color, Colors.white, 0.35)!,
              Color.lerp(color, Colors.black, 0.35)!,
            ],
            const [0, 0.35, 1],
          ),
      )
      ..drawOval(top, Paint()..color = Color.lerp(color, Colors.white, 0.5)!);
    final ring = Paint()
      ..style = PaintingStyle.stroke
      ..color = Color.lerp(color, Colors.black, 0.4)!.withValues(alpha: 0.6);
    for (final y in [h * 0.33, h * 0.58]) {
      canvas.drawArc(top.shift(Offset(0, y)), 0, pi, false, ring);
    }
    if (current) {
      canvas.drawCircle(
        c,
        27,
        Paint()
          ..style = PaintingStyle.stroke
          ..strokeWidth = 3
          ..color = here,
      );
    }
    _say(canvas, name, c + Offset(0, h / 2 + (current ? 11 : 4)), size: 11, width: 110, bold: current);
  }

  static Path _dashed(Path whole, [double on = 7, double off = 5]) {
    final out = Path();
    for (final m in whole.computeMetrics()) {
      for (var at = 0.0; at < m.length; at += on + off) {
        out.addPath(m.extractPath(at, min(at + on, m.length)), Offset.zero);
      }
    }
    return out;
  }

  /// Bent a little, so that two between the same places are both seen.
  Path pathOf(NetLink l) {
    final a = net.at(l.from), b = net.at(l.to);
    double room(Pick p) => p.base == null || !net.shown(net.servers[p.server]!).contains(p.base) ? _ball + 5 : 29;
    final d = b - a, len = d.distance;
    if (len < 1) return Path();
    final turns = net.links.where((o) => o.from == l.from && o.to == l.to).toList().indexWhere(l.same);
    final bend = a + d / 2 + Offset(-d.dy, d.dx) * (0.12 + 0.12 * max(0, turns));
    final whole = Path()
      ..moveTo(a.dx, a.dy)
      ..quadraticBezierTo(bend.dx, bend.dy, b.dx, b.dy);
    final m = whole.computeMetrics().firstOrNull;
    if (m == null || m.length < room(l.from) + room(l.to)) return Path();
    // The arrow ends before what is written under it.
    var start = room(l.from);
    final name = l.from.base ?? net.servers[l.from.server]!.name, server = start > _ball;
    final wide = min(name.length * (server ? 7.0 : 6.0), server ? 150.0 : 110.0) / 2 + 4;
    final said = Rect.fromLTRB(a.dx - wide, a.dy, a.dx + wide, a.dy + (server ? _ball + 42 : 40));
    while (start < m.length - room(l.to) - 20 && said.contains(m.getTangentForOffset(start)!.position)) {
      start += 2;
    }
    return m.extractPath(start, m.length - room(l.to));
  }

  /// Its line; or what is written on it, which no other's line may hide.
  void _link(Canvas canvas, NetLink l, bool chosen, {required bool line}) {
    final path = pathOf(l), m = path.computeMetrics().firstOrNull;
    if (m == null) return;
    final color = l.kind == 'reads' ? linked : _hue(280);
    if (line) {
      final pen = Paint()
        ..style = PaintingStyle.stroke
        ..strokeWidth = chosen ? 4 : 2.2
        ..color = color;
      canvas.drawPath(l.kind == 'reads' ? _dashed(path) : path, pen);
      return;
    }
    final middle = m.getTangentForOffset(m.length / 2)!.position;
    _say(canvas, l.label, middle - const Offset(0, 7), size: 11, color: color, bold: true, width: 130);
  }

  void _arrow(Canvas canvas, NetLink l) {
    final m = pathOf(l).computeMetrics().firstOrNull;
    if (m == null) return;
    final color = l.kind == 'reads' ? linked : _hue(280);
    // The arrow: from where the rows come, to who reads them.
    final head = m.getTangentForOffset(min(2, m.length))!, way = head.vector;
    final tip = m.getTangentForOffset(0)!.position, side = Offset(-way.dy, way.dx);
    canvas.drawPath(
      Path()..addPolygon([tip, tip + way * 12 + side * 6, tip + way * 12 - side * 6], true),
      Paint()..color = color,
    );
  }

  /// Around each cluster: its frame, colour and number of nodes.
  List<(Rect, Color, int)> _frames() => [
    for (final (i, c) in net.clusters.indexed)
      (
        [
          for (final k in c)
            if (net.servers[k] case final s?) Rect.fromCircle(center: s.place!, radius: net.orbit(s) + 44),
        ].reduce((a, b) => a.expandToInclude(b)),
        _hue([265.0, 45.0, 170.0, 330.0][i % 4]),
        c.length,
      ),
  ];

  void paint(Canvas canvas, {List<Pick> chosen = const [], NetLink? link, Pick? over, (Pick, Offset)? pulled}) {
    for (final (box, color, count) in _frames()) {
      final frame = RRect.fromRectAndRadius(box, const Radius.circular(28));
      canvas
        ..drawRRect(frame, Paint()..color = color.withValues(alpha: 0.07))
        ..drawRRect(
          frame,
          Paint()
            ..style = PaintingStyle.stroke
            ..color = color,
        );
      _say(canvas, tr('Cluster of {0} nodes', [count]), box.topCenter + const Offset(0, 8), color: color, bold: true);
    }
    final spoke = Paint()
      ..color = scheme.outline
      ..strokeWidth = 1.4;
    for (final s in net.servers.values) {
      for (final b in net.shown(s)) {
        canvas.drawLine(s.place!, net.at((server: s.key, base: b)), spoke);
      }
    }
    for (final line in [true, false]) {
      for (final l in net.links) {
        _link(canvas, l, link != null && l.same(link), line: line);
      }
    }
    for (final l in net.links) {
      _arrow(canvas, l);
    }
    for (final p in {...chosen, ?over}) {
      if (!net.servers.containsKey(p.server)) continue;
      canvas.drawCircle(
        net.at(p),
        p.base == null ? _ball + 9 : 32,
        Paint()..color = scheme.primary.withValues(alpha: p == over ? 0.35 : 0.22),
      );
    }
    for (final s in net.servers.values) {
      _sphere(canvas, s);
      for (final b in net.shown(s)) {
        final p = (server: s.key, base: b);
        _cylinder(canvas, net.at(p), b, live: s.seen.containsKey(b) || s.seen.isNotEmpty, current: p == current);
      }
    }
    if (pulled case (final from, final to)) {
      final a = net.at(from);
      canvas
        ..drawPath(
          _dashed(
            Path()
              ..moveTo(a.dx, a.dy)
              ..lineTo(to.dx, to.dy),
          ),
          Paint()
            ..style = PaintingStyle.stroke
            ..strokeWidth = 3
            ..color = linked,
        )
        ..drawCircle(to, 6, Paint()..color = linked);
    }
  }

  /// The same for a file that is drawn at any size: plainer, as it has no
  /// light on its spheres but a gradient, and a name for a mark.
  String svg() {
    String hex(Color c) => '#${(c.toARGB32() & 0xFFFFFF).toRadixString(16).padLeft(6, '0')}';
    String plain(String s) =>
        s.replaceAll('&', '&amp;').replaceAll('<', '&lt;').replaceAll('>', '&gt;').replaceAll('"', '&quot;');
    String n(double v) => v.toStringAsFixed(1);
    final b = net.bounds, out = StringBuffer();
    void say(String text, Offset at, {double size = 12, Color? color, bool bold = false}) => out.writeln(
      '<text x="${n(at.dx)}" y="${n(at.dy + size)}" font-size="$size" text-anchor="middle" '
      '${bold ? 'font-weight="600" ' : ''}fill="${hex(color ?? scheme.onSurface)}" '
      'stroke="${hex(scheme.surface)}" stroke-width="3" paint-order="stroke">${plain(text)}</text>',
    );
    String along(Path p) => [
      for (final m in p.computeMetrics())
        for (var i = 0; i <= 24; i++)
          if (m.getTangentForOffset(m.length * i / 24)?.position case final at?)
            '${i == 0 ? 'M' : 'L'}${n(at.dx)} ${n(at.dy)}',
    ].join();
    final live = _hue(226, 0.75, dark ? 0.6 : 0.55), rest = _hue(226, 0.3, dark ? 0.45 : 0.62);
    final drum = _hue(195, 0.75, dark ? 0.5 : 0.48), drumAtRest = _hue(195, 0.2, dark ? 0.5 : 0.48);
    out
      ..writeln('<?xml version="1.0" encoding="UTF-8"?>')
      ..writeln(
        '<svg xmlns="http://www.w3.org/2000/svg" width="${n(b.width)}" height="${n(b.height)}" '
        'viewBox="${n(b.left)} ${n(b.top)} ${n(b.width)} ${n(b.height)}" '
        'font-family="system-ui, -apple-system, Segoe UI, Roboto, sans-serif">',
      )
      ..writeln('<defs>');
    for (final (id, color) in [('live', live), ('rest', rest)]) {
      out.writeln(
        '<radialGradient id="$id" cx="0.33" cy="0.3" r="0.72"><stop offset="0" stop-color="${hex(Color.lerp(color, Colors.white, 0.6)!)}"/>'
        '<stop offset="0.45" stop-color="${hex(color)}"/><stop offset="1" stop-color="${hex(Color.lerp(color, Colors.black, 0.45)!)}"/></radialGradient>',
      );
    }
    out
      ..writeln('</defs>')
      ..writeln('<rect x="${n(b.left)}" y="${n(b.top)}" width="100%" height="100%" fill="${hex(scheme.surface)}"/>');
    for (final (box, color, count) in _frames()) {
      out.writeln(
        '<rect x="${n(box.left)}" y="${n(box.top)}" width="${n(box.width)}" height="${n(box.height)}" rx="28" '
        'fill="${hex(color)}" fill-opacity="0.07" stroke="${hex(color)}"/>',
      );
      say(tr('Cluster of {0} nodes', [count]), box.topCenter + const Offset(0, 8), color: color, bold: true);
    }
    for (final s in net.servers.values) {
      for (final base in net.shown(s)) {
        final a = s.place!, z = net.at((server: s.key, base: base));
        out.writeln(
          '<line x1="${n(a.dx)}" y1="${n(a.dy)}" x2="${n(z.dx)}" y2="${n(z.dy)}" stroke="${hex(scheme.outline)}" stroke-width="1.4"/>',
        );
      }
    }
    for (final l in net.links) {
      final path = pathOf(l), m = path.computeMetrics().firstOrNull;
      if (m == null) continue;
      final color = l.kind == 'reads' ? linked : _hue(280);
      final tip = m.getTangentForOffset(0)!.position, way = m.getTangentForOffset(min(2, m.length))!.vector;
      final side = Offset(-way.dy, way.dx), p = tip + way * 12 + side * 6, q = tip + way * 12 - side * 6;
      out
        ..writeln(
          '<path d="${along(path)}" fill="none" stroke="${hex(color)}" stroke-width="2.2"${l.kind == 'reads' ? ' stroke-dasharray="7 5"' : ''}/>',
        )
        ..writeln(
          '<path d="M${n(tip.dx)} ${n(tip.dy)}L${n(p.dx)} ${n(p.dy)}L${n(q.dx)} ${n(q.dy)}Z" fill="${hex(color)}"/>',
        );
      say(
        l.label,
        m.getTangentForOffset(m.length / 2)!.position - const Offset(0, 7),
        size: 11,
        color: color,
        bold: true,
      );
    }
    for (final s in net.servers.values) {
      final c = s.place!;
      out.writeln(
        '<circle cx="${n(c.dx)}" cy="${n(c.dy)}" r="$_ball" fill="url(#${s.seen.isNotEmpty ? 'live' : 'rest'})"/>',
      );
      if (s.sim != null || !s.known) {
        out.writeln(
          '<circle cx="${n(c.dx)}" cy="${n(c.dy)}" r="${_ball + 5}" fill="none" stroke-dasharray="7 5" '
          'stroke="${hex(s.sim != null ? here : scheme.outline)}"/>',
        );
      }
      out.writeln(
        '<text x="${n(c.dx)}" y="${n(c.dy + 4)}" font-size="12" font-weight="700" text-anchor="middle" fill="#ffffff">${plain(s.kindName)}</text>',
      );
      if (s.error != null) {
        final at = c + const Offset(_ball * 0.72, -_ball * 0.72);
        out
          ..writeln('<circle cx="${n(at.dx)}" cy="${n(at.dy)}" r="11" fill="${hex(scheme.error)}"/>')
          ..writeln(
            '<text x="${n(at.dx)}" y="${n(at.dy + 5)}" font-size="14" font-weight="700" text-anchor="middle" fill="${hex(scheme.onError)}">!</text>',
          );
      }
      say(s.name, c + const Offset(0, _ball + 8), bold: true);
      if (s.name != s.address) {
        say(s.address, c + const Offset(0, _ball + 24), size: 10.5, color: scheme.onSurfaceVariant);
      }
      if (s.sim != null) {
        say(_simulatedAs(s), c + const Offset(0, _ball + 38), size: 10.5, color: here, bold: true);
      }
      for (final base in net.shown(s)) {
        final at = net.at((server: s.key, base: base)), color = s.seen.isNotEmpty ? drum : drumAtRest;
        final (x, y, w, h) = (at.dx - _drum.width / 2, at.dy - _drum.height / 2, _drum.width, _drum.height);
        out
          ..writeln(
            '<path d="M${n(x)} ${n(y + 4.5)}V${n(y + h - 4.5)}A${n(w / 2)} 4.5 0 0 0 ${n(x + w)} ${n(y + h - 4.5)}V${n(y + 4.5)}Z" fill="${hex(color)}"/>',
          )
          ..writeln(
            '<ellipse cx="${n(at.dx)}" cy="${n(y + 4.5)}" rx="${n(w / 2)}" ry="4.5" fill="${hex(Color.lerp(color, Colors.white, 0.5)!)}"/>',
          );
        say(base, at + Offset(0, h / 2 + 4), size: 11);
      }
    }
    out.writeln('</svg>');
    return out.toString();
  }

  Future<List<int>> png() async {
    final b = net.bounds, scale = min(2.0, 8000 / max(b.width, b.height));
    final recorder = ui.PictureRecorder();
    final canvas = Canvas(recorder)
      ..scale(scale)
      ..translate(-b.left, -b.top)
      ..drawRect(b, Paint()..color = scheme.surface);
    paint(canvas);
    final picture = recorder.endRecording();
    final image = await picture.toImage((b.width * scale).ceil(), (b.height * scale).ceil());
    final bytes = await image.toByteData(format: ui.ImageByteFormat.png);
    picture.dispose();
    image.dispose();
    return bytes!.buffer.asUint8List();
  }
}

class _GraphPainter extends CustomPainter {
  _GraphPainter(this.drawing, this.origin, this.scale, this.chosen, this.link, this.over, this.pulled);
  final NetDrawing drawing;
  final Offset origin;
  final double scale;
  final List<Pick> chosen;
  final NetLink? link;
  final Pick? over;
  final (Pick, Offset)? pulled;

  @override
  void paint(Canvas canvas, Size size) {
    canvas
      ..drawRect(Offset.zero & size, Paint()..color = drawing.scheme.surface)
      ..scale(scale)
      ..translate(-origin.dx, -origin.dy);
    drawing.paint(canvas, chosen: chosen, link: link, over: over, pulled: pulled);
  }

  /// Servers move without the drawing being another.
  @override
  bool shouldRepaint(_GraphPainter old) => true;
}

class NetworkPage extends StatefulWidget {
  const NetworkPage(this.app, {super.key});
  final AppState app;

  static Future<void> show(BuildContext context, AppState app) =>
      Navigator.of(context).push(MaterialPageRoute<void>(builder: (_) => NetworkPage(app)));

  @override
  State<NetworkPage> createState() => NetworkPageState();
}

class NetworkPageState extends State<NetworkPage> {
  late final net = Network(widget.app)..addListener(_changed);

  /// Null until it is chosen: a list where there is little room.
  bool? _asList;

  /// One, or two that are to be linked; or a link.
  List<Pick> chosen = [];
  NetLink? link;

  /// Of which the other end is to be chosen.
  Pick? _linking;

  Offset _origin = Offset.zero, _last = Offset.zero, _down = Offset.zero;
  double _scale = 1, _from = 1;
  Size _view = Size.zero;
  bool _fit = true;

  /// The paper was moved by hand: it stays where it was put.
  bool _moved = false;
  NetServer? _held;
  (Pick, Offset)? _pulled;
  Pick? _over;
  (Object, Offset)? _hover;

  AppState get app => widget.app;

  Pick? get _current {
    final p = placeOf(app.active?.target);
    return p == null ? null : (server: Network.keyOf(p.host, p.port, p.via), base: p.database);
  }

  @override
  void dispose() {
    net
      ..removeListener(_changed)
      ..dispose();
    super.dispose();
  }

  void _changed() {
    if (!mounted) return;
    setState(() {
      if (net.arrange()) _fit = true;
      bool there(Pick p) =>
          net.servers[p.server]?.bases.contains(p.base ?? net.servers[p.server]!.bases.firstOrNull) ?? false;
      chosen = [
        for (final p in chosen)
          if (p.base == null ? net.servers.containsKey(p.server) : there(p)) p,
      ];
      if (link case final l?) link = net.links.where(l.same).firstOrNull;
      _hover = null;
      _held = _held == null ? null : net.servers[_held!.key];
      if (_linking case final p? when !net.servers.containsKey(p.server)) _linking = null;
    });
  }

  @override
  void initState() {
    super.initState();
    unawaited(
      DbMark.ready().then((_) {
        if (mounted) setState(() {});
      }),
    );
  }

  // ---------------------------------------------------------------- choice

  void _choose(Pick? p) {
    if (_linking case final from? when p != null) {
      setState(() => _linking = null);
      unawaited(_join(from, p));
      return;
    }
    setState(() {
      chosen = [?p];
      link = null;
    });
  }

  void _tick(Pick p) => setState(() {
    link = null;
    chosen = chosen.contains(p) ? [...chosen.where((c) => c != p)] : [...chosen.skip(max(0, chosen.length - 1)), p];
  });

  /// Two put together: what can be made of them is asked, and shown before
  /// anything is done.
  Future<void> _join(Pick a, Pick b) async {
    final from = net.servers[a.server], to = net.servers[b.server];
    if (from == null || to == null || a == b) return;
    var how = 'reads';
    if (a.base == null && b.base == null) {
      if (a.server == b.server) return;
      if (from.kind == 'nucleus' && to.kind == 'nucleus') {
        final asked = await askHow(context, from, to);
        if (asked == null || !mounted) return;
        how = asked;
      }
    }
    if (!mounted) return;
    if (how == 'reads') {
      final made = await LinkPage.show(context, net, a, b);
      if (made == null || !mounted) return;
      final s = net.servers[made.server];
      if (s != null) await net.ask(s);
      if (mounted) _choose(made);
    } else {
      await CommandsPage.show(context, net, how, [from, to]);
    }
  }

  @visibleForTesting
  void pick(Pick p) => _choose(p);
  @visibleForTesting
  Future<void> join(Pick a, Pick b) => _join(a, b);

  /// Where it is in the window.
  @visibleForTesting
  Offset onScreen(Pick p) =>
      (_paper.currentContext!.findRenderObject()! as RenderBox).localToGlobal((net.at(p) - _origin) * _scale);
  final _paper = GlobalKey();

  // ---------------------------------------------------------------- paper

  void _whole() {
    final b = net.bounds;
    if (b.isEmpty || _view.isEmpty) return;
    // On a narrow paper nothing stands below the zoom buttons.
    final top = _view.width < 700 ? 60.0 : 0.0, tall = max(1.0, _view.height - top);
    _scale = min(_view.width / b.width, tall / b.height).clamp(0.05, 1.2);
    _origin = b.center - Offset(_view.width / 2, top + tall / 2) / _scale;
  }

  void _zoom(double by, [Offset? at]) => setState(() {
    _moved = true;
    final p = at ?? _view.center(Offset.zero), under = _origin + p / _scale;
    _scale = (_scale * by).clamp(0.05, 4);
    _origin = under - p / _scale;
  });

  Offset _on(Offset p) => _origin + p / _scale;

  /// A [Pick] or a [NetLink].
  Object? _hit(Offset p) {
    final at = _on(p);
    for (final s in net.servers.values) {
      for (final b in net.shown(s)) {
        final one = (server: s.key, base: b);
        if ((net.at(one) - at).distance < 26) return one;
      }
      if ((s.place! - at).distance < _ball + 4) return (server: s.key, base: null as String?);
    }
    final drawing = NetDrawing(net, Theme.of(context).colorScheme, null);
    for (final l in net.links) {
      for (final m in drawing.pathOf(l).computeMetrics()) {
        for (var x = 0.0; x < m.length; x += 8) {
          if ((m.getTangentForOffset(x)!.position - at).distance < 10 / min(1, _scale)) return l;
        }
      }
    }
    return null;
  }

  void _begin(ScaleStartDetails e) {
    _last = e.localFocalPoint;
    _from = _scale;
    _held = _pulled = null;
    if (e.pointerCount != 1 || e.kind == PointerDeviceKind.trackpad) return;
    // Where it was pressed: it has moved since.
    _last = _down;
    if (_hit(_down) case final Pick p) {
      // A database is pulled to another; a server is moved, and linked by
      // the button of its panel or by its rim.
      final s = net.servers[p.server]!;
      final rim = p.base == null && (s.place! - _on(_down)).distance > _ball - 11;
      if (p.base != null || rim) {
        _pulled = (p, _on(e.localFocalPoint));
      } else {
        _held = s;
      }
    }
  }

  void _slide(ScaleUpdateDetails e) => setState(() {
    final moved = e.localFocalPoint - _last;
    _last = e.localFocalPoint;
    _hover = null;
    if (e.pointerCount == 1) {
      if (_pulled case (final from, _)) {
        _pulled = (from, _on(e.localFocalPoint));
        final to = _hit(e.localFocalPoint);
        _over = to is Pick && to != from ? to : null;
        return;
      }
      if (_held case final s?) {
        s.place = s.place! + moved / _scale;
        return;
      }
    }
    _held = _pulled = _over = null;
    _moved = true;
    final under = _origin + (e.localFocalPoint - moved) / _scale;
    _scale = (_from * e.scale).clamp(0.05, 4);
    _origin = under - e.localFocalPoint / _scale;
  });

  void _end(ScaleEndDetails _) {
    final from = _pulled?.$1, to = _over;
    if (_held case final s?) {
      s.byHand = true;
      net.keep();
    }
    setState(() => _held = _pulled = _over = null);
    if (from != null && to != null) unawaited(_join(from, to));
  }

  void _pointed(Offset p) {
    final on = _hit(p);
    if (on == null && _hover == null) return;
    setState(() => _hover = on == null ? null : (on, p));
  }

  // --------------------------------------------------------------- actions

  /// The page is left for the one opened.
  Future<void> _open(NetServer s, String? base) async {
    final nav = Navigator.of(context), before = app.active;
    final w = s.open.where((w) => base == null || placeOf(w.target)?.database == base).firstOrNull;
    final c = s.saved.where((c) => base == null || placeOf(c.target)?.database == base).firstOrNull;
    if (w != null) {
      app.show(w);
    } else if (c != null) {
      await openPage(context, app, c.name, saved: c);
      if (app.active == before) return;
    } else if (s._simTarget case final target?) {
      await openPage(context, app, s.name, target: {...target, 'database': ?base});
      if (app.active == before) return;
    } else {
      return _connect(s, base);
    }
    if (nav.mounted) nav.popUntil((r) => r.isFirst);
  }

  Future<void> _connect(NetServer s, String? base) async {
    if (s.kind != 'nucleus') {
      // Its driver and address are chosen there.
      return showConnectionForm(context, app);
    }
    await showConnectionForm(
      context,
      app,
      start: {
        ...?(s.saved.firstOrNull?.target),
        'driver': 'nucleus',
        'host': s.host,
        'port': s.port,
        'database': ?base,
        if (s.tls == true) 'tls': true,
      },
    );
    final now = net.servers[s.key];
    if (mounted && now != null && now.known) await net.ask(now);
  }

  bool _trying = false;

  /// Whether the server that reads reaches the other now.
  Future<void> _tryLink(NetLink l) async {
    final s = net.servers[l.from.server], base = l.from.base ?? s?.some;
    final way = s == null || base == null ? null : s.way(base);
    if (way == null) return fail(context, tr('There is no connection to “{0}” to do it with.', [base ?? s?.name]));
    setState(() => _trying = true);
    final from = DateTime.now();
    try {
      final got = await Core.slow({'op': 'network_try', ...way, 'name': l.name}) as Json;
      if (!mounted) return;
      if (got['known'] != true) {
        say(context, tr('This server has no way to try a link: read one of its tables.'));
      } else if (got['failed'] case final Map<dynamic, dynamic> why) {
        await showTold(
          context,
          tr('“{0}” is not reached', [l.name]),
          [?_LinkPageState._stuck('${why['at']}'), '${why['message']}'].join('\n\n'),
        );
      } else {
        say(context, tr('“{0}” is reached, in {1} ms', [l.name, DateTime.now().difference(from).inMilliseconds]));
      }
    } on CoreError catch (e) {
      if (mounted) fail(context, e.message);
    } finally {
      if (mounted) setState(() => _trying = false);
    }
  }

  Future<void> _unlink(NetLink l) async {
    final s = net.servers[l.from.server], base = l.from.base ?? s?.some;
    final way = s == null || base == null ? null : s.way(base);
    if (way == null) return fail(context, tr('There is no connection to “{0}” to do it with.', [base ?? s?.name]));
    final List<String> shown;
    try {
      shown = (await Core.slow({'op': 'network_drop', ...way, 'name': l.name}) as List).cast();
    } on CoreError catch (e) {
      if (mounted) fail(context, e.message);
      return;
    }
    if (!mounted) return;
    final yes = await showDialog<bool>(
      context: context,
      builder: (context) => AlertDialog(
        scrollable: true,
        title: Text(tr('Drop the link “{0}”?', [l.name])),
        content: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Text(
              tr(
                'The tables seen through it go from “{0}”, and so do the views that read them. The rows stay where they are, on the other server.',
                [base],
              ),
            ),
            const SizedBox(height: 12),
            SqlView(null, shown.join(';\n')),
          ],
        ),
        actions: [cancelButton(context), MainButton(tr('Drop'), () => Navigator.pop(context, true), loses: true)],
      ),
    );
    if (yes != true) return;
    final why = await _did(
      app,
      s!.name,
      shown,
      () => Core.slow({'op': 'network_drop', ...way, 'name': l.name, 'go': true}),
    );
    if (why == null) net.forget(s, l.name);
    if (!mounted) return;
    why == null ? say(context, tr('The link is dropped')) : fail(context, why);
    await net.ask(net.servers[s.key] ?? s);
  }

  Future<void> _search() async {
    final got = await showDialog<List<Json>>(context: context, builder: (_) => const SearchDialog());
    if (got == null || !mounted) return;
    final fresh = got.where((f) => !net.servers.containsKey(Network.keyOf(f['host'] as String, f['port'] as int)));
    final n = fresh.length;
    for (final f in got) {
      net.add(f['host'] as String, f['port'] as int, f);
    }
    say(
      context,
      got.isEmpty ? tr('No nucleus answered there.') : tr('Servers found: {0}, of them new: {1}.', [got.length, n]),
    );
  }

  Future<void> _addByHand() async {
    final at = await showDialog<({String host, int port, Json? told})>(
      context: context,
      builder: (_) => const AddDialog(),
    );
    if (at == null || !mounted) return;
    net.add(at.host, at.port, at.told);
    _choose((server: Network.keyOf(at.host, at.port), base: null));
  }

  // --------------------------------------------------------------- widgets

  @override
  Widget build(BuildContext context) {
    final size = MediaQuery.sizeOf(context), narrow = size.width < 700;
    final list = _asList ?? narrow;
    final empty = net.ready && net.servers.isEmpty;
    final body = !net.ready
        ? const Nothing.yet()
        : empty
        ? _start()
        : list
        ? _list()
        : _graph();
    final panel = empty || !net.ready ? null : _panel();
    final beside = size.width >= 900;
    return CallbackShortcuts(
      bindings: {const SingleActivator(LogicalKeyboardKey.escape): () => setState(() => _linking = null)},
      child: Focus(
        autofocus: true,
        child: Scaffold(
          appBar: AppBar(
            title: Text(tr('Network'), overflow: TextOverflow.ellipsis),
            actions: [
              SegmentedButton<bool>(
                showSelectedIcon: false,
                segments: [
                  ButtonSegment(
                    value: false,
                    icon: const Icon(Icons.hub_outlined, size: 18),
                    tooltip: tr('As a graph'),
                  ),
                  ButtonSegment(
                    value: true,
                    icon: const Icon(Icons.view_list_outlined, size: 18),
                    tooltip: tr('As a list'),
                  ),
                ],
                selected: {list},
                onSelectionChanged: (v) => setState(() {
                  _asList = v.first;
                  _fit = true;
                }),
              ),
              IconButton(tooltip: tr('Search a network…'), icon: const Icon(Icons.radar), onPressed: _search),
              if (!narrow) IconButton(tooltip: tr('Add a server…'), icon: const Icon(Icons.add), onPressed: _addByHand),
              PopupMenuButton<VoidCallback>(
                tooltip: tr('More'),
                onSelected: (f) => f(),
                itemBuilder: (_) => [
                  if (narrow) PopupMenuItem(value: _addByHand, child: Text(tr('Add a server…'))),
                  PopupMenuItem(
                    value: () {
                      unawaited(net.askAll());
                      unawaited(net.listen());
                    },
                    child: Text(tr('Ask all servers')),
                  ),
                  PopupMenuItem(value: () => SuggestPage.show(context, net), child: Text(tr('Suggest links…'))),
                  if (canSimulate)
                    PopupMenuItem(value: () => SimulatePage.show(context, app), child: Text(tr('Simulated network…'))),
                  if (!list) ...[
                    PopupMenuItem(
                      value: () => setState(() {
                        net
                          ..arrange(anew: true)
                          ..keep();
                        _fit = true;
                      }),
                      child: Text(tr('Arrange again')),
                    ),
                    if (hasFiles && !empty) ...[
                      PopupMenuItem(
                        value: () => savePicture(
                          context,
                          app,
                          tr('Network'),
                          'svg',
                          () async => utf8.encode(NetDrawing(net, Theme.of(this.context).colorScheme, _current).svg()),
                        ),
                        child: Text(tr('Save as SVG…')),
                      ),
                      PopupMenuItem(
                        value: () => savePicture(
                          context,
                          app,
                          tr('Network'),
                          'png',
                          NetDrawing(net, Theme.of(this.context).colorScheme, _current).png,
                        ),
                        child: Text(tr('Save as PNG…')),
                      ),
                    ],
                  ],
                ],
              ),
            ],
          ),
          body: SafeArea(
            child: beside
                ? Row(
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    children: [
                      Expanded(child: body),
                      if (panel != null) ...[const VerticalDivider(width: 1), SizedBox(width: 330, child: panel)],
                    ],
                  )
                : Column(
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    children: [
                      Expanded(child: body),
                      if (panel != null) ...[
                        const Divider(height: 1),
                        ConstrainedBox(
                          constraints: BoxConstraints(maxHeight: size.height * 0.42),
                          child: panel,
                        ),
                      ],
                    ],
                  ),
          ),
        ),
      ),
    );
  }

  Widget _start() => Center(
    child: SingleChildScrollView(
      padding: const EdgeInsets.all(24),
      child: ConstrainedBox(
        constraints: const BoxConstraints(maxWidth: 460),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            const Icon(Icons.hub_outlined, size: 48),
            const SizedBox(height: 16),
            Text(
              tr(
                'Servers appear here with their databases, and how they are linked. Those you save a connection to come by themselves.',
              ),
              textAlign: TextAlign.center,
            ),
            const SizedBox(height: 20),
            Wrap(
              spacing: 8,
              runSpacing: 8,
              alignment: WrapAlignment.center,
              children: [
                OutlinedButton.icon(
                  onPressed: _search,
                  icon: const Icon(Icons.radar, size: 18),
                  label: Text(tr('Search a network…')),
                ),
                OutlinedButton.icon(
                  onPressed: _addByHand,
                  icon: const Icon(Icons.add, size: 18),
                  label: Text(tr('Add a server…')),
                ),
                if (canSimulate)
                  OutlinedButton.icon(
                    onPressed: () => SimulatePage.show(context, app),
                    icon: const Icon(Icons.science_outlined, size: 18),
                    label: Text(tr('Simulated network…')),
                  ),
              ],
            ),
          ],
        ),
      ),
    ),
  );

  Widget _graph() {
    final t = Theme.of(context);
    return LayoutBuilder(
      builder: (context, box) {
        // The panel beside it takes room when it comes: all stays in sight.
        if (_view != box.biggest && !_moved) _fit = true;
        _view = box.biggest;
        if (_fit) {
          _fit = _moved = false;
          _whole();
        }
        final hover = _pulled == null && _held == null ? _hover : null;
        return Stack(
          children: [
            Positioned.fill(
              child: MouseRegion(
                cursor: hover == null ? MouseCursor.defer : SystemMouseCursors.click,
                onHover: (e) => _pointed(e.localPosition),
                onExit: (_) => setState(() => _hover = null),
                child: Listener(
                  onPointerDown: (e) => _down = e.localPosition,
                  onPointerSignal: (e) {
                    if (e is PointerScrollEvent) _zoom(exp(-e.scrollDelta.dy / 400), e.localPosition);
                  },
                  child: GestureDetector(
                    behavior: HitTestBehavior.opaque,
                    onTapUp: (e) => switch (_hit(e.localPosition)) {
                      final Pick p => _choose(p),
                      final NetLink l => setState(() {
                        chosen = [];
                        link = l;
                      }),
                      _ => setState(() {
                        chosen = [];
                        link = _linking = null;
                      }),
                    },
                    onScaleStart: _begin,
                    onScaleUpdate: _slide,
                    onScaleEnd: _end,
                    child: ClipRect(
                      child: CustomPaint(
                        key: _paper,
                        painter: _GraphPainter(
                          NetDrawing(net, t.colorScheme, _current),
                          _origin,
                          _scale,
                          chosen,
                          link,
                          _over,
                          _pulled,
                        ),
                      ),
                    ),
                  ),
                ),
              ),
            ),
            Positioned(right: 12, top: 12, child: _zooms()),
            if (_linking case final p?) Positioned(left: 12, top: 12, right: 150, child: _asksOther(p)),
            if (hover != null) _bubble(hover.$1, hover.$2),
          ],
        );
      },
    );
  }

  Widget _zooms() => Card(
    child: Row(
      mainAxisSize: MainAxisSize.min,
      children: [
        IconButton(tooltip: tr('Smaller'), icon: const Icon(Icons.remove, size: 18), onPressed: () => _zoom(1 / 1.3)),
        IconButton(
          tooltip: tr('All of it'),
          icon: const Icon(Icons.fit_screen, size: 18),
          onPressed: () => setState(() => _fit = true),
        ),
        IconButton(tooltip: tr('Larger'), icon: const Icon(Icons.add, size: 18), onPressed: () => _zoom(1.3)),
      ],
    ),
  );

  Widget _asksOther(Pick p) => Align(
    alignment: Alignment.topLeft,
    child: ActionChip(
      avatar: const Icon(Icons.close, size: 16),
      label: Text(tr('Choose what to link “{0}” with', [_nameOf(p)]), overflow: TextOverflow.ellipsis),
      onPressed: () => setState(() => _linking = null),
    ),
  );

  String _nameOf(Pick p) => p.base ?? net.servers[p.server]?.name ?? '';

  /// What a glance is enough for; the panel tells the rest.
  Widget _bubble(Object on, Offset at) {
    final c = Theme.of(context).colorScheme;
    final lines = switch (on) {
      final Pick p => [p.base ?? net.servers[p.server]!.name, ..._facts(p).take(5).map((f) => '${f.$1}: ${f.$2}')],
      final NetLink l => [
        l.kind == 'reads'
            ? tr('{0} reads tables of {1}', [_nameOf(l.from), _nameOf(l.to)])
            : tr('{0} is a copy of {1}', [_nameOf(l.from), _nameOf(l.to)]),
      ],
      _ => const <String>[],
    };
    final right = at.dx > _view.width / 2, below = at.dy < _view.height / 2;
    return Positioned(
      left: right ? null : at.dx + 16,
      right: right ? _view.width - at.dx + 16 : null,
      top: below ? at.dy + 16 : null,
      bottom: below ? null : _view.height - at.dy + 16,
      child: IgnorePointer(
        child: Container(
          constraints: const BoxConstraints(maxWidth: 280),
          padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 8),
          decoration: BoxDecoration(color: c.inverseSurface, borderRadius: BorderRadius.circular(8)),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            mainAxisSize: MainAxisSize.min,
            children: [
              for (final (i, l) in lines.indexed)
                Text(
                  l,
                  maxLines: 2,
                  overflow: TextOverflow.ellipsis,
                  style: TextStyle(
                    fontSize: 12.5,
                    color: c.onInverseSurface,
                    fontWeight: i == 0 ? FontWeight.w600 : null,
                  ),
                ),
            ],
          ),
        ),
      ),
    );
  }

  /// What is known of it, the most telling first.
  List<(String, String)> _facts(Pick p) {
    final s = net.servers[p.server]!, told = s.told;
    if (p.base != null) {
      return [
        (tr('Server'), s.name),
        (tr('Address'), s.address),
        if (p == _current) (tr('This page'), tr('works in it')),
        (tr('Connection'), s.way(p.base!) == null ? tr('none yet') : tr('there is one')),
      ];
    }
    final node = net.nodeOf(s);
    return [
      (tr('Address'), s.address),
      (tr('State'), s.state),
      if (s.sim != null) (tr('Simulated'), tr('on this machine, to be tried')),
      (tr('Database system'), s.version ?? s.kindName),
      if (s.via.isNotEmpty) (tr('Through SSH'), s.via),
      if (s.near) (tr('Found'), tr('announces itself on this network')),
      if (s.ms case final ms?) (tr('Answered in'), '$ms ms'),
      if (s.tls case final tls?) (tr('Encryption'), tls ? tr('offered (TLS)') : tr('not offered')),
      if (s.bases.isNotEmpty) (tr('Databases'), '${s.bases.length}'),
      if (node != null) ...[
        (tr('Node'), _nodeState('${node['state']}')),
        if ('${node['locality']}'.isNotEmpty) (tr('Place'), '${node['locality']}'),
        if (node['leaders'] case final int n) (tr('Leads ranges'), '$n'),
        if (node['voters'] case final int n when node['state'] == 'decommissioning') (tr('Still needed for'), '$n'),
        if (node['silent_ms'] case final int n when n > 5000) (tr('Silent for'), '${n ~/ 1000} s'),
      ],
      if (told?['followers'] case final int n when n > 0) (tr('Copies of it'), '$n'),
      for (final [name, bytes] in (told?['filling'] as List? ?? const []).cast<List<dynamic>>())
        (tr('Being copied to {0}', [name]), tr('{0} sent so far', [size(bytes as int)])),
      if (told?['behind'] case final num n) (tr('Behind by'), '${n.toStringAsFixed(1)} s'),
    ];
  }

  String _nodeState(String s) => switch (s) {
    'active' => tr('at work'),
    'decommissioning' => tr('being taken out'),
    'gone' => tr('gone'),
    _ => s,
  };

  /// How a link is secured, as nucleus tells it.
  static String? _secured(String s) => switch (s) {
    '' => null,
    'verified' => tr('yes, the certificate checked'),
    'pinned' => tr('yes, held to one certificate'),
    'local' => tr('on the same machine'),
    'unverified' => tr('yes, but the certificate is not checked'),
    'if offered' => tr('only if the other offers it'),
    'none' => tr('none'),
    'bridged' => tr('that of the bridge; what is beyond it is not known here'),
    'refused' => tr('too weak: this server no longer takes it'),
    _ => s,
  };

  /// What is chosen, and what can be done with it.
  Widget? _panel() {
    final t = Theme.of(context);
    Widget page(Widget icon, String title, List<Widget> children) => ListView(
      shrinkWrap: true,
      padding: const EdgeInsets.fromLTRB(16, 8, 16, 16),
      children: [
        Row(
          children: [
            icon,
            const SizedBox(width: 10),
            Expanded(
              child: Text(title, maxLines: 2, overflow: TextOverflow.ellipsis, style: t.textTheme.titleMedium),
            ),
            IconButton(
              tooltip: tr('Close'),
              icon: const Icon(Icons.close, size: 18),
              onPressed: () => setState(() {
                chosen = [];
                link = null;
              }),
            ),
          ],
        ),
        ...children,
      ],
    );
    Widget facts(List<(String, String)> all) => Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        for (final (what, is_) in all)
          Padding(
            padding: const EdgeInsets.symmetric(vertical: 3),
            child: Row(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                SizedBox(
                  width: 112,
                  child: Text(what, style: TextStyle(fontSize: 13, color: t.colorScheme.onSurfaceVariant)),
                ),
                const SizedBox(width: 8),
                Expanded(child: SelectableText(is_, style: const TextStyle(fontSize: 13))),
              ],
            ),
          ),
      ],
    );
    Widget actions(List<Widget> all) => Padding(
      padding: const EdgeInsets.only(top: 12),
      child: Wrap(spacing: 8, runSpacing: 8, children: all),
    );
    if (link case final l?) {
      final reads = l.kind == 'reads';
      final where = (l.told['attached'] as List? ?? const []).join(', ');
      return page(Icon(reads ? Icons.link : Icons.copy_all_outlined, size: 20), reads ? l.name : tr('Copy'), [
        facts([
          (reads ? tr('Who reads') : tr('The copy'), '${_nameOf(l.from)} · ${net.servers[l.from.server]?.address}'),
          (reads ? tr('Whose tables') : tr('Copied from'), '${_nameOf(l.to)} · ${net.servers[l.to.server]?.address}'),
          if (where.isNotEmpty) (tr('Seen as'), '$where.…'),
          if (_secured(l.told['secured'] as String? ?? '') case final how?) (tr('Encryption'), how),
        ]),
        if (reads) ...[
          Hint(switch (LinkAbout.of(net.servers[l.from.server]!, net.servers[l.to.server]!)) {
            final a? when a.writes == 'never' || a.attachedChoice && where.isNotEmpty && l.told['writable'] != true =>
              tr('Its tables are read where they are, and cannot be written from here.'),
            _ => tr(
              'Its tables stay where they are. What the link’s login may write there, can be written from here too.',
            ),
          }),
          actions([
            OutlinedButton(onPressed: _trying ? null : () => _tryLink(l), child: Text(tr('Try it'))),
            OutlinedButton(onPressed: () => _unlink(l), child: Text(tr('Drop the link…'))),
          ]),
        ],
      ]);
    }
    if (chosen.length == 2) {
      final [a, b] = chosen;
      return page(const Icon(Icons.link, size: 20), tr('Two chosen'), [
        for (final p in chosen)
          Padding(
            padding: const EdgeInsets.symmetric(vertical: 3),
            child: Text(p.base == null ? _nameOf(p) : '${_nameOf(p)} · ${net.servers[p.server]!.name}'),
          ),
        actions([
          OutlinedButton.icon(
            onPressed: () => _join(a, b),
            icon: const Icon(Icons.link, size: 18),
            label: Text(tr('Link them…')),
          ),
        ]),
      ]);
    }
    if (chosen.isEmpty) return null;
    final p = chosen.single, s = net.servers[p.server]!;
    final linkTo = OutlinedButton.icon(
      onPressed: () => setState(() => _linking = p),
      icon: const Icon(Icons.link, size: 18),
      label: Text(tr('Link with…')),
    );
    final own = net.links.where(
      (l) => p.base == null ? l.from.server == s.key || l.to.server == s.key : l.from == p || l.to == p,
    );
    final linked = [
      if (own.isNotEmpty)
        Padding(
          padding: const EdgeInsets.only(top: 12, bottom: 2),
          child: Text(tr('Links'), style: t.textTheme.titleSmall),
        ),
      for (final l in own)
        ListTile(
          dense: true,
          contentPadding: EdgeInsets.zero,
          leading: Icon(l.kind == 'reads' ? Icons.link : Icons.copy_all_outlined, size: 18),
          title: Text(
            l.kind == 'reads'
                ? tr('{0} reads tables of {1}', [_nameOf(l.from), _nameOf(l.to)])
                : tr('{0} is a copy of {1}', [_nameOf(l.from), _nameOf(l.to)]),
          ),
          onTap: () => setState(() {
            chosen = [];
            link = l;
          }),
        ),
    ];
    if (p.base case final base?) {
      return page(const Icon(Icons.storage_outlined, size: 20), base, [
        facts(_facts(p)),
        actions([
          OutlinedButton(
            onPressed: () => _open(s, base),
            child: Text(s.way(base) == null ? tr('Connect…') : tr('Open a page')),
          ),
          linkTo,
        ]),
        ...linked,
      ]);
    }
    return page(DbMark(s.mark, size: 20), s.name, [
      if (s.error case final why?) Wrong(why),
      facts(_facts(p)),
      if (!s.known)
        Hint(
          tr(
            'That it is a nucleus is all it says before a login. Connect to it to see its databases and to link them.',
          ),
        ),
      actions([
        if (s.known) ...[
          OutlinedButton(onPressed: () => _open(s, null), child: Text(tr('Open a page'))),
          OutlinedButton(
            onPressed: s.asking ? null : () => net.ask(s),
            child: Text(s.seen.isEmpty ? tr('Ask it') : tr('Ask again')),
          ),
        ] else
          OutlinedButton(onPressed: () => _connect(s, null), child: Text(tr('Connect…'))),
        linkTo,
        if (s.sim != null)
          OutlinedButton(onPressed: () => SimulatePage.show(context, app), child: Text(tr('Break it…'))),
        if (net.fellows(s) case final all when all.length > 1)
          OutlinedButton(
            onPressed: () => showDialog<void>(context: context, builder: (_) => CheckDialog(net, all)),
            child: Text(tr('Check them…')),
          ),
        if (net.nodeOf(s)?['state'] == 'active' && net.nodesOf(s).length > 1)
          OutlinedButton(
            onPressed: () async {
              if (await takeOut(context, net, s)) await net.askAll();
            },
            child: Text(tr('Take out of the cluster…')),
          ),
        if (s.bases.isNotEmpty && _asList != true)
          OutlinedButton(
            onPressed: () => net.fold(s),
            child: Text(s.folded ? tr('Show its databases') : tr('Hide its databases')),
          ),
        if (s.added && !s.known) OutlinedButton(onPressed: () => net.remove(s), child: Text(tr('Remove'))),
      ]),
      ...linked,
    ]);
  }

  Widget _list() {
    final t = Theme.of(context), current = _current;
    Color? tint(Pick p) => chosen.contains(p) ? t.colorScheme.secondaryContainer : null;
    // Two of them ticked are linked; a tap shows one.
    Widget tick(Pick p) => Checkbox(
      value: chosen.contains(p) && chosen.length == 2 || chosen.length == 1 && chosen.single == p,
      semanticLabel: _nameOf(p),
      onChanged: (_) => _tick(p),
    );
    final all = net.servers.values.toList()..sort((a, b) => a.name.toLowerCase().compareTo(b.name.toLowerCase()));
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        if (_linking case final p?) Padding(padding: const EdgeInsets.fromLTRB(12, 8, 12, 0), child: _asksOther(p)),
        Expanded(
          child: ListView(
            padding: const EdgeInsets.symmetric(vertical: 8),
            children: [
              for (final s in all) ...[
                ListTile(
                  tileColor: tint((server: s.key, base: null)),
                  leading: tick((server: s.key, base: null)),
                  title: Row(
                    children: [
                      DbMark(s.mark, size: 20),
                      const SizedBox(width: 10),
                      Expanded(child: Text(s.name, maxLines: 1, overflow: TextOverflow.ellipsis)),
                    ],
                  ),
                  subtitle: Text(
                    [
                      if (s.name != s.address) s.address,
                      s.state,
                      if (s.sim != null) tr('simulated'),
                      if (net.nodeOf(s) != null) tr('in a cluster'),
                      for (final l in net.links)
                        if (l.kind == 'follows' && l.from.server == s.key) tr('copy of {0}', [_nameOf(l.to)]),
                    ].join(' · '),
                    maxLines: 2,
                    overflow: TextOverflow.ellipsis,
                  ),
                  trailing: s.asking
                      ? const SizedBox.square(dimension: 18, child: CircularProgressIndicator(strokeWidth: 2))
                      : s.error != null
                      ? Icon(Icons.error_outline, color: t.colorScheme.error)
                      : null,
                  onTap: () => _choose((server: s.key, base: null)),
                ),
                for (final b in s.bases)
                  ListTile(
                    dense: true,
                    contentPadding: const EdgeInsets.only(left: 48, right: 16),
                    tileColor: tint((server: s.key, base: b)),
                    leading: tick((server: s.key, base: b)),
                    title: Text(b, maxLines: 1, overflow: TextOverflow.ellipsis),
                    subtitle: switch ([
                      if ((server: s.key, base: b) == current) tr('this page works in it'),
                      for (final l in net.links)
                        if (l.from == (server: s.key, base: b))
                          tr('reads tables of {0}', [_nameOf(l.to)])
                        else if (l.to == (server: s.key, base: b))
                          tr('read by {0}', [_nameOf(l.from)]),
                    ]) {
                      [] => null,
                      final told => Text(told.join(' · '), maxLines: 2, overflow: TextOverflow.ellipsis),
                    },
                    onTap: () => _choose((server: s.key, base: b)),
                  ),
              ],
            ],
          ),
        ),
      ],
    );
  }
}
