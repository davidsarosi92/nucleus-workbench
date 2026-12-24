// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

/// Users and roles: made, changed, dropped; the roles they are members of
/// and the rights they have. What would be run is shown before it is.
library;

import 'dart:async';

import 'package:material_ui/material_ui.dart';

import 'core.dart';
import 'design.dart' show Json, SqlView;
import 'model.dart';
import 'server.dart';
import 'status_bar.dart';

/// Shows the statements of a change, and runs them if told so. Whether it
/// is done.
Future<bool> doChange(
  BuildContext context,
  Server server,
  Map<String, Object?> change, {
  required String title,
  required String done,
  String? warning,
  String act = 'Run',
}) async {
  final List<String> shown;
  try {
    shown = await server.script(change);
  } on CoreError catch (e) {
    if (context.mounted) say(context, e.message);
    return false;
  }
  if (!context.mounted) return false;
  final c = Theme.of(context).colorScheme;
  final sure = await showDialog<bool>(
    context: context,
    builder: (context) => AlertDialog(
      scrollable: true,
      title: Text(title),
      content: SizedBox(
        width: 480,
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          mainAxisSize: MainAxisSize.min,
          children: [
            if (warning != null) ...[Text(warning), const SizedBox(height: 12)],
            SqlView(server.w.conn, '${shown.join(';\n')};'),
          ],
        ),
      ),
      actions: [
        TextButton(onPressed: () => Navigator.pop(context, false), child: const Text('Cancel')),
        FilledButton(
          style: warning == null ? null : FilledButton.styleFrom(backgroundColor: c.error, foregroundColor: c.onError),
          onPressed: () => Navigator.pop(context, true),
          child: Text(act),
        ),
      ],
    ),
  );
  if (sure != true) return false;
  final why = await server.change(change, shown);
  if (!context.mounted) return why == null;
  if (why == null) {
    say(context, done);
    return true;
  }
  await showDialog<void>(
    context: context,
    builder: (context) => AlertDialog(
      scrollable: true,
      title: const Text('It could not be done'),
      content: SelectableText(why),
      actions: [FilledButton(onPressed: () => Navigator.pop(context), child: const Text('Close'))],
    ),
  );
  return false;
}

class RolesView extends StatefulWidget {
  const RolesView(this.server, {super.key});
  final Server server;

  @override
  State<RolesView> createState() => _RolesViewState();
}

class _RolesViewState extends State<RolesView> {
  List<Line>? _roles;
  String? _error;
  String _search = '';
  bool _all = false;

  @override
  void initState() {
    super.initState();
    unawaited(_read());
  }

  Future<void> _read() async {
    try {
      final got = await widget.server.ask({'sql': widget.server.admin!['roles']});
      if (mounted) {
        setState(() {
          _roles = got;
          _error = null;
        });
      }
    } on CoreError catch (e) {
      if (mounted) setState(() => _error = e.message);
    }
  }

  Future<void> _open(Line? role, {bool account = true}) async {
    await Navigator.of(context).push(
      MaterialPageRoute<void>(builder: (_) => RolePage(widget.server, role, _roles ?? const [], account: account)),
    );
    if (mounted) await _read();
  }

  @override
  Widget build(BuildContext context) {
    final (roles, c) = (_roles, Theme.of(context).colorScheme);
    final shown = [
      for (final r in roles ?? const <Line>[])
        if ((_all || !yes(r['built_in'])) && r['name']!.toLowerCase().contains(_search)) r,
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
                  decoration: const InputDecoration(
                    isDense: true,
                    hintText: 'Find',
                    prefixIcon: Icon(Icons.search, size: 18),
                    border: OutlineInputBorder(),
                  ),
                ),
              ),
              FilledButton(onPressed: roles == null ? null : () => _open(null), child: const Text('New user')),
              OutlinedButton(
                onPressed: roles == null ? null : () => _open(null, account: false),
                child: const Text('New role'),
              ),
              if (roles?.any((r) => yes(r['built_in'])) ?? false)
                FilterChip(
                  label: const Text('Built-in too'),
                  selected: _all,
                  onSelected: (v) => setState(() => _all = v),
                ),
            ],
          ),
        ),
        if (_error != null) Padding(padding: const EdgeInsets.all(16), child: Wrong(_error!)),
        Expanded(
          child: roles == null && _error == null
              ? const Center(child: CircularProgressIndicator())
              : shown.isEmpty && _error == null
              ? Center(
                  child: Padding(
                    padding: const EdgeInsets.all(24),
                    child: Text(
                      roles!.isEmpty
                          ? 'No users were made yet: only the server’s own administrator can log in.'
                          : 'There are none.',
                      textAlign: TextAlign.center,
                      style: TextStyle(color: c.onSurfaceVariant),
                    ),
                  ),
                )
              : ListView.builder(
                  itemCount: shown.length,
                  itemBuilder: (context, i) {
                    final r = shown[i];
                    final account = yes(r['account']);
                    final facts = [
                      if (yes(r['superuser'])) 'administrator',
                      if (account && !yes(r['login'])) 'may not log in',
                      if (!account) 'role',
                      if ((r['member_of'] ?? '').isNotEmpty) 'member of ${r['member_of']}',
                      if ((r['valid_until'] ?? '').isNotEmpty) 'until ${r['valid_until']}',
                    ];
                    return ListTile(
                      dense: true,
                      leading: Icon(account ? Icons.person_outline : Icons.group_outlined, size: 20),
                      title: Text(r['name']!, style: const TextStyle(fontSize: 14)),
                      subtitle: facts.isEmpty
                          ? null
                          : Text(facts.join(' · '), maxLines: 1, overflow: TextOverflow.ellipsis),
                      trailing: const Icon(Icons.chevron_right, size: 18),
                      onTap: () => _open(r),
                    );
                  },
                ),
        ),
      ],
    );
  }
}

/// One user or role; new when [role] is null.
class RolePage extends StatefulWidget {
  const RolePage(this.server, this.role, this.roles, {super.key, required this.account});
  final Server server;
  final Line? role;
  final List<Line> roles;
  final bool account;

  @override
  State<RolePage> createState() => RolePageState();
}

class RolePageState extends State<RolePage> {
  late Line? _role = widget.role;
  late final Json _rules = widget.server.admin!['role'] as Json;
  late final bool _account = _role == null ? widget.account : yes(_role!['account']);
  final _name = TextEditingController();
  final _password = TextEditingController();
  late final _limit = TextEditingController(text: _role?['connection_limit'] ?? '');
  late final _until = TextEditingController(text: _role?['valid_until'] ?? '');
  late final _on = {
    for (final k in ['login', 'superuser', 'createrole', 'createdb']) k: _was(k),
  };
  List<Line>? _grants;
  String? _error;

  bool _was(String k) => _role == null ? k == 'login' && _account : yes(_role![k]);

  @override
  void initState() {
    super.initState();
    unawaited(_read());
  }

  @override
  void dispose() {
    for (final c in [_name, _password, _limit, _until]) {
      c.dispose();
    }
    super.dispose();
  }

  Future<void> _read() async {
    final name = _role?['name'];
    if (name == null) return;
    try {
      final roles = await widget.server.ask({'sql': widget.server.admin!['roles']});
      final grants = await widget.server.ask({'grants_of': name});
      if (!mounted) return;
      setState(() {
        _role = roles.where((r) => r['name'] == name).firstOrNull ?? _role;
        _grants = grants;
        _error = null;
      });
    } on CoreError catch (e) {
      if (mounted) setState(() => _error = e.message);
    }
  }

  Future<void> _save() async {
    final isNew = _role == null;
    var name = _role?['name'] ?? _name.text.trim();
    if (name.isEmpty) return say(context, 'It needs a name.');
    if (isNew && _rules['host'] == true && _account && !name.contains('@')) name = '$name@%';
    final limit = _limit.text.trim();
    if (limit.isNotEmpty && int.tryParse(limit) == null) {
      return say(context, 'The most connections: a number, or nothing for no limit.');
    }
    final until = _until.text.trim();
    final change = {
      'what': isNew ? 'create' : 'alter',
      'name': name,
      if (_password.text.isNotEmpty) 'password': _password.text,
      for (final MapEntry(:key, :value) in _on.entries)
        if (isNew ? value : value != _was(key)) key: value,
      if (limit != (_role?['connection_limit'] ?? '')) 'limit': limit.isEmpty ? -1 : int.parse(limit),
      if (until != (_role?['valid_until'] ?? '')) 'valid_until': until,
    };
    if (!isNew && change.length == 2) return say(context, 'Nothing is changed.');
    final done = await doChange(
      context,
      widget.server,
      change,
      title: isNew ? 'Make $name?' : 'Change $name?',
      done: isNew ? '$name is there.' : '$name is changed.',
    );
    if (!done || !mounted) return;
    if (isNew) return Navigator.pop(context);
    _password.clear();
    await _read();
  }

  Future<void> _membership(String role, {required bool join}) async {
    final name = _role!['name']!;
    final done = await doChange(
      context,
      widget.server,
      {'what': join ? 'join' : 'leave', 'role': role, 'member': name},
      title: join ? 'Make $name a member of $role?' : 'Take $name out of $role?',
      done: join ? '$name is a member of $role.' : '$name is no longer a member of $role.',
    );
    if (done) await _read();
  }

  Future<void> _drop() async {
    final name = _role!['name']!;
    final done = await doChange(
      context,
      widget.server,
      {'what': 'drop', 'name': name, 'account': _account},
      title: 'Drop $name?',
      done: '$name is dropped.',
      warning: 'It cannot be brought back. A database refuses it while $name owns something.',
      act: 'Drop',
    );
    if (done && mounted) Navigator.pop(context);
  }

  Widget _switch(String key, String label, {String? about}) => SwitchListTile(
    contentPadding: EdgeInsets.zero,
    dense: true,
    title: Text(label, style: const TextStyle(fontSize: 14)),
    subtitle: about == null ? null : Text(about),
    value: _on[key]!,
    onChanged: (v) => setState(() => _on[key] = v),
  );

  @override
  Widget build(BuildContext context) {
    final (role, theme) = (_role, Theme.of(context));
    final name = role?['name'];
    final roleOptions = _rules['superuser'] == true;
    final member = [
      for (final m in (role?['member_of'] ?? '').split(', '))
        if (m.isNotEmpty) m,
    ];
    final others = [
      for (final r in widget.roles)
        if (r['name'] != name && !member.contains(r['name']) && (!yes(r['account']) || roleOptions)) r['name']!,
    ];
    const gap = SizedBox(height: 14);
    final editable = _account || roleOptions || role == null;
    return Scaffold(
      appBar: AppBar(
        title: Text(name ?? (_account ? 'New user' : 'New role'), maxLines: 1, overflow: TextOverflow.ellipsis),
        actions: [
          if (role != null && !yes(role['built_in']))
            IconButton(tooltip: 'Drop it', icon: const Icon(Icons.delete_outline), onPressed: _drop),
        ],
      ),
      body: SafeArea(
        child: Align(
          alignment: Alignment.topCenter,
          child: ConstrainedBox(
            constraints: const BoxConstraints(maxWidth: 680),
            child: ListView(
              // Room below for what is said for a moment.
              padding: const EdgeInsets.fromLTRB(20, 20, 20, 120),
              children: [
                if (role == null) ...[
                  TextField(
                    controller: _name,
                    autofocus: true,
                    autocorrect: false,
                    decoration: InputDecoration(
                      labelText: 'Name',
                      helperText: _rules['host'] == true && _account
                          ? 'As name@host to allow one host only; else it may come from anywhere.'
                          : null,
                      helperMaxLines: 2,
                      border: const OutlineInputBorder(),
                    ),
                  ),
                  gap,
                ],
                if (_account) ...[
                  TextField(
                    controller: _password,
                    obscureText: true,
                    autocorrect: false,
                    enableSuggestions: false,
                    decoration: InputDecoration(
                      labelText: role == null ? 'Password' : 'New password',
                      helperText: role == null ? null : 'Left empty it stays as it is.',
                      border: const OutlineInputBorder(),
                    ),
                  ),
                  gap,
                ],
                if (role != null && _account || roleOptions) _switch('login', 'May log in'),
                if (roleOptions) _switch('superuser', 'Administrator', about: 'May do everything.'),
                if (_rules['createrole'] == true) _switch('createrole', 'May make users and roles'),
                if (_rules['createdb'] == true) _switch('createdb', 'May make databases'),
                if (_account && _rules['limit'] == true) ...[
                  gap,
                  TextField(
                    controller: _limit,
                    keyboardType: TextInputType.number,
                    decoration: const InputDecoration(
                      labelText: 'Most connections at once',
                      hintText: 'No limit',
                      border: OutlineInputBorder(),
                    ),
                  ),
                ],
                if (_account && _rules['valid_until'] == true) ...[
                  gap,
                  TextField(
                    controller: _until,
                    decoration: const InputDecoration(
                      labelText: 'Password valid until',
                      hintText: 'For ever; or 2027-12-31',
                      border: OutlineInputBorder(),
                    ),
                  ),
                ],
                if (editable) ...[
                  gap,
                  Align(
                    alignment: Alignment.centerRight,
                    child: FilledButton(onPressed: _save, child: Text(role == null ? 'Create…' : 'Save…')),
                  ),
                ],
                if (role != null) ...[
                  const Divider(height: 40),
                  Text('Member of', style: theme.textTheme.titleMedium),
                  const SizedBox(height: 8),
                  Wrap(
                    spacing: 8,
                    runSpacing: 8,
                    crossAxisAlignment: WrapCrossAlignment.center,
                    children: [
                      for (final m in member) InputChip(label: Text(m), onDeleted: () => _membership(m, join: false)),
                      if (others.isNotEmpty)
                        PopupMenuButton<String>(
                          tooltip: 'Make it a member of a role',
                          onSelected: (r) => _membership(r, join: true),
                          itemBuilder: (_) => [for (final r in others) PopupMenuItem(value: r, child: Text(r))],
                          child: const Chip(avatar: Icon(Icons.add, size: 16), label: Text('Add')),
                        ),
                      if (member.isEmpty && others.isEmpty) const Text('There is no role to be a member of.'),
                    ],
                  ),
                  const Divider(height: 40),
                  Row(
                    children: [
                      Expanded(child: Text('Rights', style: theme.textTheme.titleMedium)),
                      OutlinedButton(onPressed: _rights, child: const Text('Change…')),
                    ],
                  ),
                  Text(
                    'What it was given itself. It also has what the roles it is a member of have.',
                    style: TextStyle(color: theme.colorScheme.onSurfaceVariant),
                  ),
                  const SizedBox(height: 8),
                  if (_error != null) Wrong(_error!),
                  if (_grants != null && _grants!.isEmpty) const Text('None.'),
                  for (final MapEntry(key: on, value: rights) in _byObject().entries)
                    ListTile(
                      contentPadding: EdgeInsets.zero,
                      dense: true,
                      title: Text(on, style: const TextStyle(fontSize: 14)),
                      subtitle: Text(rights.join(', ')),
                    ),
                ],
              ],
            ),
          ),
        ),
      ),
    );
  }

  Map<String, List<String>> _byObject() {
    final out = <String, List<String>>{};
    for (final g in _grants ?? const <Line>[]) {
      out
          .putIfAbsent('${g['kind']} ${g['object'] ?? ''}'.trim(), () => [])
          .add('${g['privilege']}${yes(g['grantable']) ? ' (may give it on)' : ''}');
    }
    return out;
  }

  Future<void> _rights() async {
    final change = await showDialog<Map<String, Object?>>(
      context: context,
      builder: (_) => RightsForm(
        _role!['name']!,
        widget.server.w.tables,
        [for (final p in _rules['table_privileges'] as List) p as String],
        schema: widget.server.w.schema,
        whole: widget.server.admin!['kind'] != 'oracle',
      ),
    );
    if (change == null || !mounted) return;
    final give = change['what'] == 'grant';
    final done = await doChange(
      context,
      widget.server,
      change,
      title: give ? 'Give these rights?' : 'Take these rights back?',
      done: give ? 'The rights are given.' : 'The rights are taken back.',
    );
    if (done) await _read();
  }
}

/// Which rights, on which table; given or taken back.
class RightsForm extends StatefulWidget {
  const RightsForm(this.role, this.tables, this.privileges, {super.key, required this.schema, required this.whole});
  final String role;
  final List<DbTable> tables;
  final List<String> privileges;

  /// The one its tables are named without.
  final String schema;

  /// All tables of a schema can be named at once.
  final bool whole;

  @override
  State<RightsForm> createState() => _RightsFormState();
}

class _RightsFormState extends State<RightsForm> {
  (String, String)? _on;
  final _chosen = <String>{};
  bool _grantable = false;

  void _go(String what) => Navigator.pop(context, {
    'what': what,
    'name': widget.role,
    'privileges': [
      for (final p in widget.privileges)
        if (_chosen.contains(p)) p,
    ],
    'schema': _on!.$1,
    'table': _on!.$2,
    if (what == 'grant') 'grantable': _grantable,
  });

  @override
  Widget build(BuildContext context) {
    final ready = _on != null && _chosen.isNotEmpty;
    String of(DbTable t) => t.schema.isEmpty ? widget.schema : t.schema;
    final schemas = {for (final t in widget.tables) of(t)};
    return AlertDialog(
      scrollable: true,
      title: Text('Rights of ${widget.role}'),
      content: SizedBox(
        width: 460,
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            DropdownButtonFormField<(String, String)>(
              isExpanded: true,
              initialValue: _on,
              decoration: const InputDecoration(labelText: 'On', border: OutlineInputBorder()),
              items: [
                if (widget.whole)
                  for (final s in schemas)
                    DropdownMenuItem(
                      value: (s, ''),
                      child: Text(s.isEmpty ? 'All tables' : 'All tables of $s', overflow: TextOverflow.ellipsis),
                    ),
                for (final t in widget.tables)
                  DropdownMenuItem(
                    value: (of(t), t.name),
                    child: Text(t.sql, overflow: TextOverflow.ellipsis),
                  ),
              ],
              onChanged: (v) => setState(() => _on = v),
            ),
            const SizedBox(height: 14),
            Wrap(
              spacing: 8,
              runSpacing: 4,
              children: [
                for (final p in widget.privileges)
                  FilterChip(
                    label: Text(p),
                    selected: _chosen.contains(p),
                    onSelected: (v) => setState(() => v ? _chosen.add(p) : _chosen.remove(p)),
                  ),
              ],
            ),
            CheckboxListTile(
              contentPadding: EdgeInsets.zero,
              dense: true,
              title: const Text('It may give them on to others'),
              value: _grantable,
              onChanged: (v) => setState(() => _grantable = v!),
            ),
          ],
        ),
      ),
      actions: [
        TextButton(onPressed: () => Navigator.pop(context), child: const Text('Cancel')),
        OutlinedButton(onPressed: ready ? () => _go('revoke') : null, child: const Text('Take back…')),
        FilledButton(onPressed: ready ? () => _go('grant') : null, child: const Text('Give…')),
      ],
    );
  }
}
