// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

/// A server looked after: how loaded it is, who is connected and what they
/// run, who holds up whom, its roles and their rights, and lists of its own.
/// What a database cannot do is not offered.
library;

import 'dart:async';
import 'dart:io';
import 'dart:math';

import 'package:material_ui/material_ui.dart';

import 'core.dart';
import 'design.dart' show Json, SqlView;
import 'model.dart';
import 'roles.dart';
import 'status_bar.dart';
import 'words.dart';

/// A row of an answer, by the columns' names.
typedef Line = Map<String, String?>;

bool yes(String? s) => const {'true', 't', '1', '1.0'}.contains(s);

/// What is known of a server, asked for again and again over a session of
/// its own, so that a page at work is not waited for.
class Server extends ChangeNotifier {
  Server(this.app, this.w, {this.every = const Duration(seconds: 2)}) {
    _conn = Core.slow({'op': 'beside', 'conn': w.conn, 'temp': Directory.systemTemp.path}).then((id) {
      final conn = id as int;
      if (_gone) Core.disconnect(conn);
      return conn;
    });
    unawaited(_begin());
  }

  final AppState app;
  final Workspace w;
  final Duration every;
  late final Future<int> _conn;
  Timer? _timer;
  bool _gone = false, _asking = false;

  /// What can be asked and done; null: not connected yet.
  Json? admin;

  /// Why something is not known: by `load`, `sessions`, `all`.
  final errors = <String, String>{};

  /// What a measure was, the newest last: as it is, or by the second.
  final history = <String, List<double>>{};
  final totals = <String, double>{};
  DateTime? _at;
  List<Line>? sessions;

  bool can(String what) => admin?[what] == true;
  List<Json> get measures => [for (final m in (admin?['measures'] as List?) ?? const []) m as Json];
  List<Json> get lists => [for (final l in (admin?['lists'] as List?) ?? const []) l as Json];

  /// Those that wait for another, and those that hold them up without
  /// waiting themselves.
  List<Line> get waiting => [
    for (final s in sessions ?? const <Line>[])
      if (_holders(s).isNotEmpty) s,
  ];
  List<Line> get holding {
    final stuck = {for (final s in waiting) s['id']};
    final by = {for (final s in waiting) ..._holders(s)};
    return [
      for (final s in sessions ?? const <Line>[])
        if (by.contains(s['id']) && !stuck.contains(s['id'])) s,
    ];
  }

  Set<String> _holders(Line s) => {
    for (final h in (s['blocked_by'] ?? '').split(', '))
      if (h.isNotEmpty && h != '0') h,
  };

  Future<List<Line>> ask(Map<String, Object?> what) async {
    final a = await Core.slow({'op': 'ask', 'conn': await _conn, ...what}) as Json;
    final names = (a['columns'] as List).cast<String>();
    return [
      for (final r in a['rows'] as List) {for (final (i, v) in (r as List).indexed) names[i]: v as String?},
    ];
  }

  Future<({List<String> columns, List<List<String?>> rows})> table(String sql) async {
    final a = await Core.slow({'op': 'ask', 'conn': await _conn, 'sql': sql}) as Json;
    return (
      columns: (a['columns'] as List).cast<String>(),
      rows: [for (final r in a['rows'] as List) (r as List).cast<String?>()],
    );
  }

  /// `stop_session` or `end_session`; why it failed.
  Future<String?> onSession(String op, Line s) => _logged(() async {
    return await Core.slow({'op': op, 'conn': await _conn, 'session': s['id']}) as String;
  }, op == 'end_session' ? tr('End session {0}', [s['id']]) : tr('Stop the statement of session {0}', [s['id']]));

  Future<List<String>> script(Map<String, Object?> change) async =>
      (await Core.slow({'op': 'admin_script', 'conn': await _conn, 'change': change}) as List).cast<String>();

  Future<String?> change(Map<String, Object?> change, List<String> shown) => _logged(() async {
    await Core.slow({'op': 'admin_do', 'conn': await _conn, 'change': change});
    return null;
  }, shown.join(';\n'));

  Future<String?> _logged(Future<String?> Function() f, String sql) async {
    final from = DateTime.now();
    String? why;
    try {
      sql = await f() ?? sql;
    } on CoreError catch (e) {
      why = e.message;
    }
    app.record(
      LogEntry(
        at: from,
        connection: w.title,
        outcome: why == null ? 'done' : 'failed',
        sql: sql,
        message: why ?? '',
        ms: DateTime.now().difference(from).inMilliseconds,
      ),
    );
    unawaited(look());
    return why;
  }

  Future<void> _begin() async {
    try {
      final conn = await _conn;
      while (!_gone) {
        final c = Core.connection(conn);
        if (c['link'] == 'ready') break;
        if (c['link'] == 'lost') {
          throw CoreError((c['error'] as Json?)?['message'] as String? ?? tr('The connection is lost.'));
        }
        await Future<void>.delayed(const Duration(milliseconds: 30));
      }
      if (_gone) return;
      admin = await Core.slow({'op': 'admin', 'conn': conn}) as Json?;
      if (admin == null) throw CoreError(tr('This server cannot be looked after here.'));
    } on CoreError catch (e) {
      errors['all'] = e.message;
    }
    if (_gone) return;
    notifyListeners();
    if (admin == null) return;
    await look();
    if (!_gone) _timer = Timer.periodic(every, (_) => look());
  }

  /// Asks for the load and the sessions; not twice at a time.
  Future<void> look() async {
    if (_asking || _gone || admin == null) return;
    _asking = true;
    for (final (what, f) in [('load', _load), ('sessions', _sessions)]) {
      try {
        await f();
        errors.remove(what);
      } on CoreError catch (e) {
        errors[what] = e.message;
      }
      if (_gone) return;
    }
    _asking = false;
    notifyListeners();
  }

  Future<void> _load() async {
    final now = DateTime.now();
    final got = {
      for (final l in await ask({'sql': admin!['load']})) l['name']!.toLowerCase(): double.tryParse(l['value'] ?? ''),
    };
    final since = _at == null ? 0.0 : now.difference(_at!).inMilliseconds / 1000;
    for (final m in measures) {
      final key = m['key'] as String;
      final v = got[key];
      if (v == null) continue;
      final before = totals[key];
      totals[key] = v;
      if (m['grows'] == true) {
        if (before == null || since <= 0) continue;
        // Started anew, its counters are at zero again.
        _add(key, max(0, v - before) / since);
      } else {
        _add(key, v);
      }
    }
    _at = now;
  }

  void _add(String key, double v) {
    final h = history.putIfAbsent(key, () => []);
    h.add(v);
    if (h.length > 90) h.removeAt(0);
  }

  Future<void> _sessions() async => sessions = await ask({'sql': admin!['activity']});

  @override
  void dispose() {
    _gone = true;
    _timer?.cancel();
    unawaited(_conn.then(Core.disconnect, onError: (_) {}));
    super.dispose();
  }
}

class ServerPage extends StatefulWidget {
  const ServerPage(this.app, this.w, {super.key});
  final AppState app;
  final Workspace w;

  static Future<void> show(BuildContext context, AppState app, Workspace w) =>
      Navigator.of(context).push(MaterialPageRoute<void>(builder: (_) => ServerPage(app, w)));

  @override
  State<ServerPage> createState() => ServerPageState();
}

class ServerPageState extends State<ServerPage> {
  late final server = Server(widget.app, widget.w);

  /// The part in view; null: the first, in a narrow window their list.
  String? part;

  void go(String? to) => setState(() => part = to);

  @override
  void dispose() {
    server.dispose();
    super.dispose();
  }

  Widget _of(String part) => switch (part) {
    'Load' => LoadView(server, onSessions: () => go(word('Sessions'))),
    'Sessions' => SessionsView(server),
    'Users and roles' => RolesView(server),
    _ => ServerList(server, server.lists.firstWhere((l) => l['name'] == part), key: ValueKey(part)),
  };

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: server,
    builder: (context, _) {
      final narrow = MediaQuery.sizeOf(context).width < 700;
      final ready = server.admin != null;
      final chosen = part ?? (narrow ? null : word('Load'));
      final c = Theme.of(context).colorScheme;
      Widget entry(String name, IconData icon, {Widget? mark}) => ListTile(
        dense: true,
        selected: name == chosen,
        selectedTileColor: c.secondaryContainer,
        horizontalTitleGap: 10,
        leading: Icon(icon, size: 18),
        title: Text(tr(name == 'Load' ? 'Load§server' : name), style: const TextStyle(fontSize: 14)),
        trailing: mark,
        onTap: () => go(name),
      );
      final stuck = server.waiting.length;
      final tree = Material(
        type: MaterialType.transparency,
        child: ListView(
          padding: const EdgeInsets.symmetric(vertical: 8),
          children: [
            entry(word('Load'), Icons.monitor_heart_outlined),
            entry(
              word('Sessions'),
              Icons.people_outline,
              mark: stuck == 0 ? null : Badge(label: Text('$stuck'), backgroundColor: c.error),
            ),
            entry(word('Users and roles'), Icons.key_outlined),
            const Divider(),
            for (final l in server.lists) entry(l['name'] as String, Icons.table_rows_outlined),
          ],
        ),
      );
      final wrong = server.errors['all'];
      final body = !ready
          ? Center(
              child: wrong == null
                  ? const CircularProgressIndicator()
                  : Padding(padding: const EdgeInsets.all(24), child: SelectableText(wrong)),
            )
          : chosen == null
          ? tree
          : narrow
          ? _of(chosen)
          : Row(
              children: [
                SizedBox(width: 230, child: tree),
                const VerticalDivider(width: 1),
                Expanded(child: _of(chosen)),
              ],
            );
      return PopScope(
        canPop: !narrow || part == null,
        onPopInvokedWithResult: (gone, _) => gone ? null : go(null),
        child: Scaffold(
          appBar: AppBar(
            title: Text(
              narrow && chosen != null
                  ? tr(chosen == 'Load' ? 'Load§server' : chosen)
                  : tr('Server: {0}', [widget.w.title]),
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
            ),
          ),
          body: SafeArea(child: body),
        ),
      );
    },
  );
}

String _shown(double v, String unit) => switch (unit) {
  'bytes' => v < 1024 ? '${v.round()} B' : size(v.round()),
  'seconds' => duration((v * 1000).round()),
  _ => v != 0 && v < 10 && v != v.roundToDouble() ? v.toStringAsFixed(1) : count(v.round()),
};

/// The measures, each with what it was in the last minutes.
class LoadView extends StatelessWidget {
  const LoadView(this.server, {super.key, required this.onSessions});
  final Server server;
  final VoidCallback onSessions;

  @override
  Widget build(BuildContext context) {
    final c = Theme.of(context).colorScheme;
    return ListView(
      padding: const EdgeInsets.all(16),
      children: [
        if (server.errors['load'] case final e?) Wrong(e),
        if (server.waiting.isNotEmpty) ...[
          Holding(server),
          Align(
            alignment: Alignment.centerLeft,
            child: TextButton(onPressed: onSessions, child: Text(tr('See the sessions'))),
          ),
        ],
        LayoutBuilder(
          builder: (context, box) {
            // As many as fit, two at least.
            final n = max(2, (box.maxWidth + 12) ~/ 202);
            final width = min(240.0, ((box.maxWidth + 12) / n - 12).floorToDouble());
            return Wrap(
              spacing: 12,
              runSpacing: 12,
              children: [
                for (final m in server.measures)
                  if (server.totals.containsKey(m['key'])) _tile(context, m, width),
              ],
            );
          },
        ),
        const SizedBox(height: 20),
        Text(tr('Deadlocks'), style: Theme.of(context).textTheme.titleSmall),
        const SizedBox(height: 4),
        ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 720),
          child: Text(server.admin!['deadlocks'] as String, style: TextStyle(color: c.onSurfaceVariant)),
        ),
      ],
    );
  }

  Widget _tile(BuildContext context, Json m, double width) {
    final (theme, key) = (Theme.of(context), m['key'] as String);
    final (c, h) = (theme.colorScheme, server.history[key] ?? const <double>[]);
    final (grows, unit) = (m['grows'] == true, m['unit'] as String);
    final now = h.isEmpty ? null : h.last;
    // Of what seldom happens the number tells more than the pace.
    final rare = grows && m['alarming'] == true;
    final alarm = m['alarming'] == true && h.any((v) => v > 0);
    return Container(
      width: width,
      padding: const EdgeInsets.all(12),
      decoration: BoxDecoration(
        border: Border.all(color: alarm ? c.error : c.outlineVariant),
        borderRadius: BorderRadius.circular(10),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            children: [
              if (alarm) ...[Icon(Icons.warning_amber, size: 14, color: c.error), const SizedBox(width: 4)],
              Expanded(
                child: Text(
                  tr(m['label'] as String),
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: theme.textTheme.labelMedium?.copyWith(color: c.onSurfaceVariant),
                ),
              ),
            ],
          ),
          const SizedBox(height: 4),
          Text(
            now == null
                ? '…'
                : rare
                ? _shown(server.totals[key]!, unit)
                : '${_shown(now, unit)}${grows ? ' /s' : ''}',
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
            style: theme.textTheme.titleLarge,
          ),
          Text(
            rare ? tr('in all') : (grows ? tr('{0} in all', [_shown(server.totals[key]!, unit)]) : ''),
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
            style: theme.textTheme.labelSmall?.copyWith(color: c.onSurfaceVariant),
          ),
          const SizedBox(height: 6),
          ExcludeSemantics(
            child: SizedBox(
              height: 32,
              width: double.infinity,
              child: CustomPaint(painter: _Line(List.of(h), alarm ? c.error : c.primary)),
            ),
          ),
        ],
      ),
    );
  }
}

class _Line extends CustomPainter {
  _Line(this.values, this.color);
  final List<double> values;
  final Color color;

  @override
  void paint(Canvas canvas, Size size) {
    if (values.length < 2) return;
    final top = values.reduce(max);
    final step = size.width / 89;
    final from = size.width - (values.length - 1) * step;
    Offset at(int i) => Offset(from + i * step, size.height - 1 - (top <= 0 ? 0 : values[i] / top) * (size.height - 3));
    final line = Path()..moveTo(at(0).dx, at(0).dy);
    for (var i = 1; i < values.length; i++) {
      line.lineTo(at(i).dx, at(i).dy);
    }
    final under = Path.from(line)
      ..lineTo(size.width, size.height)
      ..lineTo(from, size.height)
      ..close();
    canvas
      ..drawPath(under, Paint()..color = color.withValues(alpha: 0.12))
      ..drawPath(
        line,
        Paint()
          ..color = color
          ..style = PaintingStyle.stroke
          ..strokeWidth = 1.5,
      );
  }

  @override
  bool shouldRepaint(_Line old) => true;
}

/// Why something could not be asked.
class Wrong extends StatelessWidget {
  const Wrong(this.why, {super.key});
  final String why;

  @override
  Widget build(BuildContext context) {
    final c = Theme.of(context).colorScheme;
    return Container(
      margin: const EdgeInsets.only(bottom: 12),
      padding: const EdgeInsets.all(12),
      decoration: BoxDecoration(color: c.errorContainer, borderRadius: BorderRadius.circular(8)),
      child: SelectableText(why, style: TextStyle(color: c.onErrorContainer)),
    );
  }
}

String _who(Line s) => [s['user_name'], s['app']].where((x) => x != null && x.isNotEmpty).join(' · ');

int _ms(String? seconds) => ((double.tryParse(seconds ?? '') ?? 0) * 1000).round().clamp(0, 1 << 52);

/// Those that others wait for, and the way out.
class Holding extends StatelessWidget {
  const Holding(this.server, {super.key});
  final Server server;

  @override
  Widget build(BuildContext context) {
    final (c, n) = (Theme.of(context).colorScheme, server.waiting.length);
    return Container(
      margin: const EdgeInsets.only(bottom: 12),
      padding: const EdgeInsets.all(12),
      decoration: BoxDecoration(color: c.errorContainer, borderRadius: BorderRadius.circular(8)),
      child: DefaultTextStyle.merge(
        style: TextStyle(color: c.onErrorContainer),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text(
              n == 1 ? tr('One session waits for a lock.') : tr('{0} sessions wait for a lock.', [n]),
              style: const TextStyle(fontWeight: FontWeight.w600),
            ),
            for (final s in server.holding) ...[
              const SizedBox(height: 6),
              Text(
                tr('Held by session {0}, {1}: {2}{3}.', [
                  s['id'],
                  _who(s),
                  s['state'] ?? '',
                  s['txn_seconds'] == null
                      ? ''
                      : tr(', its transaction open for {0}', [duration(_ms(s['txn_seconds']))]),
                ]),
              ),
              if (server.can('end') && !yes(s['own']))
                Padding(
                  padding: const EdgeInsets.only(top: 6),
                  child: FilledButton(
                    style: FilledButton.styleFrom(backgroundColor: c.error, foregroundColor: c.onError),
                    onPressed: () => endSession(context, server, s),
                    child: Text(tr('End session {0}', [s['id']])),
                  ),
                ),
            ],
          ],
        ),
      ),
    );
  }
}

Future<void> endSession(BuildContext context, Server server, Line s) async {
  final sure = await showDialog<bool>(
    context: context,
    builder: (context) => AlertDialog(
      scrollable: true,
      title: Text(tr('End session {0}?', [s['id']])),
      content: Text(
        tr('{0}{1}\n\nWhat it runs is stopped, and its transaction undone: what it has not committed is lost.', [
          _who(s),
          (s['client'] ?? '').isEmpty ? '' : tr(', from {0}', [s['client']]),
        ]),
      ),
      actions: [
        TextButton(onPressed: () => Navigator.pop(context, false), child: Text(tr('Leave it'))),
        FilledButton(
          style: FilledButton.styleFrom(
            backgroundColor: Theme.of(context).colorScheme.error,
            foregroundColor: Theme.of(context).colorScheme.onError,
          ),
          onPressed: () => Navigator.pop(context, true),
          child: Text(tr('End it')),
        ),
      ],
    ),
  );
  if (sure != true) return;
  final why = await server.onSession('end_session', s);
  if (context.mounted) say(context, why ?? tr('Session {0} is ended.', [s['id']]));
}

/// Who is connected, and what each runs.
class SessionsView extends StatefulWidget {
  const SessionsView(this.server, {super.key});
  final Server server;

  @override
  State<SessionsView> createState() => _SessionsViewState();
}

class _SessionsViewState extends State<SessionsView> {
  final _open = <String?>{};
  bool _working = false;

  static bool _idle(Line s) {
    final state = (s['state'] ?? '').toLowerCase();
    return state.startsWith('idle') || const {'sleep', 'sleeping', 'inactive'}.contains(state);
  }

  @override
  Widget build(BuildContext context) {
    final server = widget.server;
    final all = server.sessions ?? const <Line>[];
    final shown = [
      for (final s in all)
        if (!_working || !_idle(s) || s['txn_seconds'] != null) s,
    ];
    final tells = server.can('statements');
    return ListView.builder(
      padding: const EdgeInsets.symmetric(vertical: 12),
      itemCount: shown.length + 1,
      itemBuilder: (context, i) => i > 0
          ? _session(context, shown[i - 1])
          : Padding(
              padding: const EdgeInsets.fromLTRB(16, 0, 16, 8),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  if (server.errors['sessions'] case final e?) Wrong(e),
                  if (server.waiting.isNotEmpty) Holding(server),
                  Wrap(
                    spacing: 12,
                    crossAxisAlignment: WrapCrossAlignment.center,
                    children: [
                      Text(tr('{0} connected', [all.length])),
                      if (tells)
                        FilterChip(
                          label: Text(tr('Only those at work')),
                          selected: _working,
                          onSelected: (v) => setState(() => _working = v),
                        ),
                    ],
                  ),
                  if (!tells)
                    Padding(
                      padding: const EdgeInsets.only(top: 6),
                      child: Text(
                        tr('This server does not tell what each session runs, and cannot end one for another.'),
                        style: TextStyle(color: Theme.of(context).colorScheme.onSurfaceVariant),
                      ),
                    ),
                ],
              ),
            ),
    );
  }

  Widget _session(BuildContext context, Line s) {
    final (server, theme) = (widget.server, Theme.of(context));
    final (c, id, sql) = (theme.colorScheme, s['id'], (s['statement'] ?? '').trim());
    final (own, idle, stuck) = (yes(s['own']), _idle(s), server.waiting.contains(s));
    final open = _open.contains(id);
    final facts = [
      if ((s['state'] ?? '').isNotEmpty) tr('{0} for {1}', [s['state'], duration(_ms(s['seconds']))]),
      if ((s['state'] ?? '').isEmpty && s['seconds'] != null) tr('connected for {0}', [duration(_ms(s['seconds']))]),
      if (s['txn_seconds'] != null) tr('transaction open for {0}', [duration(_ms(s['txn_seconds']))]),
      if (stuck)
        tr('waits for session {0}', [s['blocked_by']])
      else if ((s['waits_for'] ?? '').isNotEmpty)
        s['waits_for']!,
      if ((s['client'] ?? '').isNotEmpty) s['client']!,
      if ((s['database_name'] ?? '').isNotEmpty) s['database_name']!,
    ];
    return Column(
      key: ValueKey(id),
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        ListTile(
          dense: true,
          onTap: sql.isEmpty ? null : () => setState(() => open ? _open.remove(id) : _open.add(id)),
          leading: Icon(
            stuck ? Icons.hourglass_bottom : (idle ? Icons.circle_outlined : Icons.circle),
            size: 14,
            color: stuck ? c.error : (idle ? c.outline : c.primary),
          ),
          title: Text(
            '$id  ${_who(s)}${own ? tr('  (this page)') : ''}',
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
            style: const TextStyle(fontSize: 14, fontWeight: FontWeight.w500),
          ),
          subtitle: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text(facts.join(' · '), style: TextStyle(color: stuck ? c.error : null)),
              if (sql.isNotEmpty && !open)
                Text(
                  sql.replaceAll(RegExp(r'\s+'), ' '),
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: const TextStyle(
                    fontFamily: 'monospace',
                    fontFamilyFallback: ['Menlo', 'Consolas'],
                    fontSize: 12,
                  ),
                ),
            ],
          ),
          trailing: own
              ? null
              : Row(
                  mainAxisSize: MainAxisSize.min,
                  children: [
                    if (server.can('cancel') && !idle)
                      IconButton(
                        tooltip: tr('Stop its statement'),
                        icon: const Icon(Icons.stop_circle_outlined, size: 20),
                        onPressed: () async {
                          final why = await server.onSession('stop_session', s);
                          if (context.mounted) say(context, why ?? tr('Session {0} was told to stop.', [id]));
                        },
                      ),
                    if (server.can('end'))
                      IconButton(
                        tooltip: tr('End the session'),
                        icon: const Icon(Icons.power_settings_new, size: 20),
                        onPressed: () => endSession(context, server, s),
                      ),
                  ],
                ),
        ),
        if (open) Padding(padding: const EdgeInsets.fromLTRB(44, 0, 16, 8), child: SqlView(server.w.conn, sql)),
        const Divider(height: 1),
      ],
    );
  }
}

/// A list of the server's own: a small table, sorted by a head tapped.
class ServerList extends StatefulWidget {
  const ServerList(this.server, this.list, {super.key});
  final Server server;
  final Json list;

  @override
  State<ServerList> createState() => _ServerListState();
}

class _ServerListState extends State<ServerList> {
  ({List<String> columns, List<List<String?>> rows})? _got;
  String? _error;
  int? _by;
  bool _down = false;
  final _across = ScrollController();

  @override
  void initState() {
    super.initState();
    unawaited(_read());
  }

  @override
  void dispose() {
    _across.dispose();
    super.dispose();
  }

  Future<void> _read() async {
    try {
      final got = await widget.server.table(widget.list['sql'] as String);
      if (mounted) {
        setState(() {
          _got = got;
          _error = null;
          _by = null;
        });
      }
    } on CoreError catch (e) {
      if (mounted) setState(() => _error = e.message);
    }
  }

  void _sort(int column) => setState(() {
    _down = _by == column && !_down;
    _by = column;
    final rows = _got!.rows;
    rows.sort((a, b) {
      final (x, y) = (a[column], b[column]);
      if (x == null || y == null) return x == y ? 0 : (x == null ? 1 : -1);
      final (m, n) = (double.tryParse(x), double.tryParse(y));
      final r = m != null && n != null ? m.compareTo(n) : x.compareTo(y);
      return _down ? -r : r;
    });
  });

  void _whole(String column, String value) => showDialog<void>(
    context: context,
    builder: (context) => AlertDialog(
      scrollable: true,
      title: Text(column),
      content: SelectableText(value),
      actions: [FilledButton(onPressed: () => Navigator.pop(context), child: Text(tr('Close')))],
    ),
  );

  @override
  Widget build(BuildContext context) {
    final (theme, got) = (Theme.of(context), _got);
    final c = theme.colorScheme;
    final scale = MediaQuery.textScalerOf(context).scale(1);
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Padding(
          padding: const EdgeInsets.fromLTRB(16, 12, 8, 4),
          child: Row(
            children: [
              Expanded(
                child: Text(
                  tr(widget.list['about'] as String),
                  maxLines: 3,
                  overflow: TextOverflow.ellipsis,
                  style: TextStyle(color: c.onSurfaceVariant),
                ),
              ),
              IconButton(tooltip: tr('Read it again'), icon: const Icon(Icons.refresh, size: 20), onPressed: _read),
              IconButton(
                tooltip: tr('Open it as a result, to export it'),
                icon: const Icon(Icons.open_in_new, size: 20),
                onPressed: widget.server.w.running
                    ? null
                    : () {
                        Navigator.pop(context);
                        widget.server.w.execute(widget.list['sql'] as String);
                      },
              ),
            ],
          ),
        ),
        if (_error != null) Padding(padding: const EdgeInsets.all(16), child: Wrong(_error!)),
        Expanded(
          child: got == null
              ? (_error == null ? const Center(child: CircularProgressIndicator()) : const SizedBox())
              : got.rows.isEmpty
              ? Center(
                  child: Text(tr('There are none.'), style: TextStyle(color: c.onSurfaceVariant)),
                )
              : _table(c, got, scale),
        ),
      ],
    );
  }

  Widget _table(ColorScheme c, ({List<String> columns, List<List<String?>> rows}) got, double scale) {
    final widths = [
      for (final (i, n) in got.columns.indexed)
        scale *
            (24 +
                7.4 *
                    got.rows
                        .take(60)
                        .fold(n.length + 2, (w, r) => max(w, min(46, (r[i] ?? '').split('\n').first.length)))),
    ];
    final all = widths.fold(0.0, (a, b) => a + b);
    final numbers = [
      for (var i = 0; i < widths.length; i++)
        got.rows.take(60).every((r) => r[i] == null || double.tryParse(r[i]!) != null) &&
            got.rows.take(60).any((r) => r[i] != null),
    ];
    Widget cell(int i, Widget child) => SizedBox(
      width: widths[i],
      child: Padding(
        padding: const EdgeInsets.symmetric(horizontal: 8),
        child: Align(alignment: numbers[i] ? Alignment.centerRight : Alignment.centerLeft, child: child),
      ),
    );
    return Scrollbar(
      controller: _across,
      child: SingleChildScrollView(
        controller: _across,
        scrollDirection: Axis.horizontal,
        child: SizedBox(
          width: all,
          child: Column(
            children: [
              SizedBox(
                height: 32 * scale,
                child: Row(
                  children: [
                    for (final (i, n) in got.columns.indexed)
                      InkWell(
                        onTap: () => _sort(i),
                        child: cell(
                          i,
                          Text(
                            '$n${_by == i ? (_down ? ' ↓' : ' ↑') : ''}',
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                            style: const TextStyle(fontSize: 13, fontWeight: FontWeight.w600),
                          ),
                        ),
                      ),
                  ],
                ),
              ),
              const Divider(height: 1),
              Expanded(
                child: ListView.builder(
                  itemExtent: 28 * scale,
                  itemCount: got.rows.length,
                  itemBuilder: (context, r) => ColoredBox(
                    color: r.isOdd ? c.surfaceContainerLow : c.surface,
                    child: Row(
                      children: [
                        for (var i = 0; i < widths.length; i++)
                          GestureDetector(
                            behavior: HitTestBehavior.opaque,
                            onDoubleTap: got.rows[r][i] == null ? null : () => _whole(got.columns[i], got.rows[r][i]!),
                            child: cell(
                              i,
                              Text(
                                got.rows[r][i]?.replaceAll(RegExp(r'\s+'), ' ') ?? 'NULL',
                                maxLines: 1,
                                overflow: TextOverflow.ellipsis,
                                style: TextStyle(fontSize: 13, color: got.rows[r][i] == null ? c.outline : null),
                              ),
                            ),
                          ),
                      ],
                    ),
                  ),
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}
