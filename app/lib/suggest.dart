// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

/// What could be made of the servers there are, by what it is wanted for.
/// Nothing is done here: links go through their own form one by one, and the
/// rest is commands to run on the machines.
part of 'network.dart';

/// `gather`: one database sees the tables of the others; `guard`: a server's
/// databases outlive it; `cluster`: a new database over several machines.
enum Goal { gather, guard, cluster }

/// What to run on each machine, where nucleus takes it only at its start:
/// what it is for, and the command. [servers]: the first has the data, or is
/// a cluster's first; [witness]: a third to vote, where there are but two.
List<(String, String)> commandsFor(String how, List<NetServer> servers, {bool witness = false}) {
  String quoted(String s) => RegExp(r'^[\w.:=@%+,\[\]/-]+$').hasMatch(s) ? s : "'${s.replaceAll("'", r"'\''")}'";
  String host(NetServer s) => s.host.contains(':') ? '[${s.host}]' : s.host;
  String at(NetServer s) => '${host(s)}:${s.port}';
  final far = witness || servers.any((s) => !_own(s.host));
  // Between machines servers speak encrypted, or do not start.
  final tls = far ? ' \\\n    --tls-cert CERTIFICATE_FILE --tls-key KEY_FILE --peer-tls-ca AUTHORITY_FILE' : '';
  final first = servers.first;
  const user = 'replicator';
  if (how == 'cluster') {
    final had = first.node?['address'] as String?;
    // Two on one machine do not listen at the same port.
    final taken = <String, int>{};
    final ports = [for (final s in servers) 26100 + 10 * (taken[s.host] = (taken[s.host] ?? -1) + 1)];
    String node(int i) => quoted('${host(servers[i])}:${ports[i]}');
    String sql(int i) => quoted('${host(servers[i])}:${ports[i] + 100}');
    String zone(int i) => 'zone=${String.fromCharCode(97 + i % 26)}';
    final login = ' \\\n    --secrets-key SECRETS_FILE$tls';
    return [
      if (had == null) ...[
        (
          tr('Once, anywhere: the key of the cluster’s secrets. Give each machine a copy'),
          'openssl rand -hex 32 > SECRETS_FILE',
        ),
        (
          tr('On the machine of “{0}”: the first node, in a new directory', [first.name]),
          'nucleus cluster init NEW_DIRECTORY --address ${node(0)} --locality ${zone(0)} --timestamps hlc\n'
              'NUCLEUS_PASSWORD=PASSWORD nucleus server NEW_DIRECTORY --listen ${node(0)} --cluster-sql ${sql(0)}$login',
        ),
      ],
      for (final (i, s) in servers.indexed.skip(1))
        (
          tr('On the machine of “{0}”: a node that joins, in a new directory', [s.name]),
          'NUCLEUS_PASSWORD=PASSWORD nucleus server NEW_DIRECTORY --listen ${node(i)} --cluster-sql ${sql(i)} \\\n'
              '    --join ${had == null ? node(0) : quoted(had)} --locality ${zone(i)}$login',
        ),
      if (had == null)
        (
          tr('On any of them: an administrator of the cluster’s own'),
          'NCPASSWORD=PASSWORD nucleus sql -h ${sql(0)}${far ? ' --tls-ca AUTHORITY_FILE' : ''} '
              '-c "CREATE USER admin SUPERUSER PASSWORD \'ANOTHER_PASSWORD\'"',
        ),
    ];
  }
  // A slot's name is its replica's, and in a guard a member's.
  final names = <String>[];
  for (final s in servers) {
    var plain = plainName(s.name);
    if (plain.isEmpty) plain = 'server';
    var one = plain;
    for (var n = 2; names.contains(one); n++) {
      one = '${plain}_$n';
    }
    names.add(one);
  }
  final guard = how == 'guard';
  final members = [
    for (final (i, s) in servers.indexed) '${names[i]}@${at(s)}',
    if (witness) 'witness@WITNESS_ADDRESS:20035',
  ];
  String fellows(int i) => !guard
      ? ''
      : ' \\\n    --member ${i < names.length ? names[i] : 'witness'} '
            '--cluster ${quoted([for (final (j, m) in members.indexed)
              if (j != i) m].join(','))}';
  return [
    (
      tr('In “{0}”, as its administrator: the login of the copies, no administrator’s', [first.name]),
      "CREATE USER $user REPLICATION PASSWORD 'PASSWORD';",
    ),
    (
      tr('On the machine of “{0}”: started so that it can be followed', [first.name]),
      '${guard ? 'NUCLEUS_REPLICA_PASSWORD=PASSWORD ' : ''}nucleus server DIRECTORY --listen ${quoted(at(first))} '
          '--replication${guard ? ' --replica-user $user' : ''}${fellows(0)}$tls',
    ),
    for (final (i, s) in servers.indexed.skip(1))
      (
        tr('On the machine of “{0}”: the copy, in a new, empty directory', [s.name]),
        // Until it has the other's roles, it lets in who it is started with.
        'NUCLEUS_PASSWORD=PASSWORD nucleus server NEW_DIRECTORY --listen ${quoted(at(s))} --user $user \\\n'
            '    --replica-of ${quoted(at(first))} --replica-slot ${names[i]}${fellows(i)}$tls',
      ),
    if (guard && witness)
      (
        tr('On a third machine: a witness, which has no data and only votes'),
        'NUCLEUS_PASSWORD=PASSWORD nucleus witness NEW_DIRECTORY --listen WITNESS_ADDRESS:20035 '
            '--user $user${fellows(servers.length)}$tls',
      ),
  ];
}

/// The ways of making links do not change: each pair is asked once.
final _ways = <(String, String), bool>{};
bool _links(NetServer reader, NetServer other) =>
    _ways[(reader.core, other.core)] ??= LinkAbout.of(reader, other) != null;

/// What [reader] could see and does not yet: databases of other servers. A
/// copy has what its original has, and a cluster's nodes all have the same.
List<Pick> unseen(Network net, Pick reader) {
  final here = net.servers[reader.server]!;
  final again = {
    for (final l in net.links)
      if (l.kind == 'follows') l.from.server,
    for (final c in net.clusters)
      if (c.contains(here.key)) ...c else ...([...c]..sort()).skip(1),
  };
  return [
    for (final s in net.servers.values)
      if (s.key != here.key && s.known && !again.contains(s.key) && _links(here, s))
        for (final b in s.bases)
          if (!net.links.any(
            (l) =>
                l.kind == 'reads' &&
                l.from.server == reader.server &&
                (l.from.base == null || l.from.base == reader.base) &&
                l.to == (server: s.key, base: b),
          ))
            (server: s.key, base: b),
  ];
}

/// Where links can be made from now; a copy takes no change of its own.
List<Pick> readers(Network net) => [
  for (final s in net.servers.values)
    if (s.familiar && s.told?['follows'] == null)
      for (final b in s.bases)
        if (s.through(b) != null) (server: s.key, base: b),
];

/// The one to see the others from: it can see the most servers, or else has
/// the most links already.
Pick? bestReader(Network net) {
  (int, int) worth(Pick p) => (
    {for (final o in unseen(net, p)) o.server}.length,
    net.links.where((l) => l.kind == 'reads' && l.from.server == p.server).length,
  );
  Pick? best;
  var had = (0, -1);
  for (final p in readers(net)) {
    final now = worth(p);
    if (now.$1 > had.$1 || now.$1 == had.$1 && now.$1 > 0 && now.$2 > had.$2) (best, had) = (p, now);
  }
  return best;
}

class SuggestPage extends StatefulWidget {
  const SuggestPage(this.net, {super.key});
  final Network net;

  static Future<void> show(BuildContext context, Network net) =>
      Navigator.of(context).push(MaterialPageRoute<void>(builder: (_) => SuggestPage(net)));

  @override
  State<SuggestPage> createState() => _SuggestPageState();
}

class _SuggestPageState extends State<SuggestPage> {
  Network get net => widget.net;
  late Pick? _reader = bestReader(net) ?? readers(net).firstOrNull;
  late Goal _goal = _reader == null && _nuclei.length > 1 ? Goal.guard : Goal.gather;

  /// Databases to be seen, or servers to be used; which were taken out.
  final _without = <Pick>{};
  final _left = <String>{};
  String? _first;

  /// From, to, and what came of it; null while it is tried.
  final _tried = <(String, String), Json?>{};
  bool _busy = false;

  /// Those that can be made a copy or a cluster.
  List<NetServer> get _nuclei => [
    for (final s in net.servers.values)
      if (s.kind == 'nucleus' && s.via.isEmpty) s,
  ];

  /// What the goal can use: a server that is in a cluster, or is a copy, has
  /// its place already.
  List<NetServer> get _fit => [
    for (final s in _nuclei)
      if (net.nodeOf(s) == null && s.told?['follows'] == null) s,
  ];

  List<NetServer> get _used {
    final all = [
      for (final s in _fit)
        if (!_left.contains(s.key)) s,
    ];
    final first = all.where((s) => s.key == _first).firstOrNull;
    return first == null ? all : [first, ...all.where((s) => s != first)];
  }

  List<Pick> get _wanted => [
    if (_reader case final r?)
      for (final p in unseen(net, r))
        if (!_without.contains(p)) p,
  ];

  String _name(Pick p) => '${p.base} · ${net.servers[p.server]!.name}';

  /// Asks each server whether it reaches the others: that this machine does
  /// says nothing of that.
  Future<void> _try() async {
    final all = _used;
    setState(() {
      _busy = true;
      _tried.clear();
    });
    for (final from in all) {
      final base = from.some, way = base == null ? null : from.way(base);
      for (final to in all) {
        if (from == to) continue;
        final pair = (from.key, to.key);
        Json got;
        if (way == null) {
          got = {'reached': false, 'at': '', 'message': tr('There is no connection to it yet')};
        } else {
          setState(() => _tried[pair] = null);
          try {
            got = await Core.slow({'op': 'network_reaches', ...way, 'address': to.address}) as Json;
          } on CoreError catch (e) {
            got = {'reached': false, 'at': '', 'message': e.message};
          }
          if (!mounted) return;
        }
        setState(() => _tried[pair] = got);
      }
    }
    setState(() => _busy = false);
  }

  /// One form after another; the first that is left ends it.
  Future<void> _link() async {
    final reader = _reader!, all = _wanted;
    var n = 0;
    for (final other in all) {
      final made = await LinkPage.show(context, net, reader, other);
      if (!mounted) return;
      if (made == null) break;
      n++;
      if (net.servers[made.server] case final s?) await net.ask(s);
      if (!mounted) return;
    }
    if (n < all.length) return setState(() {});
    Navigator.pop(context);
  }

  String? get _missing => switch (_goal) {
    Goal.gather =>
      _reader == null
          ? tr('Connect to a database first: it is the one to see the others from.')
          : _wanted.isEmpty
          ? tr('Choose what it is to see.')
          : null,
    _ => _used.length < 2 ? tr('At least two nucleus servers are needed.') : null,
  };

  /// What stands in the way, or is good to know, as far as it is told.
  List<(String, bool)> get _minds {
    final all = _used;
    final releases = {for (final s in all) ?s.version};
    return [
      if (_goal == Goal.guard) ...[
        if (all.length == 2)
          (
            tr(
              'Two cannot tell which of them is lost: a third machine is needed to vote. It needs no data, so a small one will do.',
            ),
            false,
          ),
        if (all.isNotEmpty && all.first.bases.length > 1 && all.first.seen.isNotEmpty)
          (tr('“{0}” has several databases: nucleus does not copy such a server yet.', [all.first.name]), true),
        if (all.length > 1)
          (
            tr('What {0} have now does not go into the copies: it stays in their old directories.', [
              all.skip(1).map((s) => s.name).join(', '),
            ]),
            true,
          ),
      ] else ...[
        if (all.length < 3) (tr('It outlives the loss of a machine from three on: add another.'), true),
        (
          tr(
            'The cluster begins empty, with one database: what the servers have now stays outside, until it is moved.',
          ),
          true,
        ),
      ],
      if (releases.length > 1)
        (tr('They are not of one version: {0}. Bring them to the same first.', [releases.join(', ')]), true),
      (tr('Servers of 0.5.0 or later are needed.'), false),
    ];
  }

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: net,
    builder: (context, _) {
      final t = Theme.of(context), missing = _missing;
      Widget title(String s) => Padding(
        padding: const EdgeInsets.only(top: 20, bottom: 4),
        child: Text(s, style: t.textTheme.titleSmall),
      );
      Widget goal(Goal g, String what, String about) =>
          RadioListTile<Goal>(value: g, contentPadding: EdgeInsets.zero, title: Text(what), subtitle: Text(about));
      return Scaffold(
        appBar: AppBar(title: Text(tr('Suggest links'), overflow: TextOverflow.ellipsis)),
        bottomNavigationBar: PageBar(
          wrong: missing,
          children: [
            cancelButton(context),
            if (_goal != Goal.gather)
              OtherButton(tr('Try the ways between them'), missing != null || _busy ? null : _try),
            if (_goal == Goal.gather)
              MainButton(tr('Go through them…'), missing != null ? null : _link)
            else
              MainButton(
                tr('Show the commands'),
                missing != null
                    ? null
                    : () => CommandsPage.show(
                        context,
                        net,
                        _goal.name,
                        _used,
                        witness: _goal == Goal.guard && _used.length == 2,
                      ),
              ),
          ],
        ),
        body: SafeArea(
          child: Align(
            alignment: Alignment.topCenter,
            child: ConstrainedBox(
              constraints: const BoxConstraints(maxWidth: 680),
              child: ListView(
                padding: const EdgeInsets.fromLTRB(20, 12, 20, 40),
                children: [
                  title(tr('What is it for?')),
                  RadioGroup<Goal>(
                    groupValue: _goal,
                    onChanged: (g) => setState(() {
                      _goal = g!;
                      _tried.clear();
                    }),
                    child: Column(
                      children: [
                        goal(
                          Goal.gather,
                          tr('To see everything from one place'),
                          tr('One database sees the tables of the others where they are. Nothing is copied.'),
                        ),
                        goal(
                          Goal.guard,
                          tr('To go on when a server is lost'),
                          tr('Others keep a copy of it, and one of them takes over by itself.'),
                        ),
                        goal(
                          Goal.cluster,
                          tr('To have more room than one machine has'),
                          tr('One new database spread over several servers.'),
                        ),
                      ],
                    ),
                  ),
                  if (_goal == Goal.gather) ..._gather(title) else ..._machines(title),
                ],
              ),
            ),
          ),
        ),
      );
    },
  );

  List<Widget> _gather(Widget Function(String) title) {
    final all = readers(net), reader = _reader;
    if (reader == null) {
      return [Nothing(tr('None of the servers here can be linked yet: ask them first, or connect to them.'))];
    }
    final others = unseen(net, reader);
    return [
      const SizedBox(height: 20),
      DropdownButtonFormField<Pick>(
        initialValue: reader,
        isExpanded: true,
        decoration: InputDecoration(labelText: tr('The database that sees the others')),
        items: [
          for (final p in {reader, ...all})
            DropdownMenuItem(
              value: p,
              child: Text(_name(p), overflow: TextOverflow.ellipsis),
            ),
        ],
        onChanged: (p) => setState(() {
          _reader = p;
          _without.clear();
        }),
      ),
      title(tr('What it is to see')),
      if (others.isEmpty)
        Hint(tr('There is nothing more that it could see: it is linked to the others, or cannot be linked to them.')),
      for (final p in others)
        CheckboxListTile(
          contentPadding: EdgeInsets.zero,
          controlAffinity: ListTileControlAffinity.leading,
          value: !_without.contains(p),
          onChanged: (v) => setState(() => v! ? _without.remove(p) : _without.add(p)),
          title: Text(p.base!, maxLines: 1, overflow: TextOverflow.ellipsis),
          subtitle: Text(
            '${net.servers[p.server]!.name} · ${net.servers[p.server]!.kindName}',
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
          ),
        ),
      if (others.isNotEmpty)
        Hint(tr('Each has its own form, one after another: its login is needed, and what will run is shown first.')),
    ];
  }

  List<Widget> _machines(Widget Function(String) title) {
    final used = _used, c = Theme.of(context).colorScheme;
    return [
      title(tr('With which servers')),
      if (_fit.isEmpty) Hint(tr('There is no nucleus server here that is not in a cluster or a copy already.')),
      for (final s in _fit)
        CheckboxListTile(
          contentPadding: EdgeInsets.zero,
          controlAffinity: ListTileControlAffinity.leading,
          value: !_left.contains(s.key),
          onChanged: _busy
              ? null
              : (v) => setState(() {
                  v! ? _left.remove(s.key) : _left.add(s.key);
                  _tried.clear();
                }),
          title: Text(s.name, maxLines: 1, overflow: TextOverflow.ellipsis),
          subtitle: Text([s.address, ?s.version].join(' · '), maxLines: 1, overflow: TextOverflow.ellipsis),
        ),
      if (_goal == Goal.guard && used.length > 1) ...[
        const SizedBox(height: 10),
        DropdownButtonFormField<String>(
          key: ValueKey(used.first.key),
          initialValue: used.first.key,
          isExpanded: true,
          decoration: InputDecoration(labelText: tr('Whose data is kept')),
          items: [
            for (final s in used)
              DropdownMenuItem(
                value: s.key,
                child: Text(s.name, overflow: TextOverflow.ellipsis),
              ),
          ],
          onChanged: _busy ? null : (k) => setState(() => _first = k),
        ),
      ],
      if (used.length > 1) ...[const SizedBox(height: 10), for (final (what, bad) in _minds) Hint(what, strong: bad)],
      if (_tried.isNotEmpty) ...[
        title(tr('Do they reach each other?')),
        for (final MapEntry(key: (from, to), value: got) in _tried.entries)
          ListTile(
            dense: true,
            contentPadding: EdgeInsets.zero,
            leading: got == null
                ? const SizedBox.square(dimension: 18, child: CircularProgressIndicator(strokeWidth: 2))
                : got['reached'] == true
                ? Icon(Icons.check, size: 18, color: c.primary)
                : Icon(Icons.error_outline, size: 18, color: c.error),
            title: Text('${net.servers[from]?.name ?? from} → ${net.servers[to]?.name ?? to}'),
            subtitle: got == null
                ? null
                : Text(
                    got['reached'] == true
                        ? tr('reached in {0} ms', [(got['ms'] as num?)?.toStringAsFixed(1) ?? '?'])
                        : [?_LinkPageState._stuck('${got['at']}'), '${got['message']}'].join('\n'),
                  ),
          ),
      ],
    ];
  }
}
