// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

/// A network to try things on: nucleus servers of its own on this machine,
/// broken on purpose while they are at work, and what came of it.
library;

import 'dart:async';
import 'dart:io';

import 'package:file_selector/file_selector.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import 'core.dart';
import 'design.dart' show Json;
import 'model.dart';
import 'status_bar.dart' show size;
import 'ui.dart';
import 'words.dart';

/// Phones start no servers.
final bool canSimulate = Platform.isMacOS || Platform.isLinux || Platform.isWindows;

const faults = ['stopped', 'paused', 'cut', 'slowed'];

String faultName(String f) => switch (f) {
  'stopped' => tr('Stopped'),
  'paused' => tr('Paused'),
  'cut' => tr('Cut off'),
  _ => tr('Slowed down'),
};

String kindName(String kind) => switch (kind) {
  'cluster' => tr('A cluster'),
  'copies' => tr('One server and its copies'),
  _ => tr('Servers by themselves'),
};

/// The core calls them `server 1`, `server 2`….
String serverName(String core) => tr('Server {0}', [core.split(' ').last]);

/// The one simulated network of the app: kept beyond the page that shows it.
class Simulation extends ChangeNotifier {
  /// null: there is none.
  Json? state;

  /// The server program, or what is to be fetched to have it.
  Json? program;

  /// Begun or tried now.
  Job? starting, trying;

  /// Of the package being fetched, how much has come: 0 to 1.
  double? coming;
  Json? report;
  String? error;
  bool _gone = false;
  HttpClient? _http;

  List<Json> get members => (state?['members'] as List? ?? const []).cast();
  bool get busy => starting != null || coming != null;

  /// What a member is connected to with.
  Map<String, Object?> target(Json member) => {
    'driver': 'nucleus',
    'host': '127.0.0.1',
    'port': member['port'],
    'user': state!['user'],
    'password': state!['password'],
    'database': 'nucleus',
    // For the pages: it is gone at the next start.
    'simulated': true,
  };

  @override
  void dispose() {
    _gone = true;
    _http?.close(force: true);
    super.dispose();
  }

  void _told() {
    if (!_gone) notifyListeners();
  }

  /// Removes what an app that was killed has left.
  Future<void> sweep() async {
    if (!canSimulate) return;
    try {
      await Core.slow({'op': 'simulate_sweep'});
    } on CoreError {
      // The next start tries again.
    }
  }

  Future<void> look() async {
    final had = '$state';
    try {
      state = await Core.slow({'op': 'simulate_state'}) as Json?;
    } on CoreError {
      return;
    }
    if ('$state' != had) _told();
  }

  Future<void> find() async {
    try {
      final chosen = await Core.slow({'op': 'setting', 'name': 'simulate_program'});
      program = await Core.slow({'op': 'simulate_program', 'chosen': chosen}) as Json;
    } on CoreError catch (e) {
      error = e.message;
    }
    _told();
  }

  /// The user's own nucleus.
  Future<void> choose(String path) async {
    error = null;
    try {
      await Core.slow({'op': 'simulate_release', 'path': path});
      await Core.slow({'op': 'set_setting', 'name': 'simulate_program', 'value': path});
    } on CoreError catch (e) {
      error = e.message;
    }
    await find();
  }

  /// Fetches the server; what comes is used only if it is the one this
  /// version of the workbench knows.
  Future<bool> fetch() async {
    final p = program?['package'] as Json?;
    if (p == null || coming != null) return false;
    error = null;
    coming = 0;
    _told();
    final total = p['size'] as int, file = 'v${program!['version']}/${p['name']}';
    final http = _http = HttpClient()
      ..userAgent = 'nucleus-workbench'
      ..connectionTimeout = const Duration(seconds: 15);
    final dir = await Directory.systemTemp.createTemp('workbench-server');
    try {
      Future<HttpClientResponse> ask(String url) async {
        final r = await (await http.getUrl(Uri.parse(url))).close().timeout(const Duration(seconds: 30));
        if (r.statusCode == 200) return r;
        r.drain<void>().ignore();
        throw CoreError(tr('The server answered {0}.', [r.statusCode]));
      }

      final answer = await ask('https://download.nucleusdb.org/releases/$file').onError(
        (_, _) => ask('https://github.com/davidsarosi92/nucleus/releases/download/$file'),
        test: (_) => _http != null,
      );
      final to = File('${dir.path}/${p['name']}'), out = to.openWrite();
      var done = 0, shown = DateTime.now();
      try {
        await out.addStream(
          answer.timeout(const Duration(minutes: 1)).map((part) {
            done += part.length;
            if (done > total) throw CoreError(tr('The answer is not as expected.'));
            coming = done / total;
            if (DateTime.now().difference(shown).inMilliseconds > 100) {
              shown = DateTime.now();
              _told();
            }
            return part;
          }),
        );
      } finally {
        await out.close();
      }
      await Core.slow({'op': 'simulate_install', 'path': to.path});
      await find();
      return program?['path'] != null;
    } catch (e) {
      // Stopped by the user: nothing to tell.
      if (_http != null) {
        error = switch (e) {
          CoreError() => e.message,
          SocketException() ||
          TimeoutException() ||
          HandshakeException() ||
          HttpException() => tr('The download server cannot be reached.'),
          _ => '$e',
        };
      }
      return false;
    } finally {
      http.close(force: true);
      _http = null;
      coming = null;
      _told();
      dir.delete(recursive: true).ignore();
    }
  }

  Future<void> start(String kind, int servers) async {
    if (busy || state != null) return;
    if (program?['path'] == null && !await fetch()) return;
    final job = starting = Job(tr('Simulated network'));
    error = report = null;
    _told();
    try {
      state = await Core.slow({
        'op': 'simulate_start',
        'program': program!['path'],
        'kind': kind,
        'servers': servers,
        'job': job.id,
      }) as Json;
    } on CoreError catch (e) {
      if (!job.stopping) error = e.message;
    } finally {
      starting = null;
      _told();
    }
  }

  void stop() {
    if (starting ?? trying case final j?) {
      j.stopping = true;
      Core.stopJob(j.id);
    }
    final http = _http;
    _http = null;
    http?.close(force: true);
    _told();
  }

  /// [what]: one of [faults]; null: it is put right.
  Future<void> fault(int server, String? what) async {
    error = null;
    try {
      state = await Core.slow({'op': 'simulate_fault', 'server': server, 'fault': what}) as Json;
    } on CoreError catch (e) {
      error = e.message;
    }
    _told();
  }

  /// Has money moved between accounts while [what] is done to the servers,
  /// each for [seconds]; nothing: until it is stopped.
  Future<void> tryOut(List<String> what, int seconds) async {
    if (trying != null || state == null) return;
    final job = trying = Job(tr('Trial'));
    error = report = null;
    _told();
    try {
      report =
          await Core.slow({'op': 'simulate_trial', 'faults': what, 'each_ms': seconds * 1000, 'job': job.id}) as Json;
    } on CoreError catch (e) {
      error = e.message;
    } finally {
      trying = null;
      await look();
      _told();
    }
  }

  /// Ends its servers, and removes all that was in them.
  Future<void> end() async {
    if (state == null) return;
    if (trying != null) stop();
    await Core.slow({'op': 'simulate_stop'});
    state = report = error = null;
    _told();
  }
}

String _seconds(num ms) => tr('{0} s', [(ms / 1000).toStringAsFixed(1)]);

/// What a trial came to, in a sentence.
String verdict(Json r) {
  final wrong = (r['wrong'] as List).length, lost = r['lost'] as int;
  if (lost > 0) return tr('Transfers that were answered as done and are gone: {0}.', [lost]);
  if (wrong > 0 || r['adds_up'] != true) return tr('The accounts do not add up.');
  if ((r['behind'] as List).isNotEmpty) return tr('Nothing was lost, but not every server has all of it yet.');
  return tr('Nothing was lost, and the total was right all along.');
}

/// As text, to be kept elsewhere.
String reportText(Json r) => [
  '${kindName(r['kind'] as String)} · ${r['servers']} · nucleus ${r['release']}',
  verdict(r),
  for (final (what, n) in reportFacts(r)) '$what: $n',
  for (final f in (r['faults'] as List).cast<Json>()) feltText(f),
].join('\n');

List<(String, String)> reportFacts(Json r) => [
  (tr('Lasted'), _seconds(r['ms'] as int)),
  (tr('Transfers done'), '${r['done']}'),
  (tr('Refused, and told so'), '${r['refused']}'),
  (tr('Outcome not told'), tr('{0}, of them done: {1}', [r['unknown'], r['unknown_done']])),
  (tr('Total looked at'), tr('{0} times, wrong: {1}', [r['reads'], (r['wrong'] as List).length])),
  (tr('Longest without a write'), _seconds(r['stood_ms'] as int)),
  if ((r['behind'] as List).cast<String>() case final b when b.isNotEmpty)
    (tr('Not caught up'), b.map(serverName).join(', ')),
];

String feltText(Json f) => tr('{0}: {1} for {2}, writes stood still for {3}', [
  serverName(f['server'] as String),
  faultName(f['what'] as String).toLowerCase(),
  _seconds(f['for_ms'] as int),
  _seconds(f['stood_ms'] as int),
]);

class SimulatePage extends StatefulWidget {
  const SimulatePage(this.app, {super.key});
  final AppState app;

  static Future<void> show(BuildContext context, AppState app) =>
      Navigator.of(context).push(MaterialPageRoute<void>(builder: (_) => SimulatePage(app)));

  @override
  State<SimulatePage> createState() => _SimulatePageState();
}

class _SimulatePageState extends State<SimulatePage> {
  Simulation get sim => widget.app.simulation;
  String _kind = 'cluster';
  int _servers = 3, _each = 10;
  final _what = {...faults};
  Timer? _timer;
  int _ticks = 0;

  @override
  void initState() {
    super.initState();
    sim.addListener(_changed);
    unawaited(sim.find());
    unawaited(sim.look());
    _timer = Timer.periodic(const Duration(milliseconds: 250), (_) {
      if (sim.busy || sim.trying != null) setState(() {});
      // One may end by itself.
      if (++_ticks % 8 == 0 && sim.state != null) unawaited(sim.look());
    });
  }

  @override
  void dispose() {
    _timer?.cancel();
    sim.removeListener(_changed);
    super.dispose();
  }

  void _changed() {
    if (mounted) setState(() {});
  }

  Future<void> _end() async {
    final yes = await showDialog<bool>(
      context: context,
      builder: (context) => AlertDialog(
        scrollable: true,
        title: Text(tr('End the simulated network?')),
        content: Text(tr('Its servers are ended and all that is in them is removed. Pages open in them lose them.')),
        actions: [cancelButton(context), MainButton(tr('End it'), () => Navigator.pop(context, true), loses: true)],
      ),
    );
    if (yes == true) await sim.end();
  }

  Future<void> _choose() async {
    final f = await openFile();
    if (f != null) await sim.choose(f.path);
  }

  @override
  Widget build(BuildContext context) {
    final on = sim.state != null, path = sim.program?['path'];
    final may = path != null || sim.program?['package'] != null;
    return Scaffold(
      appBar: AppBar(title: Text(tr('Simulated network'), overflow: TextOverflow.ellipsis)),
      bottomNavigationBar: PageBar(
        children: [
          if (sim.busy)
            OtherButton(tr('Stop'), sim.stop)
          else if (on)
            OtherButton(tr('End it…'), sim.trying == null ? _end : null, loses: true),
          if (on)
            closeButton(context)
          else
            MainButton(
              path == null && may ? tr('Download and start') : tr('Start'),
              sim.busy || !may ? null : () => sim.start(_kind, _servers),
            ),
        ],
      ),
      body: SafeArea(
        child: Align(
          alignment: Alignment.topCenter,
          child: ConstrainedBox(
            constraints: const BoxConstraints(maxWidth: 680),
            child: ListView(
              padding: const EdgeInsets.fromLTRB(20, 20, 20, 40),
              children: [if (sim.error case final why?) Wrong(why), ...on ? _running() : _before()],
            ),
          ),
        ),
      ),
    );
  }

  Widget _heading(String text) => Padding(
    padding: const EdgeInsets.only(top: 22, bottom: 6),
    child: Text(text, style: Theme.of(context).textTheme.titleSmall),
  );

  List<Widget> _before() {
    final p = sim.program, job = sim.starting, at = job == null ? null : Core.progress(job.id);
    final least = _kind == 'apart' ? 2 : 3;
    return [
      Text(
        tr(
          'Real nucleus servers, started on this machine to be tried and broken. They have folders of their own, are reached from this machine only, and are removed when they are ended or the workbench is.',
        ),
      ),
      _heading(tr('What they are to each other')),
      RadioGroup<String>(
        groupValue: _kind,
        onChanged: (v) => setState(() {
          _kind = v!;
          if (_kind != 'apart' && _servers < 3) _servers = 3;
        }),
        child: Column(
          children: [
            for (final (kind, about) in [
              ('cluster', tr('One database over all of them: any is written and read.')),
              ('copies', tr('One is written, the others follow it. When it is lost, one of them takes over.')),
              ('apart', tr('Each has small tables of its own, to be linked and joined.')),
            ])
              RadioListTile<String>(
                contentPadding: EdgeInsets.zero,
                value: kind,
                enabled: !sim.busy,
                title: Text(kindName(kind)),
                subtitle: Text(about),
              ),
          ],
        ),
      ),
      _heading(tr('How many servers')),
      Wrap(
        spacing: 8,
        runSpacing: 8,
        children: [
          for (var n = least; n <= 7; n++)
            ChoiceChip(
              label: Text('$n'),
              selected: _servers == n,
              onSelected: sim.busy ? null : (_) => setState(() => _servers = n),
            ),
        ],
      ),
      _heading(tr('The server program')),
      if (p == null)
        const SizedBox.shrink()
      else if (p['path'] case final String path)
        Text('nucleus ${p['version']} · $path')
      else if (p['package'] case final Json package)
        Text(
          tr(
            'None was found here. nucleus {0} ({1}) is downloaded from download.nucleusdb.org, checked, and kept for the next time.',
            [p['version'], size(package['size'] as int)],
          ),
        )
      else
        Text(tr('None was found here, and there is none to download for this system.')),
      Align(
        alignment: Alignment.centerLeft,
        child: TextButton(onPressed: sim.busy ? null : _choose, child: Text(tr('Choose another…'))),
      ),
      if (sim.busy) ...[
        const SizedBox(height: 14),
        LinearProgressIndicator(value: sim.coming ?? (at == null || at.$2 == 0 ? null : at.$1 / at.$2)),
        const SizedBox(height: 6),
        Text(
          sim.coming != null
              ? tr('The server is being downloaded')
              : tr('{0} of {1} servers answer', [at?.$1 ?? 0, at?.$2 ?? _servers]),
          style: const TextStyle(fontSize: 12.5),
        ),
      ],
    ];
  }

  List<Widget> _running() {
    final s = sim.state!, c = Theme.of(context).colorScheme, kind = s['kind'] as String;
    final trying = sim.trying, at = trying == null ? null : Core.progress(trying.id);
    // By itself it makes its faults; by hand is for when it does not.
    final byHand = trying == null || (at?.$2 ?? 0) == 0;
    return [
      Text(
        '${kindName(kind)} · nucleus ${s['release']} · ${tr('{0} on the disk', [size(s['bytes'] as int)])}',
        style: Theme.of(context).textTheme.titleMedium,
      ),
      Hint(tr('The servers stand in the network’s graph and list too, marked as simulated.')),
      for (final (i, m) in sim.members.indexed)
        ListTile(
          contentPadding: EdgeInsets.zero,
          leading: Icon(
            m['ended'] != null
                ? Icons.error_outline
                : m['fault'] != null
                ? Icons.warning_amber
                : Icons.check_circle_outline,
            color: m['ended'] != null
                ? c.error
                : m['fault'] != null
                ? c.tertiary
                : c.primary,
          ),
          title: Text(serverName(m['name'] as String)),
          subtitle: Text(
            [
              '127.0.0.1:${m['port']}',
              if (m['fault'] case final String f)
                faultName(f)
              else if (m['ended'] != null)
                tr('Ended by itself')
              else
                tr('At work'),
            ].join(' · '),
          ),
          trailing: m['fault'] != null || m['ended'] != null
              ? OutlinedButton(onPressed: byHand ? () => sim.fault(i, null) : null, child: Text(tr('Put right')))
              : PopupMenuButton<String>(
                  tooltip: tr('Break it'),
                  enabled: byHand,
                  icon: const Icon(Icons.bolt),
                  onSelected: (f) => sim.fault(i, f),
                  itemBuilder: (_) => [
                    PopupMenuItem(value: 'stopped', child: Text(tr('Stop it, as by a power cut'))),
                    PopupMenuItem(value: 'paused', child: Text(tr('Pause it'))),
                    PopupMenuItem(value: 'cut', child: Text(tr('Cut it off the network'))),
                    PopupMenuItem(value: 'slowed', child: Text(tr('Slow it down'))),
                  ],
                ),
          onTap: m['ended'] == null ? null : () => showTold(context, serverName('${m['name']}'), '${m['ended']}'),
        ),
      if (kind == 'cluster')
        Hint(tr('A node that is cut off hears nobody, but what it says still goes out: a cut one way only.')),
      if (kind != 'apart') ..._trial(at),
    ];
  }

  List<Widget> _trial((int, int, String)? at) {
    final trying = sim.trying != null, copies = sim.state!['kind'] == 'copies';
    return [
      _heading(tr('Try it')),
      Text(
        tr(
          'Money is moved between 100 accounts all along, and the total read: it may never change. Meanwhile these are done to the servers, one after another:',
        ),
      ),
      const SizedBox(height: 8),
      Wrap(
        spacing: 8,
        runSpacing: 8,
        children: [
          for (final f in faults)
            FilterChip(
              label: Text(faultName(f)),
              selected: _what.contains(f),
              onSelected: trying ? null : (on) => setState(() => on ? _what.add(f) : _what.remove(f)),
            ),
        ],
      ),
      const SizedBox(height: 10),
      Wrap(
        spacing: 8,
        runSpacing: 8,
        crossAxisAlignment: WrapCrossAlignment.center,
        children: [
          Text(tr('Each for')),
          for (final n in const [5, 10, 20])
            ChoiceChip(
              label: Text(tr('{0} s', [n])),
              selected: _each == n,
              onSelected: trying || _what.isEmpty ? null : (_) => setState(() => _each = n),
            ),
        ],
      ),
      if (_what.isEmpty) Hint(tr('Nothing is done by itself: break the servers above by hand, then stop the trial.')),
      if (copies)
        Hint(
          tr(
            'Copies follow a moment later: what the lost server had not handed on yet is lost with it. nucleus’s --sync-replicas has it wait for them.',
          ),
        ),
      const SizedBox(height: 12),
      if (trying) ...[
        LinearProgressIndicator(value: at == null || at.$2 == 0 ? null : (at.$1 / at.$2).clamp(0, 1)),
        const SizedBox(height: 8),
      ],
      Align(
        alignment: Alignment.centerLeft,
        child: trying
            ? OutlinedButton(onPressed: sim.trying!.stopping ? null : sim.stop, child: Text(tr('Stop the trial')))
            : FilledButton.tonal(
                onPressed: () => sim.tryOut([
                  for (final f in faults)
                    if (_what.contains(f)) f,
                ], _each),
                child: Text(tr('Start the trial')),
              ),
      ),
      if (sim.report case final r?) _report(r),
    ];
  }

  Widget _report(Json r) {
    final t = Theme.of(context), c = t.colorScheme;
    final good = r['lost'] == 0 && (r['wrong'] as List).isEmpty && r['adds_up'] == true;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Row(
          children: [
            Expanded(child: _heading(tr('What came of it'))),
            IconButton(
              tooltip: tr('Copy'),
              icon: const Icon(Icons.copy, size: 18),
              onPressed: () {
                unawaited(Clipboard.setData(ClipboardData(text: reportText(r))));
                say(context, tr('Copied'));
              },
            ),
          ],
        ),
        Row(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Icon(good ? Icons.check_circle_outline : Icons.error_outline, color: good ? c.primary : c.error),
            const SizedBox(width: 10),
            Expanded(child: Text(verdict(r), style: t.textTheme.bodyLarge)),
          ],
        ),
        const SizedBox(height: 8),
        for (final f in (r['faults'] as List).cast<Json>())
          Padding(padding: const EdgeInsets.symmetric(vertical: 3), child: Text('• ${feltText(f)}')),
        const SizedBox(height: 8),
        for (final (what, n) in reportFacts(r))
          Padding(
            padding: const EdgeInsets.symmetric(vertical: 3),
            child: Row(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Expanded(
                  child: Text(what, style: TextStyle(fontSize: 13, color: c.onSurfaceVariant)),
                ),
                const SizedBox(width: 8),
                Expanded(child: Text(n, style: const TextStyle(fontSize: 13))),
              ],
            ),
          ),
      ],
    );
  }
}
