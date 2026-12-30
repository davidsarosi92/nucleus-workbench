// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

/// The connections kept, and the form that makes one.
library;

import 'dart:async';
import 'dart:io';

import 'package:file_selector/file_selector.dart';
import 'package:flutter_svg/flutter_svg.dart';
import 'package:material_ui/material_ui.dart';

import 'agents.dart';
import 'assets.dart';
import 'core.dart';
import 'databases.dart';
import 'marks.dart';
import 'export.dart';
import 'here.dart';
import 'model.dart';
import 'network.dart';
import 'status_bar.dart';
import 'sessions.dart';
import 'reaching.dart';
import 'server.dart';
import 'settings.dart';
import 'tour.dart';
import 'words.dart';
import 'ui.dart';

class ConnectionsPage extends StatelessWidget {
  const ConnectionsPage(this.app, {super.key});
  final AppState app;

  /// The databases of its server, over a page that is open already or a new one.
  Future<void> _databases(BuildContext context, SavedConnection c) async {
    final home = Navigator.of(context).context;
    final there = app.open.where((w) => w.savedId == c.id && w.linkState == 'ready').firstOrNull;
    if (there == null) {
      final before = {...app.open};
      await _open(context, c);
      if (!app.open.any((w) => !before.contains(w) && w.savedId == c.id)) return;
    } else {
      app.show(there);
    }
    final w = app.active;
    if (w == null || !home.mounted) return;
    if (!w.hasDatabases) return say(home, tr('This server’s databases cannot be listed here.'));
    await ServerPage.show(home, app, w, part: word('Databases'));
  }

  Future<void> _open(BuildContext context, SavedConnection c) => openPage(
    context,
    app,
    c.name,
    saved: c,
    edit: ({far = false}) => showConnectionForm(context, app, edit: c, far: far),
  );

  Future<void> _remove(BuildContext context, SavedConnection c) async {
    final yes = await showDialog<bool>(
      context: context,
      builder: (context) => AlertDialog(
        title: Text(tr('Remove “{0}”?', [c.name])),
        content: Text(
          [
            tr('Its password is removed from the keychain too. The database is not touched.'),
            if (app.tasksOf(c.id) case final n when n > 0) tr('Its alerts and scheduled jobs end too: {0}.', [n]),
          ].join('\n\n'),
        ),
        actions: [cancelButton(context), MainButton(tr('Remove'), () => Navigator.pop(context, true), loses: true)],
      ),
    );
    if (yes == true) await app.forget(c);
  }

  /// One that is being connected to: it can be given up.
  Widget _comingTile(Workspace w, SavedConnection c) => ListTile(
    leading: DbMark(c.target, size: 26),
    title: Text(c.name),
    subtitle: Text(tr('Connecting')),
    trailing: Row(
      mainAxisSize: MainAxisSize.min,
      children: [
        const SizedBox.square(dimension: 18, child: CircularProgressIndicator(strokeWidth: 2)),
        const SizedBox(width: 8),
        IconButton(tooltip: tr('Stop'), icon: const Icon(Icons.close), onPressed: () => app.giveUp(w)),
      ],
    ),
  );

  Widget _tile(BuildContext context, SavedConnection c) =>
      switch (app.coming.keys.where((w) => w.savedId == c.id).firstOrNull) {
        final w? => _comingTile(w, c),
        null => _savedTile(context, c),
      };

  Widget _savedTile(BuildContext context, SavedConnection c) => ListTile(
    onTap: () => _open(context, c),
    leading: DbMark(c.target, size: 26),
    title: Text(c.name),
    subtitle: Text(c.address, maxLines: 1, overflow: TextOverflow.ellipsis),
    trailing: Row(
      mainAxisSize: MainAxisSize.min,
      children: [
        if (listsDatabases(c.target))
          IconButton(
            tooltip: tr('The server’s databases'),
            icon: const Icon(Icons.storage_outlined),
            onPressed: () => _databases(context, c),
          ),
        IconButton(
          tooltip: c.favourite ? tr('Take out of favourites') : tr('Add to favourites'),
          icon: Icon(c.favourite ? Icons.star : Icons.star_border, color: c.favourite ? Colors.amber.shade700 : null),
          onPressed: () => app.favourite(c, !c.favourite),
        ),
        PopupMenuButton<String>(
          tooltip: tr('More'),
          onSelected: (v) => v == 'edit' ? showConnectionForm(context, app, edit: c) : _remove(context, c),
          itemBuilder: (_) => [
            PopupMenuItem(value: 'edit', child: Text(tr('Edit'))),
            PopupMenuItem(value: 'remove', child: Text(tr('Remove'))),
          ],
        ),
      ],
    ),
  );

  Widget _heldTile(BuildContext context, List<Map<String, Object?>> pages) {
    final (name, target) = (pages.first['name'] as String, (pages.first['target'] as Map).cast<String, Object?>());
    return ListTile(
      onTap: () => showConnectionForm(context, app, again: (name: name, target: target)),
      leading: DbMark(target, size: 26),
      title: Text(name),
      subtitle: Text(
        pages.length == 1
            ? tr('One page. It comes back when you give the password.')
            : tr('{0} pages. They come back when you give the password.', [pages.length]),
      ),
      trailing: IconButton(
        tooltip: tr('Discard'),
        icon: const Icon(Icons.close),
        onPressed: () async {
          final yes = await showDialog<bool>(
            context: context,
            builder: (context) => AlertDialog(
              scrollable: true,
              title: Text(tr('Discard the pages of “{0}”?', [name])),
              content: SqlView(null, pages.map((p) => p['sql']).join('\n\n'), maxLines: 8),
              actions: [
                cancelButton(context),
                MainButton(tr('Discard'), () => Navigator.pop(context, true), loses: true),
              ],
            ),
          );
          if (yes == true) app.dropHeld(pages);
        },
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final t = Theme.of(context);
    Widget head(String s) => Padding(
      padding: const EdgeInsets.fromLTRB(16, 20, 16, 4),
      child: Text(s, style: t.textTheme.titleSmall?.copyWith(color: t.colorScheme.outline)),
    );
    final favourites = app.saved.where((c) => c.favourite).toList();
    final others = app.saved.where((c) => !c.favourite).toList();
    return Align(
      alignment: Alignment.topCenter,
      child: ConstrainedBox(
        constraints: const BoxConstraints(maxWidth: 640),
        child: ListView(
          padding: const EdgeInsets.symmetric(vertical: 24, horizontal: 8),
          children: [
            Padding(
              padding: const EdgeInsets.fromLTRB(16, 0, 16, 20),
              child: Row(
                children: [
                  SvgPicture.asset('assets/workbench.svg', bundle: ours, width: 44, height: 44),
                  const SizedBox(width: 14),
                  Expanded(child: Text('nucleus workbench', style: t.textTheme.headlineSmall)),
                ],
              ),
            ),
            Padding(
              padding: const EdgeInsets.symmetric(horizontal: 16),
              child: Wrap(
                spacing: 8,
                runSpacing: 8,
                crossAxisAlignment: WrapCrossAlignment.center,
                children: [
                  FilledButton.icon(
                    onPressed: () => showConnectionForm(context, app),
                    icon: const Icon(Icons.add, size: 18),
                    label: Text(tr('New connection')),
                  ),
                  OutlinedButton(onPressed: () => app.scratch('Scratch database'), child: Text(tr('Scratch database'))),
                  if (hasFiles)
                    Tooltip(
                      message: tr(
                        'A nucleus database of its own on this computer: a new one in an empty folder, or one that is there',
                      ),
                      child: OutlinedButton(
                        onPressed: () => openFolder(context, app),
                        child: Text(tr('Database in a folder…')),
                      ),
                    ),
                  OutlinedButton(onPressed: () => Tour.start(app), child: Text(tr('Tour of nucleus'))),
                  OutlinedButton.icon(
                    onPressed: () => NetworkPage.show(context, app),
                    icon: const Icon(Icons.hub_outlined, size: 18),
                    label: Text(tr('Network')),
                  ),
                  if (hasAgents)
                    OutlinedButton.icon(
                      onPressed: () => AgentsPage.show(context, app),
                      icon: const Icon(Icons.smart_toy_outlined, size: 18),
                      label: Text(tr('AI agents')),
                    ),
                  // Beside the tabs, where there are any.
                  if (small(context))
                    IconButton(
                      tooltip: tr('Settings'),
                      icon: const Icon(Icons.settings_outlined),
                      onPressed: () => SettingsPage.show(context, app),
                    ),
                ],
              ),
            ),
            if (app.trouble case final why?)
              Padding(
                padding: const EdgeInsets.all(16),
                child: Wrong(tr('Saved connections and the log are not available: {0}', [why])),
              ),
            if (app.open.isNotEmpty || app.copies.isNotEmpty) head(tr('Live sessions')),
            for (final j in app.copies) CopyTile(j, key: ObjectKey(j)),
            for (final w in app.open) SessionTile(app, w, key: ObjectKey(w)),
            if (app.held.isNotEmpty) head(tr('From the last time')),
            for (final p in app.heldPlaces) _heldTile(context, p),
            if (favourites.isNotEmpty) head(tr('Favourites')),
            for (final c in favourites) _tile(context, c),
            if (others.isNotEmpty) head(favourites.isEmpty ? tr('Connections') : tr('Others')),
            for (final c in others) _tile(context, c),
            ServersHere(app),
            if (app.saved.isEmpty && app.trouble == null)
              Padding(
                padding: EdgeInsets.all(16),
                child: Text(
                  tr('Connections you save appear here. A scratch database lives in memory until it is closed.'),
                ),
              ),
          ],
        ),
      ),
    );
  }
}

/// Opens the database in a folder the user chooses, or makes one there.
Future<void> openFolder(BuildContext context, AppState app) async {
  final path = await getDirectoryPath(confirmButtonText: tr('Open'));
  if (path == null || !context.mounted) return;
  if (localTrouble(path) case final why?) return fail(context, why);
  final target = {'driver': 'local', 'path': path};
  try {
    if (app.nameOf(target) == path) {
      final name = path.split(Platform.pathSeparator).lastWhere((p) => p.isNotEmpty, orElse: () => path);
      await app.save(name: name, favourite: false, target: target);
    }
  } on CoreError catch (e) {
    if (context.mounted) fail(context, e.message);
  }
  if (context.mounted) await openPage(context, app, app.nameOf(target), target: target);
}

/// Why no database can be in this folder, if so: other files are there.
String? localTrouble(String path) {
  final names = [for (final f in Directory(path).listSync()) f.uri.pathSegments.lastWhere((p) => p.isNotEmpty)]
    ..removeWhere((n) => n.startsWith('.'));
  if (names.isEmpty || (names.contains('data') && names.contains('wal'))) return null;
  return tr('This folder has other files in it. Choose an empty one, or one with a nucleus database.');
}

/// Asks for a driver's files and adds them; its id, or null.
Future<String?> addDriver(BuildContext context) async {
  final files = await openFiles(
    acceptedTypeGroups: [
      XTypeGroup(label: tr('JDBC driver'), extensions: ['jar']),
    ],
  );
  if (files.isEmpty || !context.mounted) return null;
  final yes = await showDialog<bool>(
    context: context,
    builder: (context) => AlertDialog(
      scrollable: true,
      title: Text(tr('Add this driver?')),
      content: Text(
        tr(
          '{0}\n\nA driver is a program: it runs with your rights on this computer. Add only one from the database’s maker or another source you trust.',
          [files.map((f) => f.name).join('\n')],
        ),
      ),
      actions: [cancelButton(context), MainButton(tr('Add'), () => Navigator.pop(context, true))],
    ),
  );
  if (yes != true) return null;
  final d = await Core.slow({
    'op': 'driver_add',
    'files': [for (final f in files) f.path],
  }) as Map<String, dynamic>;
  return d['id'] as String;
}

Future<void> showConnectionForm(
  BuildContext context,
  AppState app, {
  SavedConnection? edit,
  ({String name, Map<String, Object?> target})? again,
  Map<String, Object?>? start,
  bool far = false,
}) => showDialog(
  context: context,
  builder: (_) => Dialog(
    insetPadding: const EdgeInsets.all(16),
    // Wider than the others, for its four buttons in one line.
    constraints: const BoxConstraints(minWidth: 280, maxWidth: 620),
    child: ConnectionForm(app, edit: edit, again: again, start: start, far: far),
  ),
);

class ConnectionForm extends StatefulWidget {
  const ConnectionForm(this.app, {super.key, this.edit, this.again, this.start, this.far = false});
  final AppState app;
  final SavedConnection? edit;

  /// Not saved, connected before: only its password is to be given.
  final ({String name, Map<String, Object?> target})? again;

  /// What a new one is filled in with.
  final Map<String, Object?>? start;

  /// It opens with an SSH server to be given.
  final bool far;

  @override
  State<ConnectionForm> createState() => _ConnectionFormState();
}

class _ConnectionFormState extends State<ConnectionForm> {
  late final Map<String, Object?> _t = widget.edit?.target ?? widget.again?.target ?? widget.start ?? const {};
  late final _name = TextEditingController(text: widget.edit?.name ?? widget.again?.name);
  late final _host = TextEditingController(text: '${_t['host'] ?? '127.0.0.1'}');
  late final _port = TextEditingController(text: '${_t['port'] ?? 20035}');
  late final _database = TextEditingController(text: '${_t['database'] ?? 'nucleus'}');
  late final _user = TextEditingController(text: '${_t['user'] ?? 'nucleus'}');
  late final _url = TextEditingController(text: '${_t['url'] ?? ''}');
  final _password = TextEditingController();
  late String? _ca = _t['ca'] as String?;
  late String? _certificate = _t['certificate'] as String?;
  late String? _key = _t['key'] as String?;
  late bool? _tls = _t['tls'] as bool?;
  late bool _jdbc = _t['driver'] == 'jdbc';
  late bool _favourite = widget.edit?.favourite ?? false;
  late String? _driver = _t['id'] as String?;
  late final Map<Object?, Object?>? _ssh = _t['ssh'] as Map?;
  late bool _far = widget.far || _ssh != null;
  late final _sshHost = TextEditingController(text: '${_ssh?['host'] ?? ''}');
  late final _sshPort = TextEditingController(text: '${_ssh?['port'] ?? 22}');
  late final _sshUser = TextEditingController(text: '${_ssh?['user'] ?? ''}');
  final _sshSecret = TextEditingController();
  late String? _sshKey = _ssh?['key'] as String?;
  late String? _mark = _t['mark'] as String?;
  late bool _readOnly = _t['read_only'] == true;
  List<Map<String, dynamic>> _drivers = [];
  List<Map<String, dynamic>> _profiles = [];
  String? _error;
  bool _busy = false;

  /// What came of the last try: why it cannot be reached, or the server that
  /// answered.
  Map<String, dynamic>? _unreached;
  String? _answered;

  /// What to do again once an SSH server is trusted.
  VoidCallback? _again;
  Workspace? _coming;

  @override
  void initState() {
    super.initState();
    if (hasDrivers) _loadDrivers();
    _was = _typed.map((c) => c.text).join('\n');
    for (final c in _typed) {
      c.addListener(_changed);
    }
  }

  late final _typed = [_host, _port, _database, _user, _url, _password, _sshHost, _sshPort, _sshUser, _sshSecret];
  String _was = '';

  /// What was found out was about something else.
  void _changed() {
    final now = _typed.map((c) => c.text).join('\n');
    if (now == _was) return;
    _was = now;
    if (_answered != null || _unreached != null) setState(_forget);
  }

  void _forget() => _answered = _unreached = null;

  void _change(VoidCallback f) => setState(() {
    _forget();
    f();
  });

  @override
  void dispose() {
    // Left while it was on its way.
    if (_coming case final w?) scheduleMicrotask(() => widget.app.giveUp(w));
    for (final c in [_name, ..._typed]) {
      c.dispose();
    }
    super.dispose();
  }

  Future<void> _loadDrivers() async {
    try {
      final a = await Core.slow({'op': 'drivers'}) as Map<String, dynamic>;
      if (!mounted) return;
      setState(() {
        _drivers = (a['installed'] as List).cast();
        _profiles = (a['profiles'] as List).cast();
        if (!_drivers.any((d) => d['id'] == _driver)) _driver = _drivers.firstOrNull?['id'] as String?;
      });
    } on CoreError catch (e) {
      if (mounted) setState(() => _error = e.message);
    }
  }

  Future<void> _addDriver() => _guard(() async {
    final id = await addDriver(context);
    if (id == null) return;
    _driver = id;
    await _loadDrivers();
  });

  Future<void> _guard(Future<void> Function() f) async {
    setState(() {
      _busy = true;
      _error = null;
      _forget();
    });
    try {
      await f();
    } on CoreError catch (e) {
      _error = e.message;
    }
    if (mounted) setState(() => _busy = false);
  }

  /// What to connect to, or null when something is missing.
  Map<String, Object?>? _target() {
    final t = _place();
    if (t != null && _far) {
      final port = int.tryParse(_sshPort.text.trim());
      if (_sshHost.text.trim().isEmpty || _sshUser.text.trim().isEmpty || port == null || port < 1 || port > 65535) {
        setState(() => _error = tr('The SSH server needs a host, a port from 1 to 65535 and a user.'));
        return null;
      }
      t['ssh'] = {
        'host': _sshHost.text.trim(),
        'port': port,
        'user': _sshUser.text.trim(),
        if (_sshKey != null) 'key': _sshKey,
        // Left empty when editing: the one kept stays.
        if (_sshSecret.text.isNotEmpty || widget.edit == null) 'secret': _sshSecret.text,
      };
    }
    return t == null
        ? null
        : {
            ...t,
            if (_mark != null) 'mark': _mark,
            if (_readOnly) 'read_only': true,
            // Set on the page of agents.
            'agents': ?_t['agents'],
            'agents_private': ?_t['agents_private'],
          };
  }

  Map<String, Object?>? _place() {
    if (_jdbc) {
      if (_driver == null || !_url.text.trim().startsWith('jdbc:')) {
        setState(
          () => _error = _driver == null
              ? tr('Add the database’s driver first.')
              : tr('The address starts with “jdbc:”.'),
        );
        return null;
      }
      return {'driver': 'jdbc', 'id': _driver, 'url': _url.text.trim(), 'user': _user.text};
    }
    if ((_certificate == null) != (_key == null)) {
      setState(() => _error = tr('A client certificate needs both its file and its private key.'));
      return null;
    }
    final port = int.tryParse(_port.text.trim());
    if (_host.text.trim().isEmpty || port == null || port < 1 || port > 65535) {
      setState(() => _error = tr('A host and a port from 1 to 65535 are needed.'));
      return null;
    }
    return {
      'driver': 'nucleus',
      'host': _host.text.trim(),
      'port': port,
      'user': _user.text,
      'database': _database.text.trim(),
      'tls': _tls,
      'ca': _ca,
      'certificate': _certificate,
      'key': _key,
    };
  }

  String _title(Map<String, Object?> t) => _name.text.trim().isNotEmpty ? _name.text.trim() : widget.app.nameOf(t);

  /// Connects to [t] and leaves again; whether it answered.
  Future<bool> _reachable(Map<String, Object?> t) async {
    final edit = widget.edit;
    final a = await Core.slow({
      'op': 'try',
      'saved': edit?.id,
      // Left empty when editing: the password kept is used.
      'target': {...t, if (edit == null || _password.text.isNotEmpty) 'password': _password.text},
    }) as Map<String, dynamic>;
    final e = (a['error'] as Map?)?.cast<String, dynamic>();
    if (!mounted) return false;
    setState(() {
      _unreached = e;
      _answered = e == null ? tr('It works: {0}, in {1} ms.', [a['server'], a['ms']]) : null;
    });
    return e == null;
  }

  void _test() {
    final t = _target();
    if (t == null) return;
    _again = _test;
    _guard(() => _reachable(t));
  }

  /// A page, and the form is done; or why there is none.
  Future<void> _open(String name, {Map<String, Object?>? target, String? saved}) async {
    final (:page, :error) = await widget.app.reach(name, target: target, saved: saved, started: (w) => _coming = w);
    _coming = null;
    if (!mounted) return;
    if (page != null) {
      Navigator.pop(context);
    } else {
      setState(() => _unreached = error);
    }
  }

  void _connect() {
    final t = _target();
    if (t == null) return;
    _again = _connect;
    _guard(() => _open(_title(t), target: {...t, 'password': _password.text}));
  }

  Future<void> _trust() async {
    final e = _unreached!;
    await _guard(() => trustServer(_target()!['ssh']! as Map, '${e['hint']}'));
    if (mounted && _error == null) _again?.call();
  }

  Future<void> _save({required bool connect}) async {
    final t = _target();
    if (t == null) return;
    _again = () => _save(connect: connect);
    await _guard(() async {
      // Nothing is kept of what does not work, unless only that is asked for.
      if (connect && !await _reachable(t)) return;
      final name = _title(t);
      // Left empty when editing: the password kept stays.
      final password = widget.edit != null && _password.text.isEmpty ? null : _password.text;
      final (:id, :warning) = await widget.app.save(
        id: widget.edit?.id ?? '',
        name: name,
        favourite: _favourite,
        target: t,
        password: password,
      );
      if (!mounted) return;
      final home = Navigator.of(context).context;
      Navigator.pop(context);
      if (!home.mounted) return;
      if (warning != null) {
        fail(home, tr('Saved, but the password could not be kept: {0}', [warning]));
      }
      if (!connect) return;
      final kept = widget.app.saved.where((c) => c.id == id).firstOrNull;
      if (warning == null && kept != null) {
        await openPage(home, widget.app, name, saved: kept);
      } else {
        await openPage(home, widget.app, name, target: {...t, 'password': _password.text});
      }
    });
  }

  Widget _encryption(ColorScheme c) {
    Widget file(String label, String hint, String? value, void Function(String?) set) => ListTile(
      dense: true,
      contentPadding: EdgeInsets.zero,
      title: Text(label),
      subtitle: Text(value ?? hint, maxLines: 1, overflow: TextOverflow.ellipsis),
      trailing: value == null
          ? TextButton(
              onPressed: () async {
                final f = await openFile();
                if (f != null && mounted) _change(() => set(f.path));
              },
              child: Text(tr('Choose…')),
            )
          : IconButton(
              tooltip: tr('Leave out'),
              icon: const Icon(Icons.close, size: 16),
              onPressed: () => _change(() => set(null)),
            ),
    );
    final files = _ca != null || _certificate != null || _key != null;
    return Padding(
      padding: const EdgeInsets.only(bottom: 4),
      child: ExpansionTile(
        dense: true,
        tilePadding: EdgeInsets.zero,
        shape: const Border(),
        initiallyExpanded: files || _tls != null,
        title: Text(tr('Encryption and certificates')),
        children: [
          DropdownButtonFormField<bool?>(
            key: ValueKey(files),
            initialValue: files ? true : _tls,
            isExpanded: true,
            decoration: const InputDecoration(labelText: 'TLS'),
            items: [
              DropdownMenuItem(child: Text(tr('Unless the server is this computer'))),
              DropdownMenuItem(value: true, child: Text(tr('Always'))),
              DropdownMenuItem(value: false, child: Text(tr('Never: others can read the traffic'))),
            ],
            // A certificate means nothing without it.
            onChanged: files ? null : (v) => _change(() => _tls = v),
          ),
          file(tr('Server’s authority (CA)'), tr('The public ones'), _ca, (v) => _ca = v),
          file(tr('Client certificate'), tr('None: the password is used'), _certificate, (v) => _certificate = v),
          file(tr('Its private key'), tr('Stays in its file; only its place is kept'), _key, (v) => _key = v),
        ],
      ),
    );
  }

  Widget _tunnel(Widget Function(TextEditingController, String, {bool secret, String? hint}) field) => Column(
    crossAxisAlignment: CrossAxisAlignment.stretch,
    children: [
      SwitchListTile(
        dense: true,
        contentPadding: EdgeInsets.zero,
        title: Text(tr('Through an SSH server')),
        value: _far,
        onChanged: (v) => _change(() => _far = v),
      ),
      if (_far) ...[
        const SizedBox(height: 6),
        Row(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Expanded(flex: 5, child: field(_sshHost, tr('SSH host'))),
            const SizedBox(width: 8),
            Expanded(flex: 2, child: field(_sshPort, tr('Port'))),
          ],
        ),
        Row(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Expanded(child: field(_sshUser, tr('SSH user'))),
            const SizedBox(width: 8),
            Expanded(
              child: field(
                _sshSecret,
                _sshKey == null ? tr('SSH password') : tr('The key’s password'),
                secret: true,
                hint: widget.edit != null
                    ? tr('Unchanged when empty')
                    : _sshKey != null
                    ? tr('If it has one')
                    : hasFiles
                    ? tr('Empty: the SSH agent’s keys')
                    : null,
              ),
            ),
          ],
        ),
        if (hasFiles)
          ListTile(
            dense: true,
            contentPadding: EdgeInsets.zero,
            title: Text(tr('Private key')),
            subtitle: Text(
              _sshKey ?? tr('None: the password or the SSH agent is used'),
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
            ),
            trailing: _sshKey == null
                ? TextButton(
                    onPressed: () async {
                      final f = await openFile();
                      if (f != null && mounted) _change(() => _sshKey = f.path);
                    },
                    child: Text(tr('Choose…')),
                  )
                : IconButton(
                    tooltip: tr('Leave out'),
                    icon: const Icon(Icons.close, size: 16),
                    onPressed: () => _change(() => _sshKey = null),
                  ),
          ),
      ],
    ],
  );

  @override
  Widget build(BuildContext context) {
    final c = Theme.of(context).colorScheme;
    Widget field(TextEditingController e, String label, {bool secret = false, String? hint}) => Padding(
      padding: const EdgeInsets.only(bottom: 10),
      child: TextField(
        controller: e,
        obscureText: secret,
        autocorrect: false,
        enableSuggestions: false,
        decoration: InputDecoration(labelText: label, hintText: hint),
      ),
    );
    final chosen = _drivers.where((d) => d['id'] == _driver).firstOrNull;
    final word = '${chosen?['class'] ?? ''}'.toLowerCase();
    final example = _profiles.where((p) => word.contains((p['url'] as String).split(':')[1])).firstOrNull;
    // Only the fields scroll: the buttons are in sight in any window.
    final fields = SingleChildScrollView(
      padding: const EdgeInsets.fromLTRB(20, 8, 20, 0),
      child: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          if (hasDrivers) ...[
            SegmentedButton<bool>(
              showSelectedIcon: false,
              segments: [
                ButtonSegment(value: false, icon: DbMark({'driver': 'nucleus'}), label: Text('nucleus')),
                ButtonSegment(
                  value: true,
                  icon: Icon(Icons.storage_outlined, size: 16),
                  label: Text(tr('Other database')),
                ),
              ],
              selected: {_jdbc},
              onSelectionChanged: (s) => _change(() {
                _jdbc = s.first;
                // Nucleus's own user means nothing elsewhere.
                if (_jdbc && _user.text == 'nucleus') _user.clear();
                if (!_jdbc && _user.text.isEmpty) _user.text = 'nucleus';
                _error = null;
              }),
            ),
            const SizedBox(height: 14),
          ],
          Row(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Expanded(child: field(_name, tr('Name'))),
              IconButton(
                tooltip: _favourite ? tr('Take out of favourites') : tr('Add to favourites'),
                isSelected: _favourite,
                icon: const Icon(Icons.star_border),
                selectedIcon: Icon(Icons.star, color: Colors.amber.shade700),
                onPressed: () => setState(() => _favourite = !_favourite),
              ),
            ],
          ),
          if (_jdbc) ...[
            Row(
              children: [
                Expanded(
                  child: _drivers.isEmpty
                      ? Text(
                          tr('No driver yet: add the .jar the database’s maker gives.'),
                          style: TextStyle(color: c.outline),
                        )
                      : DropdownButtonFormField<String>(
                          key: ValueKey(_driver),
                          initialValue: _driver,
                          isExpanded: true,
                          decoration: InputDecoration(labelText: tr('Driver')),
                          items: [
                            for (final d in _drivers)
                              DropdownMenuItem(
                                value: d['id'] as String,
                                child: Text('${d['name']} ${d['version']}', overflow: TextOverflow.ellipsis),
                              ),
                          ],
                          onChanged: (v) => _change(() => _driver = v),
                        ),
                ),
                const SizedBox(width: 8),
                OutlinedButton(onPressed: _busy ? null : _addDriver, child: Text(tr('Add driver…'))),
              ],
            ),
            const SizedBox(height: 10),
            field(_url, tr('Address'), hint: example?['example'] as String? ?? 'jdbc:…'),
          ] else ...[
            Row(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Expanded(flex: 5, child: field(_host, tr('Host'))),
                const SizedBox(width: 8),
                Expanded(flex: 2, child: field(_port, tr('Port'))),
              ],
            ),
            field(_database, tr('Database or branch')),
          ],
          Row(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Expanded(child: field(_user, tr('User'))),
              const SizedBox(width: 8),
              Expanded(
                child: field(
                  _password,
                  tr('Password'),
                  secret: true,
                  hint: widget.edit == null ? null : tr('Unchanged when empty'),
                ),
              ),
            ],
          ),
          if (!_jdbc && hasDrivers) _encryption(c),
          _tunnel(field),
          const SizedBox(height: 8),
          DropdownButtonFormField<String?>(
            initialValue: _mark,
            isExpanded: true,
            decoration: InputDecoration(labelText: tr('Marked as')),
            items: [
              DropdownMenuItem(child: Text(tr('Nothing'))),
              for (final (m, name) in [
                ('production', tr('Production: asks before every change')),
                ('test', tr('Test')),
                ('development', tr('Development')),
              ])
                DropdownMenuItem(
                  value: m,
                  child: Row(
                    children: [
                      Icon(Icons.circle, size: 10, color: markColour(m)),
                      const SizedBox(width: 8),
                      Expanded(child: Text(name, overflow: TextOverflow.ellipsis)),
                    ],
                  ),
                ),
            ],
            onChanged: (v) => setState(() => _mark = v),
          ),
          SwitchListTile(
            dense: true,
            contentPadding: EdgeInsets.zero,
            title: Text(tr('Only read')),
            subtitle: Text(tr('Statements that change something are refused')),
            value: _readOnly,
            onChanged: (v) => setState(() => _readOnly = v),
          ),
        ],
      ),
    );
    return Column(
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Padding(
          padding: const EdgeInsets.fromLTRB(20, 20, 20, 8),
          child: Text(
            widget.edit == null ? tr('New connection') : tr('Edit connection'),
            style: Theme.of(context).textTheme.titleLarge,
          ),
        ),
        Flexible(child: fields),
        Padding(
          padding: const EdgeInsets.fromLTRB(20, 8, 20, 16),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              if (_error case final e?) Wrong(e),
              if (_unreached case final e?) NoConnection(e),
              if (_unreached case final e? when asksForTrust(e))
                Align(
                  alignment: Alignment.centerLeft,
                  child: OtherButton(tr('Trust it and connect'), _busy ? null : _trust),
                ),
              if (_answered case final a?)
                Row(
                  children: [
                    Icon(Icons.check_circle_outline, size: 18, color: c.primary),
                    const SizedBox(width: 8),
                    Expanded(child: Text(a)),
                  ],
                ),
              if (_busy) const LinearProgressIndicator(),
              const SizedBox(height: 8),
              Wrap(
                alignment: WrapAlignment.end,
                spacing: 4,
                runSpacing: 8,
                children: [
                  cancelButton(context),
                  OtherButton(tr('Test connection'), _busy ? null : _test),
                  if (widget.edit == null) OtherButton(tr('Connect once'), _busy ? null : _connect),
                  // One that does not answer now can be kept all the same.
                  if (widget.edit != null || _unreached != null)
                    OtherButton(tr('Save'), _busy ? null : () => _save(connect: false)),
                  MainButton(tr('Save and connect'), _busy ? null : () => _save(connect: true)),
                ],
              ),
            ],
          ),
        ),
      ],
    );
  }
}
