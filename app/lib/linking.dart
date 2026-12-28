// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

/// Servers searched for or written in, and two of them linked: what is to
/// happen is shown before anything does.
part of 'network.dart';

/// Does it and logs it as it was shown, without passwords; why it failed.
Future<String?> _did(AppState app, String title, List<String> shown, Future<dynamic> Function() f) async {
  final from = DateTime.now();
  String? why;
  try {
    await f();
  } on CoreError catch (e) {
    why = e.message;
  }
  app.record(
    LogEntry(
      at: from,
      connection: title,
      outcome: why == null ? 'done' : 'failed',
      sql: shown.join(';\n'),
      message: why ?? '',
      ms: DateTime.now().difference(from).inMilliseconds,
    ),
  );
  return why;
}

/// A name of letters without accents, digits and `_`, made of any other.
String plainName(String s) {
  const accents = {
    'áàâäãåā': 'a',
    'éèêëēě': 'e',
    'íìîïī': 'i',
    'óòôöõőø': 'o',
    'úùûüűū': 'u', //
    'çćč': 'c',
    'ñń': 'n',
    'šś': 's',
    'žźż': 'z',
    'ýÿ': 'y',
    'ß': 'ss',
    'ł': 'l',
  };
  var out = s.toLowerCase();
  accents.forEach((from, to) => out = out.replaceAll(RegExp('[$from]'), to));
  return out.replaceAll(RegExp('[^a-z0-9_]+'), '_').replaceAll(RegExp(r'^_+|_+$'), '');
}

class AddDialog extends StatefulWidget {
  const AddDialog({super.key});

  @override
  State<AddDialog> createState() => _AddDialogState();
}

class _AddDialogState extends State<AddDialog> {
  final _at = TextEditingController();
  String? _wrong;
  bool _busy = false, _anyway = false;

  @override
  void dispose() {
    _at.dispose();
    super.dispose();
  }

  Future<void> _add() async {
    final at = readAddress(_at.text);
    if (at == null) return setState(() => _wrong = tr('A host and a port from 1 to 65535 are needed.'));
    Json? told;
    if (!_anyway) {
      setState(() => _busy = true);
      try {
        told = await Core.slow({'op': 'network_probe', 'host': at.host, 'port': at.port}) as Json?;
      } on CoreError catch (e) {
        if (mounted) {
          setState(() {
            _busy = false;
            _wrong = e.message;
          });
        }
        return;
      }
      if (!mounted) return;
      if (told == null) {
        return setState(() {
          _busy = false;
          _anyway = true;
          _wrong = tr('No nucleus answers there now.');
        });
      }
    }
    if (mounted) Navigator.pop(context, (host: at.host, port: at.port, told: told));
  }

  @override
  Widget build(BuildContext context) => AlertDialog(
    scrollable: true,
    title: Text(tr('Add a server')),
    content: Column(
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        TextField(
          controller: _at,
          autofocus: true,
          autocorrect: false,
          decoration: InputDecoration(labelText: tr('Address'), hintText: '192.168.1.10:20035', errorText: _wrong),
          onChanged: (_) => setState(() {
            _wrong = null;
            _anyway = false;
          }),
          onSubmitted: (_) => _busy ? null : _add(),
        ),
        Hint(tr('A nucleus server. Any other comes here when you save a connection to it.')),
      ],
    ),
    actions: [cancelButton(context), MainButton(_anyway ? tr('Add it anyway') : tr('Add'), _busy ? null : _add)],
  );
}

class SearchDialog extends StatefulWidget {
  const SearchDialog({super.key});

  @override
  State<SearchDialog> createState() => _SearchDialogState();
}

class _SearchDialogState extends State<SearchDialog> {
  final _where = TextEditingController(), _ports = TextEditingController(text: '20035');
  String? _wrong, _wrongPorts;
  Job? _job;
  Timer? _timer;

  @override
  void initState() {
    super.initState();
    unawaited(_nets());
  }

  @override
  void dispose() {
    _timer?.cancel();
    if (_job case final j?) Core.stopJob(j.id);
    _where.dispose();
    _ports.dispose();
    super.dispose();
  }

  /// This device's own networks: the 256 addresses around each of its own.
  Future<void> _nets() async {
    try {
      final all = await NetworkInterface.list(type: InternetAddressType.IPv4);
      final own = {
        for (final i in all)
          for (final a in i.addresses)
            if (!a.isLoopback && !a.isLinkLocal && _private(a.rawAddress)) '${a.rawAddress.take(3).join('.')}.0/24',
      };
      if (mounted && _where.text.isEmpty) setState(() => _where.text = ['127.0.0.1', ...own.take(4)].join(', '));
    } on SocketException {
      // It is typed in.
    }
  }

  static bool _private(List<int> a) =>
      a[0] == 10 || a[0] == 192 && a[1] == 168 || a[0] == 172 && a[1] >= 16 && a[1] < 32;

  Future<void> _search() async {
    try {
      Core.ask({'op': 'network_ports', 'ports': _ports.text});
    } on CoreError {
      return setState(() => _wrongPorts = tr('Each from 1 to 65535, a range from the lower one to the higher.'));
    }
    final job = Job(tr('Search'));
    setState(() {
      _wrong = _wrongPorts = null;
      _job = job;
    });
    _timer = Timer.periodic(const Duration(milliseconds: 150), (_) => setState(() {}));
    try {
      final got =
          await Core.slow({'op': 'network_search', 'at': _where.text, 'ports': _ports.text, 'job': job.id}) as List;
      _job = null;
      if (mounted) Navigator.pop(context, got.cast<Json>());
    } on CoreError catch (e) {
      _job = null;
      if (mounted) setState(() => _wrong = e.message);
    } finally {
      _timer?.cancel();
    }
  }

  @override
  Widget build(BuildContext context) {
    final job = _job, at = job == null ? null : Core.progress(job.id);
    return AlertDialog(
      scrollable: true,
      title: Text(tr('Search a network')),
      content: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          TextField(
            controller: _where,
            enabled: job == null,
            autocorrect: false,
            minLines: 1,
            maxLines: 3,
            decoration: InputDecoration(labelText: tr('Where'), errorText: _wrong, errorMaxLines: 3),
            onChanged: (_) => _wrong == null ? null : setState(() => _wrong = null),
          ),
          Hint(tr('Addresses, names or ranges: 192.168.1.0/24, 10.0.0.5-20, db.local')),
          const SizedBox(height: 10),
          TextField(
            controller: _ports,
            enabled: job == null,
            autocorrect: false,
            decoration: InputDecoration(
              labelText: tr('Ports'),
              hintText: '20035',
              errorText: _wrongPorts,
              errorMaxLines: 3,
            ),
            onChanged: (_) => _wrongPorts == null ? null : setState(() => _wrongPorts = null),
          ),
          Hint(tr('Ports or ranges: 20035, 20130-20150, 201* (20100-20199). Left empty: 20035.')),
          const SizedBox(height: 10),
          Hint(
            tr(
              'Each address is asked only whether a nucleus is there: nobody is logged in, and no password is sent. Search only networks that are yours to search.',
            ),
          ),
          if (job != null) ...[
            const SizedBox(height: 14),
            LinearProgressIndicator(value: at == null || at.$2 == 0 ? null : at.$1 / at.$2),
            const SizedBox(height: 6),
            Text(tr('{0} of {1} asked', [at?.$1 ?? 0, at?.$2 ?? 0]), style: const TextStyle(fontSize: 12.5)),
          ],
        ],
      ),
      actions: [
        cancelButton(context),
        // Stopped, it still gives what it has found.
        if (job != null) MainButton(tr('Stop'), () => Core.stopJob(job.id)) else MainButton(tr('Search'), _search),
      ],
    );
  }
}

/// Which of the three two servers are to be: `reads`, `copy`, `cluster`.
Future<String?> askHow(BuildContext context, NetServer a, NetServer b) => showDialog<String>(
  context: context,
  builder: (context) {
    Widget one(String how, IconData icon, String title, String about) => ListTile(
      contentPadding: const EdgeInsets.symmetric(horizontal: 4, vertical: 4),
      leading: Icon(icon),
      title: Text(title),
      subtitle: Text(about),
      onTap: () => Navigator.pop(context, how),
    );
    return SimpleDialog(
      title: Text(tr('Link “{0}” and “{1}”', [a.name, b.name])),
      contentPadding: const EdgeInsets.fromLTRB(20, 12, 20, 16),
      children: [
        one(
          'reads',
          Icons.link,
          tr('Read the other’s tables'),
          tr('A database sees the tables of another where they are. Nothing is copied; done from here.'),
        ),
        one(
          'copy',
          Icons.copy_all_outlined,
          tr('Keep a copy'),
          tr('One follows the other: to read from, and to take over if it is lost. Commands to run on the machines.'),
        ),
        one(
          'cluster',
          Icons.hub_outlined,
          tr('Make them a cluster'),
          tr('One new database spread over several servers. Commands to run on the machines.'),
        ),
        Align(alignment: Alignment.centerRight, child: cancelButton(context)),
      ],
    );
  },
);

/// What one server can do to see another's tables; the core knows.
class LinkAbout {
  LinkAbout._(this._told);
  final Json _told;

  static LinkAbout? of(NetServer reader, NetServer other) {
    if (!reader.familiar || !other.familiar) return null;
    final told = Core.ask({'op': 'network_ways', 'reader': reader.core, 'other': other.core});
    return told is Json ? LinkAbout._(told) : null;
  }

  List<String> get ways => (_told['ways'] as List).cast();
  bool get into => _told['into'] == true;
  bool get schema => _told['schema'] == true;
  bool get tls => _told['tls'] == true;

  /// It can be told which certificate to trust.
  bool get trust => _told['trust'] == true;

  /// `never`, `choice`: as the link is made, `login`: as its login may.
  String get writes => _told['writes'] as String;

  /// Attached, its tables are only read unless the link says otherwise.
  bool get attachedChoice => _told['attached_choice'] == true;

  /// [writes], of the way that was chosen.
  String writing(String way) => writes == 'login' && attachedChoice && way == 'attach' ? 'choice' : writes;
  bool get tables => _told['tables'] == true;

  /// Through a program of nucleus's beside the vendor's driver.
  bool get bridge => _told['bridge'] == true;
  bool get passing => _told['passing'] == true;
  String get path => _told['path'] as String;
}

/// A database made to read the tables of another.
class LinkPage extends StatefulWidget {
  const LinkPage(this.net, this.a, this.b, {super.key});
  final Network net;
  final Pick a, b;

  /// The database that reads now; null: nothing was done.
  static Future<Pick?> show(BuildContext context, Network net, Pick a, Pick b) =>
      Navigator.of(context).push(MaterialPageRoute<Pick>(builder: (_) => LinkPage(net, a, b)));

  @override
  State<LinkPage> createState() => _LinkPageState();
}

class _LinkPageState extends State<LinkPage> {
  late Pick _reader = widget.a, _other = widget.b;
  final _name = TextEditingController(), _into = TextEditingController();
  final _schema = TextEditingController(text: 'public');
  final _host = TextEditingController(), _port = TextEditingController();
  final _source = TextEditingController();
  final _user = TextEditingController(), _password = TextEditingController(), _trust = TextEditingController();
  late final _all = [_name, _into, _schema, _host, _port, _source, _user, _password, _trust];
  String _way = 'attach';
  bool _tls = false, _readsOnly = true, _busy = false;
  String? _error;

  /// Which tables the other has, where they are made one by one; and of
  /// which database and schema that was asked.
  Json? _tables;
  String _tablesOf = '';
  Timer? _soon;

  Network get net => widget.net;
  NetServer get _here => net.servers[_reader.server]!;
  NetServer get _there => net.servers[_other.server]!;
  LinkAbout get _about => LinkAbout.of(_here, _there)!;

  static bool _can(NetServer reader, NetServer other) => LinkAbout.of(reader, other) != null;

  @override
  void initState() {
    super.initState();
    if (!_can(_here, _there) && _can(_there, _here)) _turn();
    _begin();
    for (final c in _all) {
      c.addListener(_typed);
    }
  }

  @override
  void dispose() {
    _soon?.cancel();
    for (final c in _all) {
      c.dispose();
    }
    super.dispose();
  }

  void _turn() {
    final was = _reader;
    _reader = _other;
    _other = was;
  }

  void _typed() {
    setState(() => _error = null);
    _askTables();
  }

  /// Once the typing stops.
  void _askTables() {
    final of = '$_other ${_schema.text.trim()}';
    if (!_can(_here, _there) || !_about.tables || of == _tablesOf) return;
    _tablesOf = of;
    _tables = null;
    _soon?.cancel();
    _soon = Timer(const Duration(milliseconds: 400), () async {
      final way = _other.base == null ? null : _there.through(_other.base!);
      if (way == null) return;
      Json? got;
      String? why;
      try {
        got = await Core.slow({
          'op': 'network_tables',
          ...way,
          'database': _other.base,
          'schema': _schema.text.trim(),
        }) as Json;
      } on CoreError catch (e) {
        why = e.message;
      }
      if (!mounted || of != _tablesOf) return;
      setState(() {
        _tables = got;
        _error = why;
        // Typed in anew, it is asked again.
        if (why != null) _tablesOf = '';
      });
    });
  }

  /// A name the reader does not have yet.
  String _free(String name) {
    final plain = plainName(name);
    final had = {
      for (final l in net.links)
        if (l.from.server == _reader.server && (l.from.base == null || l.from == _reader)) l.name.toLowerCase(),
    };
    final base = plain.isEmpty || plain == 'public' || RegExp('^[0-9]').hasMatch(plain) ? 'far_$plain' : plain;
    var out = base;
    for (var n = 2; had.contains(out); n++) {
      out = '${base}_$n';
    }
    return out;
  }

  Pick _in(Pick p) {
    final s = net.servers[p.server]!;
    // One there is a connection to, if none was said.
    return (
      server: p.server,
      base: p.base ?? s.bases.where((b) => s.way(b) != null).firstOrNull ?? s.bases.firstOrNull,
    );
  }

  void _begin() {
    _reader = _in(_reader);
    _other = _in(_other);
    final p = _there;
    final target = p.saved.firstOrNull?.target ?? p.open.firstOrNull?.target;
    _name.text = _into.text = _free(_other.base ?? 'far');
    _host.text = p.host;
    _port.text = '${p.port}';
    _user.text = '${target?['user'] ?? ''}';
    _password.clear();
    _trust.clear();
    final about = LinkAbout.of(_here, _there);
    // Another nucleus takes it only encrypted, but on its own machine.
    _tls = about != null && about.tls && (target?['tls'] == true || _here.kind == 'nucleus' && !_own(p.host));
    _source.text = _free(_other.base ?? 'far');
    if (about?.bridge == true) {
      // Beside the reader, unless said otherwise.
      _host.text = '127.0.0.1';
      _port.text = '20050';
      _tls = false;
    }
    _way = about?.ways.first ?? 'attach';
    _readsOnly = true;
    _schema.text = switch (p.kind) {
      'sqlserver' => 'dbo',
      'oracle' || 'db2' => '${target?['user'] ?? ''}'.toUpperCase(),
      _ => 'public',
    };
    _askTables();
  }

  Json get _link => {
    'name': _name.text.trim(),
    'kind': _there.core,
    'host': _host.text.trim(),
    'port': int.tryParse(_port.text.trim()) ?? 0,
    'database': _about.bridge ? _source.text.trim() : _other.base ?? '',
    'user': _user.text.trim(),
    'password': _password.text,
    'tls': _tls,
    'trust': _tls && _about.trust ? _trust.text.trim() : '',
    'way': _way,
    'reads_only': _about.writing(_way) == 'choice' && _readsOnly,
    if (_tables case final t?) ...{'tables': t['tables'], 'version': t['version']},
    'schema': _schema.text.trim(),
    'into': _into.text.trim(),
  };

  /// What keeps it from being done.
  String? get _missing {
    final port = int.tryParse(_port.text.trim());
    if (_reader.base == null || _here.through(_reader.base!) == null) {
      return _here.kind == 'duckdb'
          ? tr('Open a page of “{0}” first: a DuckDB attaches for that page only.', [_here.name])
          : tr('Connect to “{0}” first: it is what is changed.', [_reader.base ?? _here.name]);
    }
    if (_other.base == null) return tr('Its database is needed.');
    if (_name.text.trim().isEmpty || _about.into && _into.text.trim().isEmpty) return tr('It needs a name.');
    if (_host.text.trim().isEmpty || port == null || port < 1 || port > 65535) {
      return tr('A host and a port from 1 to 65535 are needed.');
    }
    if (_about.bridge && _source.text.trim().isEmpty) return tr('What the bridge calls it is needed.');
    if (_about.schema && _schema.text.trim().isEmpty) return tr('Its schema is needed.');
    if (_about.tables) {
      if (_there.through(_other.base!) == null) {
        return tr('Connect to “{0}” too: its tables are taken over one by one.', [_other.base]);
      }
      if (_tables == null) {
        return _error == null ? tr('Its tables are being asked for…') : tr('Its tables are not known.');
      }
      if ((_tables!['tables'] as List).isEmpty) return tr('No tables are seen there.');
    }
    return _user.text.trim().isEmpty ? tr('A user of the other server is needed.') : null;
  }

  List<String> _script() =>
      (Core.ask({'op': 'network_script', 'reader': _here.core, 'link': _link}) as List).cast<String>();

  Future<void> _do() async {
    final way = _here.through(_reader.base!)!, link = _link;
    setState(() {
      _busy = true;
      _error = null;
    });
    Json? unreached;
    final shown = _script();
    final why = await _did(net.app, _here.name, shown, () async {
      unreached = await Core.slow({'op': 'network_do', ...way, 'link': link}) as Json?;
    });
    if (why == null) {
      net.made(_here, link, behind: _about.bridge ? _there : null, base: _other.base);
    }
    if (!mounted) return;
    if (why != null) {
      return setState(() {
        _busy = false;
        _error = why;
      });
    }
    if (unreached case final u?) {
      await showTold(
        context,
        tr('Linked, but the other server is not reached'),
        '${tr('The link is made, but “{0}” could not read through it:', [_reader.base])}\n\n'
        '${switch (_stuck('${u['at']}')) {
          final String where => '$where\n\n',
          null => '',
        }}${u['message']}\n\n'
        '${tr('Drop the link and make it anew once this is put right.')}',
      );
    } else {
      say(context, tr('“{0}” sees the tables of “{1}”: {2}', [_reader.base, _other.base, _path]));
    }
    if (mounted) Navigator.pop(context, _reader);
  }

  /// Where nucleus says it got stuck, and what helps.
  static String? _stuck(String at) => switch (at) {
    'refused' => tr('It was not tried: this server does not take the link as it is.'),
    'name' => tr('The host’s name is not known from there. Give its address, or a name that server knows.'),
    'network' => tr('Nobody answers there: the address, the port, or a firewall between them.'),
    'tls' => tr('The encryption failed: its certificate is not trusted, or it offers none.'),
    'protocol' => tr('Something else answers there, or a version too far from this one.'),
    'login' => tr('It is reached, but does not let this user in: the user, the password or the database.'),
    _ => null,
  };

  /// How a table is read through it.
  String get _path => _about.path
      .replaceAll('{name}', _name.text.trim())
      .replaceAll('{into}', _into.text.trim())
      .replaceAll('{schema}', _schema.text.trim())
      .replaceAll('{database}', _other.base ?? '');

  /// Where the password ends up, which is not the same everywhere.
  String get _kept => switch (_here.kind) {
    'nucleus' => tr('Best one that may only read. The password is kept in the database’s secrets, and is not shown.'),
    'postgresql' => tr(
      'Best one that may only read. PostgreSQL keeps the password in its catalog, where its superusers can read it.',
    ),
    'mysql' || 'mariadb' => tr(
      'Best one that may only read. The password is kept in the table mysql.servers, where the administrators can read it.',
    ),
    'sqlserver' => tr(
      'Best one that may only read. SQL Server keeps the password encrypted, and only your login uses it.',
    ),
    'trino' => tr(
      'Best one that may only read. Trino writes the whole statement into its log and shows it on its web page, with the password.',
    ),
    'duckdb' => tr('Best one that may only read. The password is kept in memory, until the page is closed.'),
    _ => tr('Best one that may only read. The password is kept by “{0}”.', [_here.name]),
  };

  Widget _linkName() => TextField(
    controller: _name,
    autocorrect: false,
    decoration: InputDecoration(labelText: tr('Name of the link')),
  );

  Widget _which(String label, Pick p, void Function(String) set) {
    final s = net.servers[p.server]!;
    return DropdownButtonFormField<String>(
      key: ValueKey(p),
      isExpanded: true,
      initialValue: p.base,
      decoration: InputDecoration(labelText: label, helperText: s.address),
      items: [
        for (final b in s.bases)
          DropdownMenuItem(
            value: b,
            child: Text('$b · ${s.name}', overflow: TextOverflow.ellipsis),
          ),
      ],
      onChanged: _busy ? null : (v) => setState(() => set(v!)),
    );
  }

  @override
  Widget build(BuildContext context) {
    if (!_can(_here, _there)) {
      return Scaffold(
        appBar: AppBar(title: Text(tr('Read the other’s tables'))),
        body: Nothing(
          tr(
            '{0} and {1} cannot be linked from here: neither has a way of its own to the other, or it needs settings on its machine. The guide lists what can be.',
            [_here.kindName, _there.kindName],
          ),
        ),
      );
    }
    final missing = _missing, about = _about;
    const gap = SizedBox(height: 14);
    String? sql;
    if (missing == null) {
      try {
        sql = _script().join(';\n');
      } on CoreError catch (e) {
        sql = '-- ${e.message}';
      }
    }
    Widget pair(Widget a, Widget b) => LayoutBuilder(
      builder: (context, box) => box.maxWidth < 480
          ? Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [a, gap, b])
          : Row(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Expanded(child: a),
                const SizedBox(width: 12),
                Expanded(child: b),
              ],
            ),
    );
    return Scaffold(
      appBar: AppBar(title: Text(tr('Read the other’s tables'), overflow: TextOverflow.ellipsis)),
      bottomNavigationBar: PageBar(
        wrong: missing,
        children: [cancelButton(context), MainButton(tr('Link'), missing != null || _busy ? null : _do)],
      ),
      body: SafeArea(
        child: Align(
          alignment: Alignment.topCenter,
          child: ConstrainedBox(
            constraints: const BoxConstraints(maxWidth: 680),
            child: ListView(
              padding: const EdgeInsets.fromLTRB(20, 20, 20, 120),
              children: [
                if (_error case final why?) Wrong(why),
                if (_busy) const LinearProgressIndicator(),
                _which(tr('Who reads'), _reader, (b) {
                  _reader = (server: _reader.server, base: b);
                  _name.text = _into.text = _free(_other.base ?? 'far');
                }),
                Center(
                  child: IconButton(
                    tooltip: tr('Turn it round'),
                    icon: const Icon(Icons.swap_vert),
                    onPressed: _busy || !_can(_there, _here)
                        ? null
                        : () => setState(() {
                            _turn();
                            _begin();
                          }),
                  ),
                ),
                _which(tr('Whose tables'), _other, (b) {
                  _other = (server: _other.server, base: b);
                  _name.text = _into.text = _free(b);
                }),
                if (about.ways.length > 1) ...[
                  gap,
                  RadioGroup<String>(
                    groupValue: _way,
                    onChanged: (v) => _busy ? null : setState(() => _way = v!),
                    child: Column(
                      children: [
                        RadioListTile(
                          value: 'attach',
                          contentPadding: EdgeInsets.zero,
                          title: Text(tr('All its tables, as they are there')),
                          subtitle: Text(tr('New ones are seen too. From nucleus 0.5.0.')),
                        ),
                        RadioListTile(
                          value: 'import',
                          contentPadding: EdgeInsets.zero,
                          title: Text(tr('Those it has now, as foreign tables')),
                          subtitle: Text(
                            about.writes == 'never'
                                ? tr('Each can be given to others or dropped by itself.')
                                : tr(
                                    'Each can be given to others or dropped by itself, and written if the user below may.',
                                  ),
                          ),
                        ),
                      ],
                    ),
                  ),
                ],
                gap,
                if (about.into || about.schema)
                  pair(
                    TextField(
                      controller: about.into ? _into : _name,
                      autocorrect: false,
                      decoration: InputDecoration(labelText: tr('Seen here as')),
                    ),
                    about.schema
                        ? TextField(
                            controller: _schema,
                            autocorrect: false,
                            decoration: InputDecoration(labelText: tr('Its schema there')),
                          )
                        : _linkName(),
                  )
                else
                  _linkName(),
                Hint(tr('A table is read as {0}', [_path])),
                if (about.into && about.schema) ...[gap, _linkName()],
                gap,
                if (about.bridge) ...[
                  Hint(
                    tr(
                      'nucleus reaches it through nucleus-odbc, a program of its own that loads {0}’s ODBC driver. Set it up first, beside this server or beside {0}: the guide shows how.',
                      [_there.kindName],
                    ),
                    strong: true,
                  ),
                  gap,
                  TextField(
                    controller: _source,
                    autocorrect: false,
                    decoration: InputDecoration(labelText: tr('What the bridge calls it')),
                  ),
                  Hint(tr('The name in brackets in the bridge’s settings, as [erp].')),
                  gap,
                ],
                pair(
                  TextField(
                    controller: _host,
                    autocorrect: false,
                    decoration: InputDecoration(
                      labelText: about.bridge ? tr('The bridge’s host, from there') : tr('Its host, from there'),
                    ),
                  ),
                  TextField(
                    controller: _port,
                    keyboardType: TextInputType.number,
                    decoration: InputDecoration(labelText: tr('Port')),
                  ),
                ),
                if (!about.bridge)
                  Hint(
                    _own(_host.text.trim()) && !_own(_here.host)
                        ? tr(
                            'This address means the machine of “{0}” itself. Give the one it reaches the other server at.',
                            [_here.name],
                          )
                        : tr('As “{0}” reaches it: that may be another address than yours.', [_here.name]),
                    strong: _own(_host.text.trim()) && !_own(_here.host),
                  ),
                gap,
                pair(
                  TextField(
                    controller: _user,
                    autocorrect: false,
                    decoration: InputDecoration(labelText: tr('User there')),
                  ),
                  TextField(
                    controller: _password,
                    obscureText: true,
                    decoration: InputDecoration(labelText: tr('Password')),
                  ),
                ),
                Hint(_kept),
                if (about.tls)
                  SwitchListTile(
                    contentPadding: EdgeInsets.zero,
                    title: Text(tr('Encrypted (TLS), its certificate checked')),
                    subtitle: about.bridge
                        ? Text(tr('As far as the bridge. From there on it is the driver’s own settings.'))
                        : null,
                    value: _tls,
                    onChanged: _busy ? null : (v) => setState(() => _tls = v),
                  )
                else
                  Hint(
                    tr(
                      'Whether this link is encrypted is not set from here: between machines, ask their administrator.',
                    ),
                    strong: !_own(_host.text.trim()),
                  ),
                if (about.trust && _tls) ...[
                  TextField(
                    controller: _trust,
                    autocorrect: false,
                    minLines: 1,
                    maxLines: 5,
                    style: const TextStyle(fontFamily: codeFont, fontFamilyFallback: codeFonts, fontSize: 12),
                    decoration: InputDecoration(labelText: tr('Its certificate, if you trust it by itself')),
                  ),
                  Hint(
                    tr(
                      'Only if no public authority issued it: the authority’s certificate (PEM), or the SHA-256 fingerprint of the server’s own. From nucleus 0.5.0.',
                    ),
                  ),
                  gap,
                ],
                if (about.writing(_way) == 'choice')
                  SwitchListTile(
                    contentPadding: EdgeInsets.zero,
                    title: Text(tr('Only reading')),
                    subtitle: Text(
                      about.attachedChoice
                          ? tr(
                              'Off: what the user above may write there, can be written from here. From nucleus 0.5.1.',
                            )
                          : tr('Off: what the user above may write there, can be written from here.'),
                    ),
                    value: _readsOnly,
                    onChanged: _busy ? null : (v) => setState(() => _readsOnly = v),
                  )
                else if (about.writing(_way) == 'login')
                  Hint(
                    tr('What the user above may write there, can be written from here too: give one that only reads.'),
                  ),
                if (about.tables && _tables != null)
                  Hint(
                    tr('{0} tables are taken over as they are now; one made later needs the link made anew.', [
                      (_tables!['tables'] as List).length,
                    ]),
                  ),
                if (about.passing)
                  Hint(tr('It lasts until the page is closed. The first time, DuckDB downloads its extension for it.')),
                if (sql != null) ...[
                  const SizedBox(height: 10),
                  Text(tr('What is done in “{0}”', [_reader.base]), style: Theme.of(context).textTheme.titleSmall),
                  const SizedBox(height: 6),
                  SqlView(null, sql),
                ],
              ],
            ),
          ),
        ),
      ),
    );
  }
}

/// What to run on each machine, where nucleus takes it only at its start.
class CommandsPage extends StatelessWidget {
  const CommandsPage(this.net, this.how, this.servers, {this.witness = false, super.key});
  final Network net;

  /// `copy`, `guard`: copies that take over by themselves, `cluster`.
  final String how;
  final List<NetServer> servers;
  final bool witness;

  static Future<void> show(
    BuildContext context,
    Network net,
    String how,
    List<NetServer> servers, {
    bool witness = false,
  }) =>
      Navigator.of(context)
          .push(MaterialPageRoute<void>(builder: (_) => CommandsPage(net, how, servers, witness: witness)));

  @override
  Widget build(BuildContext context) {
    final cluster = how == 'cluster';
    final steps = commandsFor(how, servers, witness: witness);
    final own = servers.where((s) => _own(s.host)).length;
    final far = witness || own < servers.length;
    final loop = far && own > 0;
    return Scaffold(
      appBar: AppBar(
        title: Text(switch (how) {
          'cluster' => tr('Make them a cluster'),
          'guard' => tr('Go on when a server is lost'),
          _ => tr('Keep a copy'),
        }, overflow: TextOverflow.ellipsis),
      ),
      bottomNavigationBar: PageBar(children: [closeButton(context)]),
      body: SafeArea(
        child: Align(
          alignment: Alignment.topCenter,
          child: ConstrainedBox(
            constraints: const BoxConstraints(maxWidth: 680),
            child: ListView(
              padding: const EdgeInsets.fromLTRB(20, 20, 20, 40),
              children: [
                Text(
                  tr(
                    'nucleus takes this when a server starts, not from a connection: run these on the machines themselves. Nothing is changed from here.',
                  ),
                ),
                const SizedBox(height: 10),
                Hint(
                  cluster
                      ? tr(
                          'The cluster begins empty: the databases there are now stay outside of it. It survives the loss of a node from three nodes on.',
                        )
                      : tr('What {0} have now does not go into the copies: it stays in their old directories.', [
                          servers.skip(1).map((s) => s.name).join(', '),
                        ]),
                  strong: true,
                ),
                if (far)
                  Hint(
                    tr(
                      'Between machines nucleus speaks only encrypted: each machine needs a certificate that names its address, good for a server and a client, all of one authority. The three files are the machine’s certificate, its key, and the authority’s certificate.',
                    ),
                  ),
                if (cluster)
                  Hint(
                    tr(
                      'All nodes are started with the same password: they log in to one another with it. How to move a database into the cluster is in nucleus’s docs/cluster.md.',
                    ),
                  )
                else if (servers.first.bases.length > 1)
                  Hint(
                    tr('“{0}” has several databases: nucleus does not copy such a server yet.', [servers.first.name]),
                    strong: true,
                  ),
                if (loop)
                  Hint(
                    tr(
                      'One of the addresses is this machine’s own name for itself: write the one the other reaches it at.',
                    ),
                    strong: true,
                  ),
                for (final (i, (what, command)) in steps.indexed) ...[
                  const SizedBox(height: 18),
                  Row(
                    children: [
                      Expanded(child: Text('${i + 1}. $what', style: Theme.of(context).textTheme.titleSmall)),
                      IconButton(
                        tooltip: tr('Copy'),
                        icon: const Icon(Icons.copy, size: 18),
                        onPressed: () {
                          unawaited(Clipboard.setData(ClipboardData(text: command)));
                          say(context, tr('Copied'));
                        },
                      ),
                    ],
                  ),
                  Container(
                    padding: const EdgeInsets.all(12),
                    decoration: BoxDecoration(
                      color: Theme.of(context).colorScheme.surfaceContainerHigh,
                      borderRadius: BorderRadius.circular(8),
                    ),
                    child: SelectableText(
                      command,
                      style: const TextStyle(
                        fontFamily: codeFont,
                        fontFamilyFallback: codeFonts,
                        fontSize: 13,
                        height: 1.4,
                      ),
                    ),
                  ),
                ],
                const SizedBox(height: 14),
                Hint(
                  tr(
                    'Words in capitals are yours to fill in. Then ask the servers again: the graph shows what came of it.',
                  ),
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}
