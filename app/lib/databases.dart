// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

/// A server's databases: opened with the same login, made, changed, dropped,
/// and who may enter them. Only what the server has is offered.
library;

import 'dart:async';

import 'package:material_ui/material_ui.dart';

import 'core.dart';
import 'design.dart' show Json;
import 'model.dart';
import 'network.dart' show placeOf;
import 'reaching.dart';
import 'roles.dart';
import 'server.dart';
import 'status_bar.dart';
import 'words.dart';
import 'ui.dart';

/// Whether a server like [target]'s has databases to go between; a nucleus
/// before 0.5.0 has not, which it tells only once connected.
bool listsDatabases(Map<String, Object?> target) {
  final kind = placeOf(target)?.kind;
  return kind != null && _apart.putIfAbsent(kind, () => Core.ask({'op': 'databases_apart', 'kind': kind}) == true);
}

final _apart = <String, bool>{};

class DatabasesView extends StatefulWidget {
  const DatabasesView(this.server, this.can, {super.key});
  final Server server;

  /// What a database has here.
  final Json can;

  @override
  State<DatabasesView> createState() => _DatabasesViewState();
}

class _DatabasesViewState extends State<DatabasesView> {
  List<Json>? _all;
  String? _error;
  String _search = '';

  Workspace get _w => widget.server.w;

  @override
  void initState() {
    super.initState();
    unawaited(_read());
  }

  Future<void> _read() async {
    try {
      final got = await widget.server.databases();
      if (!mounted) return;
      setState(() {
        _all = got;
        _error = null;
      });
    } on CoreError catch (e) {
      if (mounted) setState(() => _error = e.message);
    }
  }

  Future<void> _change(Json? d) async {
    await Navigator.of(context)
        .push(MaterialPageRoute<void>(builder: (_) => DatabasePage(widget.server, widget.can, d, _all ?? const [])));
    if (mounted) await _read();
  }

  /// A page in it, over the one the server page is of.
  Future<void> _open(Json d) async {
    final (name, app) = (d['name'] as String, widget.server.app);
    final nav = Navigator.of(context);
    if (d['current'] == true) {
      app.another(_w);
    } else if (widget.can['apart'] != true) {
      app.page(_w, '', schema: name);
    } else {
      final before = app.active;
      await openBeside(context, app, _w, name);
      if (app.active == before) return;
    }
    if (nav.mounted) nav.popUntil((r) => r.isFirst);
  }

  @override
  Widget build(BuildContext context) {
    final (all, theme) = (_all, Theme.of(context));
    final shown = [
      for (final d in all ?? const <Json>[])
        if ((d['name'] as String).toLowerCase().contains(_search)) d,
    ];
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Padding(
          padding: const EdgeInsets.fromLTRB(16, 12, 16, 8),
          child: Wrap(
            spacing: 8,
            runSpacing: 8,
            crossAxisAlignment: WrapCrossAlignment.center,
            children: [
              SizedBox(
                width: 200,
                child: TextField(
                  onChanged: (s) => setState(() => _search = s.trim().toLowerCase()),
                  decoration: InputDecoration(hintText: tr('Find'), prefixIcon: const Icon(Icons.search, size: 18)),
                ),
              ),
              MainButton(tr('New database'), all == null || _w.readOnly ? null : () => _change(null)),
            ],
          ),
        ),
        if (_error != null) Padding(padding: const EdgeInsets.all(16), child: Wrong(_error!)),
        Expanded(
          child: all == null && _error == null
              ? const Nothing.yet()
              : shown.isEmpty && _error == null
              ? Nothing(tr('There are none.'))
              : ListView.builder(
                  itemCount: shown.length,
                  itemBuilder: (context, i) {
                    final d = shown[i];
                    final enter = d['enter'] == true;
                    final n = d['connections'] as int?;
                    final facts = [
                      if (d['current'] == true) tr('this one'),
                      if (!enter) tr('you may not enter it'),
                      if (d['main'] == true) tr('the server’s main one'),
                      if (d['owner'] != '') tr('of {0}', [d['owner']]),
                      if (d['bytes'] case final int b) size(b),
                      if (n != null)
                        d['limit'] == null ? tr('{0} connected', [n]) : tr('{0} connected of {1}', [n, d['limit']]),
                    ];
                    return ListTile(
                      dense: true,
                      leading: Icon(enter ? Icons.storage_outlined : Icons.lock_outline, size: 20),
                      title: Text(d['name'] as String, style: const TextStyle(fontSize: 14)),
                      subtitle: Text(facts.join(' · '), maxLines: 2, overflow: TextOverflow.ellipsis),
                      trailing: enter
                          ? IconButton(
                              tooltip: tr('A page in it'),
                              icon: const Icon(Icons.open_in_new, size: 18),
                              onPressed: () => _open(d),
                            )
                          : null,
                      onTap: () => _change(d),
                    );
                  },
                ),
        ),
        if (widget.can['hidden'] == true)
          Padding(
            padding: const EdgeInsets.fromLTRB(16, 0, 16, 12),
            child: Text(
              tr('Only those you may enter are told of. A new one is closed until its owner lets others in.'),
              style: TextStyle(color: theme.colorScheme.onSurfaceVariant),
            ),
          ),
        if (widget.can['apart'] != true)
          Padding(
            padding: const EdgeInsets.fromLTRB(16, 0, 16, 12),
            child: Text(
              tr('A database is a schema here: who may do what in it is among the rights of a user.'),
              style: TextStyle(color: theme.colorScheme.onSurfaceVariant),
            ),
          ),
      ],
    );
  }
}

/// One database; new when [database] is null.
class DatabasePage extends StatefulWidget {
  const DatabasePage(this.server, this.can, this.database, this.all, {super.key});
  final Server server;
  final Json can;
  final Json? database;
  final List<Json> all;

  @override
  State<DatabasePage> createState() => DatabasePageState();
}

class DatabasePageState extends State<DatabasePage> {
  late final Json? _database = widget.database;
  late final _name = TextEditingController(text: _database?['name'] as String? ?? '');
  late final _limit = TextEditingController(text: '${_database?['limit'] ?? ''}');
  late String? _owner = _database?['owner'] as String?;
  List<String> _roles = const [];
  List<Json>? _entries;
  String? _error, _noName, _noLimit;

  /// Of a new one: whether only [_only] may enter.
  late bool _closed = widget.can['open'] != true;
  final _only = <String>{};

  /// The server's main one stays as it is, but for who may enter.
  late final _main = _database?['main'] == true;

  bool _can(String what) => widget.can[what] == true && !(_main && const {'owner', 'limit', 'rename'}.contains(what));
  bool get _reads => widget.server.w.readOnly;

  @override
  void initState() {
    super.initState();
    unawaited(_read());
  }

  @override
  void dispose() {
    _name.dispose();
    _limit.dispose();
    super.dispose();
  }

  Future<void> _read() async {
    if (!_can('owner') && !_can('enter')) return;
    try {
      final roles = await widget.server.ask({'sql': widget.server.admin!['roles']});
      final entries = _database == null ? null : await widget.server.entries(_database['name'] as String);
      if (!mounted) return;
      setState(() {
        _roles = [
          for (final r in roles)
            if (!yes(r['built_in'])) r['name']!,
        ];
        _entries = entries;
        _error = null;
      });
    } on CoreError catch (e) {
      if (mounted) setState(() => _error = e.message);
    }
  }

  Future<void> _save() async {
    final (was, name, limit) = (_database, _name.text.trim(), _limit.text.trim());
    setState(() {
      _noName = name.isEmpty
          ? tr('It needs a name.')
          : name != was?['name'] && widget.all.any((d) => d['name'] == name)
          ? tr('There is one of this name.')
          : null;
      _noLimit = limit.isNotEmpty && (int.tryParse(limit) ?? -1) < 0 ? tr('A number, or nothing for no limit.') : null;
    });
    if (_noName != null || _noLimit != null) return;
    final most = int.tryParse(limit);
    final Map<String, Object?> change;
    if (was == null) {
      change = {
        'on': 'databases',
        'what': 'make',
        'name': name,
        'owner': _owner ?? '',
        'limit': most,
        if (_can('enter') && _closed) 'only': [..._only],
      };
    } else {
      change = {
        'on': 'databases',
        'what': 'alter',
        'name': was['name'],
        if (name != was['name']) 'rename': name,
        if (_owner != was['owner']) 'owner': _owner,
        if (most != was['limit']) 'limit': {'most': most},
      };
      if (change.length == 3) return say(context, tr('Nothing is changed.'));
    }
    final done = await doChange(
      context,
      widget.server,
      change,
      title: was == null ? tr('Make {0}?', [name]) : tr('Change {0}?', [was['name']]),
      done: was == null ? tr('{0} is there.', [name]) : tr('{0} is changed.', [name]),
    );
    if (done && mounted) Navigator.pop(context);
  }

  Future<void> _right(String role, String right, bool give) async {
    final name = _database!['name'] as String;
    final who = role.isEmpty ? tr('everybody') : role;
    final done = await doChange(
      context,
      widget.server,
      {
        'on': 'databases',
        'what': 'enter',
        'name': name,
        'role': role,
        give ? 'give' : 'take': [right],
      },
      title: give ? tr('Give {0} this right?', [who]) : tr('Take this right from {0}?', [who]),
      done: tr('{0} is changed.', [name]),
    );
    if (done) await _read();
  }

  Future<void> _drop() async {
    final name = _database!['name'] as String;
    final how = await showDialog<bool>(
      context: context,
      builder: (_) => _Drop(name, busy: _can('force') ? _database['connections'] as int? : 0),
    );
    if (how == null || !mounted) return;
    final done = await doChange(
      context,
      widget.server,
      {'on': 'databases', 'what': 'drop', 'name': name, 'force': how},
      title: tr('Drop {0}?', [name]),
      done: tr('{0} is dropped.', [name]),
      warning: tr('Everything in it is lost, and cannot be brought back.'),
      act: tr('Drop'),
    );
    if (done && mounted) Navigator.pop(context);
  }

  Widget _entry(Json e) {
    final role = e['role'] as String;
    return Padding(
      padding: const EdgeInsets.symmetric(vertical: 6),
      child: Wrap(
        spacing: 8,
        runSpacing: 4,
        crossAxisAlignment: WrapCrossAlignment.center,
        children: [
          SizedBox(
            width: 180,
            child: Text(role.isEmpty ? tr('everybody') : role, maxLines: 1, overflow: TextOverflow.ellipsis),
          ),
          for (final (right, label) in [
            ('connect', tr('Enter')),
            ('create', tr('Make schemas')),
            if (_can('temporary')) ('temporary', tr('Temporary tables')),
          ])
            FilterChip(
              label: Text(label),
              selected: e[right] == true,
              onSelected: _reads ? null : (v) => _right(role, right, v),
            ),
        ],
      ),
    );
  }

  /// Who may enter one that is there.
  List<Widget> _who(ThemeData theme) {
    final entries = _entries!;
    final told = {for (final e in entries) e['role']};
    final open = entries.any((e) => e['role'] == '' && e['connect'] == true);
    final others = [
      for (final r in _roles)
        if (r != _database!['owner'] && !told.contains(r)) r,
    ];
    return [
      const Divider(height: 40),
      Text(tr('Who may enter'), style: theme.textTheme.titleSmall),
      const SizedBox(height: 4),
      Text(
        open
            ? tr('Everybody who can log in to the server. Take that right away to say who.')
            : tr('Its owner, the server’s administrators, and these:'),
        style: TextStyle(color: theme.colorScheme.onSurfaceVariant),
      ),
      const SizedBox(height: 8),
      if (!told.contains('')) _entry(const {'role': ''}),
      for (final e in entries) _entry(e),
      if (others.isNotEmpty && !_reads)
        Align(
          alignment: Alignment.centerLeft,
          child: PopupMenuButton<String>(
            tooltip: tr('Let someone in'),
            onSelected: (r) => _right(r, 'connect', true),
            itemBuilder: (_) => [for (final r in others) PopupMenuItem(value: r, child: Text(r))],
            child: Padding(
              padding: const EdgeInsets.symmetric(vertical: 10),
              child: Text(tr('Let someone in…'), style: TextStyle(color: theme.colorScheme.primary)),
            ),
          ),
        ),
    ];
  }

  @override
  Widget build(BuildContext context) {
    final (database, theme) = (_database, Theme.of(context));
    final current = database?['current'] == true;
    const gap = SizedBox(height: 14);
    final fields = !_reads && (database == null || _can('rename') || _can('owner') || _can('limit'));
    return Scaffold(
      appBar: AppBar(
        title: Text(database?['name'] as String? ?? tr('New database'), maxLines: 1, overflow: TextOverflow.ellipsis),
        actions: [
          if (database != null && !_reads && !_main)
            IconButton(
              tooltip: current && _can('apart') ? tr('It is the one this page is in') : tr('Drop'),
              icon: const Icon(Icons.delete_outline),
              onPressed: current && _can('apart') ? null : _drop,
            ),
        ],
      ),
      bottomNavigationBar: fields
          ? PageBar(children: [MainButton(database == null ? tr('Create…') : tr('Save…'), _save)])
          : null,
      body: SafeArea(
        child: Align(
          alignment: Alignment.topCenter,
          child: ConstrainedBox(
            constraints: const BoxConstraints(maxWidth: 680),
            child: ListView(
              // Room below for what is said for a moment.
              padding: const EdgeInsets.fromLTRB(20, 20, 20, 120),
              children: [
                if (_error != null) Wrong(_error!),
                TextField(
                  controller: _name,
                  autofocus: database == null,
                  autocorrect: false,
                  enabled: database == null || !_reads && _can('rename') && !current,
                  decoration: InputDecoration(
                    labelText: tr('Name'),
                    errorText: _noName,
                    helperText: current && _can('rename') ? tr('It cannot be renamed from inside.') : null,
                  ),
                ),
                if (_can('owner')) ...[
                  gap,
                  DropdownButtonFormField<String>(
                    // Built anew once the roles are known.
                    key: ValueKey(_roles.length),
                    isExpanded: true,
                    initialValue: _owner,
                    decoration: InputDecoration(labelText: tr('Owner'), hintText: tr('You')),
                    items: [
                      for (final r in {..._roles, ?_owner})
                        DropdownMenuItem(
                          value: r,
                          child: Text(r, overflow: TextOverflow.ellipsis),
                        ),
                    ],
                    onChanged: _reads ? null : (v) => setState(() => _owner = v),
                  ),
                ],
                if (_can('limit')) ...[
                  gap,
                  TextField(
                    controller: _limit,
                    enabled: !_reads,
                    keyboardType: TextInputType.number,
                    decoration: InputDecoration(
                      labelText: tr('Most connections at once'),
                      hintText: tr('No limit'),
                      errorText: _noLimit,
                    ),
                  ),
                ],
                if (database == null && _can('enter')) ...[
                  const Divider(height: 40),
                  Text(tr('Who may enter'), style: theme.textTheme.titleSmall),
                  const SizedBox(height: 8),
                  Wrap(
                    spacing: 8,
                    runSpacing: 4,
                    children: [
                      ChoiceChip(
                        label: Text(tr('Everybody')),
                        selected: !_closed,
                        onSelected: (_) => setState(() => _closed = false),
                      ),
                      ChoiceChip(
                        label: Text(tr('Only those chosen')),
                        selected: _closed,
                        onSelected: (_) => setState(() => _closed = true),
                      ),
                    ],
                  ),
                  if (_closed) ...[
                    Hint(tr('Its owner and the server’s administrators may in any case.')),
                    Wrap(
                      spacing: 8,
                      runSpacing: 4,
                      children: [
                        for (final r in _roles)
                          if (r != _owner)
                            FilterChip(
                              label: Text(r),
                              selected: _only.contains(r),
                              onSelected: (v) => setState(() => v ? _only.add(r) : _only.remove(r)),
                            ),
                      ],
                    ),
                  ],
                ],
                if (_entries != null) ..._who(theme),
              ],
            ),
          ),
        ),
      ),
    );
  }
}

/// Asks for the name of what is lost with everything in it. Whether those
/// connected are sent away; null: it stays.
class _Drop extends StatefulWidget {
  const _Drop(this.name, {required this.busy});
  final String name;

  /// How many are connected; null: it is not known.
  final int? busy;

  @override
  State<_Drop> createState() => _DropState();
}

class _DropState extends State<_Drop> {
  String _typed = '';
  bool _force = false;

  @override
  Widget build(BuildContext context) => AlertDialog(
    scrollable: true,
    title: Text(tr('Drop {0}?', [widget.name])),
    content: SizedBox(
      width: 420,
      child: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Text(tr('Everything in it is lost, and cannot be brought back.')),
          const SizedBox(height: 14),
          TextField(
            autofocus: true,
            autocorrect: false,
            onChanged: (s) => setState(() => _typed = s.trim()),
            decoration: InputDecoration(labelText: tr('Type its name to drop it')),
          ),
          if (widget.busy != 0)
            CheckboxListTile(
              contentPadding: EdgeInsets.zero,
              dense: true,
              title: Text(
                widget.busy == null
                    ? tr('Send away those connected')
                    : tr('Send away those connected ({0})', [widget.busy]),
              ),
              subtitle: Text(tr('Else it is refused while anyone is in it.')),
              value: _force,
              onChanged: (v) => setState(() => _force = v!),
            ),
        ],
      ),
    ),
    actions: [
      cancelButton(context),
      MainButton(tr('Go on…'), _typed == widget.name.trim() ? () => Navigator.pop(context, _force) : null, loses: true),
    ],
  );
}

/// The database a page is in: tapped, the others of its server, to open one.
class DatabaseSwitch extends StatefulWidget {
  const DatabaseSwitch(this.app, this.w, {super.key, required this.size});
  final AppState app;
  final Workspace w;
  final double size;

  @override
  State<DatabaseSwitch> createState() => _DatabaseSwitchState();
}

class _DatabaseSwitchState extends State<DatabaseSwitch> {
  final _field = GlobalKey();
  bool _asking = false;

  /// As the server told it, where the address does not.
  String? _told;

  Workspace get _w => widget.w;

  String get _name {
    final said = _w.openedDatabase ?? placeOf(_w.target)?.database ?? 'nucleus';
    return said.isEmpty ? _told ?? '…' : said;
  }

  void _all() => ServerPage.show(context, widget.app, _w, part: word('Databases'));

  Future<void> _choose() async {
    setState(() => _asking = true);
    final List<Json> all;
    try {
      all = (await Core.slow({'op': 'databases', 'conn': _w.conn}) as List).cast();
      _told = all.where((d) => d['current'] == true).firstOrNull?['name'] as String?;
    } on CoreError catch (e) {
      if (mounted) fail(context, e.message);
      return;
    } finally {
      if (mounted) setState(() => _asking = false);
    }
    if (!mounted) return;
    final box = _field.currentContext!.findRenderObject()! as RenderBox;
    final over = Overlay.of(context).context.findRenderObject()! as RenderBox;
    final at = box.localToGlobal(Offset(0, box.size.height), ancestor: over);
    final chosen = await showMenu<VoidCallback>(
      context: context,
      position: RelativeRect.fromLTRB(at.dx, at.dy, over.size.width - at.dx - box.size.width, 0),
      constraints: BoxConstraints(minWidth: box.size.width, maxWidth: 360),
      items: [
        for (final d in all)
          PopupMenuItem(
            enabled: d['enter'] == true && d['current'] != true,
            value: () => openBeside(context, widget.app, _w, d['name'] as String),
            child: Row(
              spacing: 10,
              children: [
                Icon(
                  d['current'] == true
                      ? Icons.check
                      : d['enter'] == true
                      ? Icons.storage_outlined
                      : Icons.lock_outline,
                  size: 18,
                ),
                Expanded(child: Text(d['name'] as String, maxLines: 1, overflow: TextOverflow.ellipsis)),
              ],
            ),
          ),
        const PopupMenuDivider(),
        PopupMenuItem(value: _all, child: Text(tr('All of them, and a new one…'))),
      ],
    );
    if (mounted) chosen?.call();
  }

  @override
  Widget build(BuildContext context) => Row(
    children: [
      Expanded(
        child: Semantics(
          button: true,
          child: InkWell(
            key: _field,
            borderRadius: BorderRadius.circular(4),
            onTap: _asking ? null : _choose,
            child: InputDecorator(
              decoration: InputDecoration(
                labelText: tr('Database'),
                suffixIconConstraints: const BoxConstraints(minWidth: 32),
                suffixIcon: _asking
                    ? const Center(
                        widthFactor: 1,
                        heightFactor: 1,
                        child: SizedBox.square(dimension: 14, child: CircularProgressIndicator(strokeWidth: 2)),
                      )
                    : const Icon(Icons.arrow_drop_down),
              ),
              child: Text(
                _name,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                style: TextStyle(fontSize: widget.size),
              ),
            ),
          ),
        ),
      ),
      IconButton(
        tooltip: tr('The server’s databases'),
        icon: const Icon(Icons.storage_outlined, size: 18),
        onPressed: _all,
      ),
    ],
  );
}
