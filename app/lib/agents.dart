// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

/// The gate for AI agents: who may do what, what they ask for, what they did.
library;

import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import 'core.dart';
import 'marks.dart';
import 'model.dart';
import 'status_bar.dart';

String short(String s) {
  final one = s.trim().replaceAll(RegExp(r'\s+'), ' ');
  return one.length > 200 ? '${one.substring(0, 200)}…' : one;
}

/// Agents run beside the app: not on phones.
final bool hasAgents = hasDrivers;

/// The gate as the core has it: asked for news while it is open.
class Agents extends ChangeNotifier {
  Agents(this._app);
  final AppState _app;
  Map<String, dynamic>? _status;
  int _version = 0;
  Timer? _timer;
  bool _gone = false;

  /// Why it could not be opened, if so.
  String? trouble;

  bool get on => _status != null;
  int get port => _status?['port'] as int? ?? 0;
  String get url => _status?['url'] as String? ?? '';
  String get token => _status?['token'] as String? ?? '';
  List<Map<String, dynamic>> _list(String k) => ((_status?[k] as List?) ?? const []).cast();
  List<Map<String, dynamic>> get requests => _list('requests');
  List<Map<String, dynamic>> get waiting => [
    for (final r in requests)
      if (r['stage'] == 'waiting') r,
  ];
  List<Map<String, dynamic>> get shown => _list('shown');
  List<Map<String, dynamic>> get recent => _list('recent');

  /// Their branches, by the saved connection's id.
  Map<String, List<String>> get branches => {
    for (final e in ((_status?['branches'] as Map?) ?? const {}).entries) '${e.key}': (e.value as List).cast<String>(),
  };

  /// Opens the gate if it was left open.
  Future<void> start() async {
    if (!hasAgents) return;
    final kept = await Core.slow({'op': 'setting', 'name': 'agents'});
    if (kept is Map && kept['on'] == true) await _open(kept['port'] as int?);
  }

  Future<void> _open(int? port) async {
    try {
      final s = await Core.slow({'op': 'gate_open', 'port': port, 'temp': Directory.systemTemp.path});
      if (_gone) {
        await Core.slow({'op': 'gate_close'});
        return;
      }
      _take(s as Map<String, dynamic>);
      trouble = null;
      _timer ??= Timer.periodic(const Duration(milliseconds: 400), (_) => look());
    } on CoreError catch (e) {
      trouble = e.message;
    }
    if (!_gone) notifyListeners();
  }

  Future<void> turn(bool on, {int? port}) async {
    if (on) {
      await _open(port);
    } else {
      _timer?.cancel();
      _timer = null;
      await Core.slow({'op': 'gate_close'});
      _status = null;
      trouble = null;
    }
    await Core.slow({
      'op': 'set_setting',
      'name': 'agents',
      'value': {'on': on && trouble == null, 'port': port},
    });
    if (!_gone) notifyListeners();
  }

  void _take(Map<String, dynamic> s) {
    _status = s;
    _version = s['version'] as int;
  }

  void look() {
    if (!on || Core.ask({'op': 'gate_version'}) == _version) return;
    final had = {for (final r in waiting) r['id']};
    final s = Core.ask({'op': 'gate'}), deeds = _status?['deeds'] as int? ?? 0;
    if (s == null) return;
    _take(s as Map<String, dynamic>);
    // Over the pages that have no [AgentsBar].
    final r = waiting.where((r) => !had.contains(r['id'])).firstOrNull;
    if (r != null && !AgentsPage._open) {
      _app.tell?.call('${r['agent']} asks to change ${r['name']}.');
    }
    final now = DateTime.now();
    final news = [
      for (final d in recent.take((s['deeds'] as int) - deeds))
        LogEntry(
          at: now.subtract(Duration(milliseconds: d['ago_ms'] as int)),
          connection: '${d['name']} · ${d['agent']}',
          outcome: d['ok'] == true ? 'done' : 'failed',
          sql: d['sql'] as String,
          message: d['sql'] == '' ? '${d['tool']}: ${d['outcome']}' : d['outcome'] as String,
        ),
    ];
    if (news.isNotEmpty) _app.recorded(news);
    notifyListeners();
  }

  void answer(String id, bool yes, [String words = '']) {
    try {
      Core.ask({'op': 'gate_answer', 'id': id, 'yes': yes, 'words': words});
    } on CoreError catch (e) {
      _app.tell?.call(e.message);
    }
    look();
  }

  void dismiss(String id) {
    Core.ask({'op': 'gate_dismiss', 'id': id});
    look();
  }

  void renew() {
    Core.ask({'op': 'gate_renew'});
    look();
  }

  Future<void> dropBranch(String saved, String name) async {
    try {
      await Core.slow({'op': 'gate_drop_branch', 'saved': saved, 'name': name});
    } on CoreError catch (e) {
      _app.tell?.call(e.message);
    }
    look();
  }

  @override
  void dispose() {
    _gone = true;
    _timer?.cancel();
    if (on) Core.ask({'op': 'gate_close'});
    super.dispose();
  }
}

/// Over every page, while something waits for the user.
class AgentsBar extends StatelessWidget {
  const AgentsBar(this.app, {super.key});
  final AppState app;

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: app.agents,
    builder: (context, _) {
      final all = app.agents.waiting;
      if (all.isEmpty) return const SizedBox.shrink();
      final c = Theme.of(context).colorScheme;
      final first = all.first;
      return Material(
        color: c.tertiaryContainer,
        child: InkWell(
          onTap: () => AgentsPage.show(context, app),
          child: Padding(
            padding: const EdgeInsets.fromLTRB(16, 4, 8, 4),
            child: Row(
              children: [
                Icon(Icons.smart_toy_outlined, size: 18, color: c.onTertiaryContainer),
                const SizedBox(width: 10),
                Expanded(
                  child: Text(
                    all.length == 1
                        ? '${first['agent']} asks to change ${first['name']}'
                        : '${all.length} changes wait for your decision',
                    maxLines: 2,
                    overflow: TextOverflow.ellipsis,
                    style: TextStyle(color: c.onTertiaryContainer),
                  ),
                ),
                TextButton(onPressed: () => AgentsPage.show(context, app), child: const Text('Look')),
              ],
            ),
          ),
        ),
      );
    },
  );
}

class AgentsPage extends StatelessWidget {
  const AgentsPage(this.app, {super.key});
  final AppState app;
  static bool _open = false;

  static Future<void> show(BuildContext context, AppState app) async {
    if (_open) return;
    _open = true;
    try {
      await Navigator.of(context).push(MaterialPageRoute<void>(builder: (_) => AgentsPage(app)));
    } finally {
      _open = false;
    }
  }

  Agents get agents => app.agents;

  SavedConnection? _saved(String id) => app.saved.where((c) => c.id == id).firstOrNull;

  Workspace? _go(BuildContext context, String id, {String? branch}) {
    final c = _saved(id);
    if (c == null) return null;
    return app.connect(c.name, saved: c.id, branch: branch);
  }

  /// Opens the database and its branch, and shows how their tables differ.
  Future<void> _compare(BuildContext context, String id, String branch) async {
    final like = _go(context, id, branch: branch), main = _go(context, id);
    if (main == null || like == null) return;
    Navigator.pop(context);
    for (var i = 0; i < 600; i++) {
      if ([main, like].every((w) => w.linkState == 'ready' && w.design != null)) {
        return app.compare?.call(main, like);
      }
      if ([main, like].any((w) => w.linkState == 'lost' || !app.open.contains(w))) return;
      await Future<void>.delayed(const Duration(milliseconds: 50));
    }
  }

  Widget _connection(BuildContext context, SavedConnection c) {
    final only = c.target['read_only'] == true;
    final has = switch (c.target['agents']) {
      'ask' => only ? 'read' : 'ask',
      'read' => 'read',
      _ => 'none',
    };
    return ListTile(
      contentPadding: EdgeInsets.zero,
      leading: DbMark(c.target, size: 24),
      title: Row(
        children: [
          Flexible(child: Text(c.name, maxLines: 1, overflow: TextOverflow.ellipsis)),
          if (markColour(c.target['mark'] as String?) case final m?)
            Padding(
              padding: const EdgeInsets.only(left: 8),
              child: Icon(Icons.circle, size: 9, color: m),
            ),
        ],
      ),
      trailing: DropdownButton<String>(
        value: has,
        underline: const SizedBox.shrink(),
        items: [
          const DropdownMenuItem(value: 'none', child: Text('Not let in')),
          const DropdownMenuItem(value: 'read', child: Text('May read')),
          if (!only) const DropdownMenuItem(value: 'ask', child: Text('Asks to change')),
        ],
        onChanged: (v) async {
          try {
            await app.save(
              id: c.id,
              name: c.name,
              favourite: c.favourite,
              target: {...c.target, 'agents': v}..removeWhere((k, x) => k == 'agents' && x == 'none'),
            );
          } on CoreError catch (e) {
            if (context.mounted) say(context, e.message);
          }
        },
      ),
    );
  }

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: Listenable.merge([app, agents]),
    builder: (context, _) {
      final t = Theme.of(context), c = t.colorScheme;
      Widget head(String s) => Padding(
        padding: const EdgeInsets.only(top: 28, bottom: 8),
        child: Text(s, style: t.textTheme.titleMedium),
      );
      final asked = [...agents.waiting, ...agents.requests.where((r) => r['stage'] != 'waiting').toList().reversed];
      return Scaffold(
        appBar: AppBar(title: const Text('AI agents')),
        body: SafeArea(
          child: Align(
            alignment: Alignment.topCenter,
            child: ConstrainedBox(
              constraints: const BoxConstraints(maxWidth: 760),
              child: ListView(
                padding: const EdgeInsets.fromLTRB(20, 12, 20, 32),
                children: [
                  SwitchListTile(
                    contentPadding: EdgeInsets.zero,
                    title: const Text('Let agents in'),
                    subtitle: const Text(
                      'Claude Code, Cursor and other AI programs on this computer reach the connections you choose '
                      'below, through the workbench. They never see a password, and what would change something '
                      'waits for you.',
                    ),
                    value: agents.on,
                    onChanged: agents.turn,
                  ),
                  if (agents.trouble case final why?) ...[
                    SelectableText(why, style: TextStyle(color: c.error)),
                    Align(
                      alignment: Alignment.centerLeft,
                      child: TextButton(
                        onPressed: () => agents.turn(true, port: 0),
                        child: const Text('Use another port'),
                      ),
                    ),
                  ],
                  if (asked.isNotEmpty) head('Changes asked for'),
                  for (final r in asked) RequestCard(agents, r, key: ValueKey(r['id'])),
                  if (agents.shown.isNotEmpty) head('Left for you to look at'),
                  for (final s in agents.shown)
                    ListTile(
                      contentPadding: EdgeInsets.zero,
                      title: Text(s['title'] as String),
                      subtitle: Text(
                        '${s['agent']} · ${s['name']}\n${s['sql']}',
                        maxLines: 3,
                        overflow: TextOverflow.ellipsis,
                      ),
                      trailing: Row(
                        mainAxisSize: MainAxisSize.min,
                        children: [
                          TextButton(
                            onPressed: () {
                              _go(context, s['connection'] as String, branch: s['branch'] as String?)?.sql.text =
                                  '${s['sql']};';
                              agents.dismiss(s['id'] as String);
                              Navigator.pop(context);
                            },
                            child: const Text('Open'),
                          ),
                          IconButton(
                            tooltip: 'Take it off the list',
                            icon: const Icon(Icons.close, size: 18),
                            onPressed: () => agents.dismiss(s['id'] as String),
                          ),
                        ],
                      ),
                    ),
                  if (agents.on) ...[head('Connect one'), _Ways(agents)],
                  head('What they may use'),
                  if (app.saved.isEmpty)
                    const Text('Save a connection first: agents are let to saved ones only.')
                  else
                    for (final s in app.saved) _connection(context, s),
                  if (app.saved.isNotEmpty)
                    Text(
                      'May read: one statement at a time that only reads, a limited number of rows. What they read '
                      'goes to the AI they work with. Asks to change: you see each change and approve or refuse it; '
                      'on nucleus they may also make branches of their own and work there freely.',
                      style: TextStyle(fontSize: 12, color: c.outline),
                    ),
                  if (agents.branches.isNotEmpty) head('Their branches'),
                  for (final e in agents.branches.entries)
                    for (final b in e.value)
                      ListTile(
                        contentPadding: EdgeInsets.zero,
                        leading: const Icon(Icons.fork_right),
                        title: Text(b, maxLines: 1, overflow: TextOverflow.ellipsis),
                        subtitle: Text(_saved(e.key)?.name ?? 'A connection that is not saved any more'),
                        trailing: PopupMenuButton<VoidCallback>(
                          tooltip: 'What to do with it',
                          onSelected: (f) => f(),
                          itemBuilder: (_) => [
                            if (_saved(e.key) != null) ...[
                              PopupMenuItem(
                                value: () {
                                  _go(context, e.key, branch: b);
                                  Navigator.pop(context);
                                },
                                child: const Text('Open it'),
                              ),
                              PopupMenuItem(
                                value: () => _compare(context, e.key, b),
                                child: const Text('Compare its tables with the database’s'),
                              ),
                            ],
                            PopupMenuItem(value: () => agents.dropBranch(e.key, b), child: const Text('Drop it')),
                          ],
                        ),
                      ),
                  if (agents.recent.isNotEmpty) head('What they did'),
                  for (final d in agents.recent.take(50)) _Deed(d),
                ],
              ),
            ),
          ),
        ),
      );
    },
  );
}

/// A change an agent asks for, and the user's decision.
class RequestCard extends StatefulWidget {
  const RequestCard(this.agents, this.r, {super.key});
  final Agents agents;
  final Map<String, dynamic> r;

  @override
  State<RequestCard> createState() => _RequestCardState();
}

class _RequestCardState extends State<RequestCard> {
  /// The words of a refusal, while they are written.
  TextEditingController? _words;

  @override
  void dispose() {
    _words?.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final r = widget.r, t = Theme.of(context), c = t.colorScheme;
    final id = r['id'] as String, stage = r['stage'] as String, outcome = r['outcome'] as String;
    final waits = stage == 'waiting';
    final small = TextStyle(fontSize: 12, color: c.outline);
    return Card(
      margin: const EdgeInsets.only(bottom: 12),
      child: Padding(
        padding: const EdgeInsets.all(16),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Row(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Expanded(
                  child: Text.rich(
                    TextSpan(
                      children: [
                        TextSpan(
                          text: '${r['agent']}',
                          style: const TextStyle(fontWeight: FontWeight.bold),
                        ),
                        const TextSpan(text: ' asks to change '),
                        TextSpan(
                          text: '${r['name']}',
                          style: const TextStyle(fontWeight: FontWeight.bold),
                        ),
                        if (r['production'] == true)
                          TextSpan(
                            text: '  production',
                            style: TextStyle(color: markColour('production'), fontWeight: FontWeight.bold),
                          ),
                      ],
                    ),
                  ),
                ),
                if (!waits && stage != 'running')
                  IconButton(
                    tooltip: 'Take it off the list',
                    visualDensity: VisualDensity.compact,
                    icon: const Icon(Icons.close, size: 18),
                    onPressed: () => widget.agents.dismiss(id),
                  ),
              ],
            ),
            const SizedBox(height: 8),
            SelectableText('“${r['why']}”'),
            const SizedBox(height: 10),
            Container(
              constraints: BoxConstraints(maxHeight: waits ? 320 : 96),
              decoration: BoxDecoration(color: c.surfaceContainerHighest, borderRadius: BorderRadius.circular(6)),
              child: SingleChildScrollView(
                padding: const EdgeInsets.all(10),
                child: SelectableText(
                  r['sql'] as String,
                  style: const TextStyle(
                    fontFamily: 'Menlo',
                    fontFamilyFallback: ['monospace', 'Consolas'],
                    fontSize: 13,
                    height: 1.4,
                  ),
                ),
              ),
            ),
            if (waits) ...[
              for (final x in r['touches'] as List)
                Padding(
                  padding: const EdgeInsets.only(top: 8),
                  child: Text('Finds ${x['rows']} rows now: ${short(x['sql'] as String)}', style: small),
                ),
              for (final d in r['dangers'] as List)
                Padding(
                  padding: const EdgeInsets.only(top: 8),
                  child: Text('${d['why']}  ${short(d['sql'] as String)}', style: TextStyle(color: c.error)),
                ),
              const SizedBox(height: 12),
              if (_words case final words?) ...[
                TextField(
                  controller: words,
                  autofocus: true,
                  minLines: 1,
                  maxLines: 4,
                  decoration: const InputDecoration(
                    labelText: 'Why not, or what instead (the agent reads it)',
                    isDense: true,
                    border: OutlineInputBorder(),
                  ),
                ),
                const SizedBox(height: 12),
              ],
              Wrap(
                spacing: 8,
                runSpacing: 8,
                children: _words == null
                    ? [
                        FilledButton(onPressed: () => widget.agents.answer(id, true), child: const Text('Run it')),
                        OutlinedButton(
                          onPressed: () => setState(() => _words = TextEditingController()),
                          child: const Text('Refuse…'),
                        ),
                      ]
                    : [
                        FilledButton(
                          onPressed: () => widget.agents.answer(id, false, _words!.text),
                          child: const Text('Refuse'),
                        ),
                        TextButton(
                          onPressed: () => setState(() {
                            _words!.dispose();
                            _words = null;
                          }),
                          child: const Text('Back'),
                        ),
                      ],
              ),
            ] else ...[
              const SizedBox(height: 10),
              Text(switch (stage) {
                'running' => 'It is running.',
                'done' => 'You approved it and it was run.',
                'failed' => 'You approved it, but it failed:',
                'refused' => 'You refused it.',
                _ => 'The agent left before you decided: nothing was run.',
              }, style: TextStyle(color: stage == 'failed' ? c.error : c.primary)),
              if (stage == 'running') const Padding(padding: EdgeInsets.only(top: 8), child: LinearProgressIndicator()),
              if (outcome.trim().isNotEmpty)
                Padding(
                  padding: const EdgeInsets.only(top: 4),
                  child: SelectableText(outcome.trim(), maxLines: 6, style: small),
                ),
            ],
          ],
        ),
      ),
    );
  }
}

/// How an agent is told where the gate is.
class _Ways extends StatelessWidget {
  const _Ways(this.agents);
  final Agents agents;

  @override
  Widget build(BuildContext context) {
    final c = Theme.of(context).colorScheme;
    String claude(String key) =>
        'claude mcp add --scope user --transport http workbench ${agents.url} --header "Authorization: Bearer $key"';
    String others(String key) => const JsonEncoder.withIndent('  ').convert({
      'mcpServers': {
        'workbench': {
          'type': 'http',
          'url': agents.url,
          'headers': {'Authorization': 'Bearer $key'},
        },
      },
    });
    Widget way(String name, String Function(String) text) => Padding(
      padding: const EdgeInsets.only(bottom: 12),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Row(
            children: [
              Expanded(child: Text(name)),
              TextButton.icon(
                onPressed: () {
                  Clipboard.setData(ClipboardData(text: text(agents.token)));
                  say(context, 'Copied, with the key in it.');
                },
                icon: const Icon(Icons.copy, size: 16),
                label: const Text('Copy'),
              ),
            ],
          ),
          Container(
            padding: const EdgeInsets.all(10),
            decoration: BoxDecoration(color: c.surfaceContainerHighest, borderRadius: BorderRadius.circular(6)),
            child: Text(
              text('…'),
              style: const TextStyle(
                fontFamily: 'Menlo',
                fontFamilyFallback: ['monospace', 'Consolas'],
                fontSize: 12,
                height: 1.4,
              ),
            ),
          ),
        ],
      ),
    );
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        way('Claude Code, in a terminal', claude),
        way('Others: in their MCP settings', others),
        Wrap(
          crossAxisAlignment: WrapCrossAlignment.center,
          spacing: 8,
          children: [
            Text(
              'Whoever has the key gets in, from this computer only.',
              style: TextStyle(fontSize: 12, color: c.outline),
            ),
            TextButton(
              onPressed: () {
                agents.renew();
                say(context, 'Agents with the old key are out: connect them again.');
              },
              child: const Text('Make a new key'),
            ),
          ],
        ),
      ],
    );
  }
}

class _Deed extends StatelessWidget {
  const _Deed(this.d);
  final Map<String, dynamic> d;

  @override
  Widget build(BuildContext context) {
    final c = Theme.of(context).colorScheme;
    final ok = d['ok'] == true, sql = d['sql'] as String;
    return ListTile(
      dense: true,
      contentPadding: EdgeInsets.zero,
      leading: Icon(ok ? Icons.check : Icons.block, size: 16, color: ok ? c.outline : c.error),
      minLeadingWidth: 16,
      title: Text(sql.isEmpty ? d['tool'] as String : short(sql), maxLines: 2, overflow: TextOverflow.ellipsis),
      subtitle: Text(
        '${d['agent']} · ${d['name']} · ${d['outcome']} · ${duration(d['ago_ms'] as int)} ago',
        maxLines: 2,
        overflow: TextOverflow.ellipsis,
      ),
    );
  }
}
