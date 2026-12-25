// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

/// What the statements cost: which take the time, whether because they are
/// slow or because they are many, and what could be done about it. As the
/// server counts them, or as this program's log does.
library;

import 'dart:async';

import 'package:material_ui/material_ui.dart';

import 'chart.dart';
import 'core.dart';
import 'design.dart' show Json;
import 'model.dart';
import 'results.dart' show brief;
import 'server.dart';
import 'status_bar.dart';
import 'ui.dart';
import 'words.dart';

/// A statement, whatever its values, and what it cost. What is not counted
/// is null.
class Cost {
  Cost({
    required this.query,
    this.user = '',
    required this.calls,
    this.errors,
    required this.total,
    this.max,
    this.read,
    this.returned,
    this.last,
    this.runs = const [],
  });

  factory Cost.of(Line l) {
    double? n(String k) => double.tryParse(l[k] ?? '');
    return Cost(
      query: (l['query'] ?? '').trim(),
      user: l['user_name'] ?? '',
      calls: n('calls') ?? 0,
      errors: n('errors'),
      total: n('total_ms') ?? 0,
      max: n('max_ms'),
      read: n('rows_read'),
      returned: n('rows_returned'),
      last: l['last_call'],
    );
  }

  factory Cost.own(Json j) => Cost(
    query: j['query'] as String,
    calls: (j['calls'] as num).toDouble(),
    errors: (j['errors'] as num).toDouble(),
    total: (j['total_ms'] as num).toDouble(),
    max: (j['max_ms'] as num).toDouble(),
    returned: (j['rows_returned'] as num).toDouble(),
    last: j['last_call'] as String,
    runs: [for (final r in j['runs'] as List) ((r as List)[0] as String, (r[1] as num).toDouble())],
  );

  final String query, user;
  final double calls, total;
  final double? errors, max, read, returned;
  final String? last;

  /// When, and how long it took: only of those run from here.
  final List<(String, double)> runs;

  double get mean => calls <= 0 ? 0 : total / calls;
  String get key => '$user\u0000$query';

  Cost plus(Cost o) => Cost(
    query: query,
    user: user,
    calls: calls + o.calls,
    errors: errors == null ? null : errors! + (o.errors ?? 0),
    total: total + o.total,
    max: max == null ? null : _larger(max!, o.max ?? 0),
    read: read == null ? null : read! + (o.read ?? 0),
    returned: returned == null ? null : returned! + (o.returned ?? 0),
    last: last,
  );

  /// Since [o]; counted anew since then: all of it.
  Cost since(Cost? o) {
    if (o == null || o.calls > calls) return this;
    double? less(double? a, double? b) => a == null ? null : a - (b ?? 0);
    return Cost(
      query: query,
      user: user,
      calls: calls - o.calls,
      errors: less(errors, o.errors),
      total: total - o.total,
      read: less(read, o.read),
      returned: less(returned, o.returned),
      last: last,
    );
  }
}

double _larger(double a, double b) => a > b ? a : b;

/// By what they are looked at.
enum CostBy {
  total,
  mean,
  calls,
  read,
  errors;

  String get said => switch (this) {
    total => tr('Time in all'),
    mean => tr('Time of one run'),
    calls => tr('Runs'),
    read => tr('Rows read'),
    errors => tr('Failed'),
  };

  double? of(Cost c) => switch (this) {
    total => c.total,
    mean => c.mean,
    calls => c.calls,
    read => c.read,
    errors => c.errors,
  };
}

/// What is remarkable about [c] among [all]: the reasons to look at it.
List<String> remarks(Cost c, Iterable<Cost> all) {
  final time = all.fold(0.0, (s, x) => s + x.total), runs = all.fold(0.0, (s, x) => s + x.calls);
  final share = time <= 0 ? 0 : c.total / time * 100;
  return [
    if (share >= 20 && c.total >= 100) tr('It takes {0}% of all the time.', [share.round()]),
    if (c.read != null && c.returned != null && c.read! / _larger(1, c.returned!) >= 1000 && c.read! / c.calls >= 1000)
      tr('It reads {0} rows for each it gives: an index may help.', [figure(c.read! / _larger(1, c.returned!))]),
    if (c.max != null && c.calls >= 5 && c.max! >= 100 && c.max! > c.mean * 20)
      tr('Once it took {0}, usually {1}: a lock, a cold cache, or values with many rows.', [
        took(c.max!),
        took(c.mean),
      ]),
    if (c.errors != null && c.errors! >= 3 && c.errors! / c.calls >= 0.05)
      tr('{0}% of its runs fail.', [(c.errors! / c.calls * 100).round()]),
    if (c.calls >= 1000 && runs > 0 && c.calls / runs >= 0.25 && c.mean < 5)
      tr('It is quick, but run {0} times: perhaps row by row, where one statement could do it.', [figure(c.calls)]),
  ];
}

/// Milliseconds, as they are said.
String took(double ms) => ms < 1
    ? '${figure(ms)} ms'
    : ms < 1000
    ? '${ms < 10 ? ms.toStringAsFixed(1) : ms.round()} ms'
    : duration(ms.round());

/// Those that only ask the server about itself: this page's among them.
final _aboutItself = RegExp(
  r'\bnc_catalog\.|\bpg_(stat|catalog|get|settings|locks|roles|extension)|\bperformance_schema\b|\binformation_schema\b|\bsys\.\w|\bv\$|\bSHOW\b|@@',
  caseSensitive: false,
);

class CostsPage extends StatelessWidget {
  const CostsPage(this.app, this.w, {super.key});
  final AppState app;
  final Workspace w;

  static Future<void> show(BuildContext context, AppState app, Workspace w) =>
      Navigator.of(context).push(MaterialPageRoute<void>(builder: (_) => CostsPage(app, w)));

  @override
  Widget build(BuildContext context) => Scaffold(
    appBar: AppBar(title: Text(tr('Statements: {0}', [w.title]), maxLines: 1, overflow: TextOverflow.ellipsis)),
    body: SafeArea(child: CostsView(app, w)),
  );
}

class CostsView extends StatefulWidget {
  const CostsView(this.app, this.w, {this.server, super.key});
  final AppState app;
  final Workspace w;

  /// Null: only what was run from here is known.
  final Server? server;

  @override
  State<CostsView> createState() => CostsViewState();
}

class CostsViewState extends State<CostsView> {
  /// As the server counts them, or this program.
  late bool ofServer = widget.server != null;
  bool own = false;
  CostBy by = CostBy.total;
  final _search = TextEditingController();
  List<Cost>? _all;
  String? _error;
  bool _asking = false;

  /// From when on they are looked at; null: from the beginning.
  Map<String, Cost>? _from;
  Map<String, Cost> _before = {};
  DateTime? _at;
  Timer? _timer;

  /// Milliseconds of work in each second, by statement.
  final _samples = <(DateTime, Map<String, double>)>[];

  /// Whose line each colour is, as long as it is among the largest.
  final _lines = <String?>[null, null, null, null, null];

  bool get live => _from != null;

  @override
  void initState() {
    super.initState();
    unawaited(read());
  }

  @override
  void dispose() {
    _timer?.cancel();
    _search.dispose();
    super.dispose();
  }

  Future<List<Cost>> _ask() async {
    if (!ofServer) {
      final a = await Core.slow({'op': 'own_costs', 'conn': widget.w.conn, 'connection': widget.w.title}) as List;
      return [for (final j in a) Cost.own(j as Json)];
    }
    final sql = (widget.server!.admin!['costs'] as Json)['sql'];
    final all = <String, Cost>{};
    for (final l in await widget.server!.ask({'sql': sql})) {
      final c = Cost.of(l);
      if (c.query.isNotEmpty) all.update(c.key, (o) => o.plus(c), ifAbsent: () => c);
    }
    return all.values.toList();
  }

  Future<void> read() async {
    if (_asking) return;
    _asking = true;
    final of = ofServer;
    try {
      final got = await _ask();
      if (!mounted || of != ofServer) return;
      setState(() {
        _error = null;
        _all = got;
        if (live) _sample(got);
      });
    } on CoreError catch (e) {
      if (mounted) setState(() => _error = e.message);
    } finally {
      _asking = false;
      if (mounted && of != ofServer) unawaited(read());
    }
  }

  void _sample(List<Cost> got) {
    final now = DateTime.now();
    final seconds = _at == null ? 0 : now.difference(_at!).inMilliseconds / 1000;
    if (seconds > 0) {
      _samples.add((
        now,
        {
          for (final c in got)
            if (c.since(_before[c.key]) case final d when d.total > 0) c.key: d.total / seconds,
        },
      ));
      if (_samples.length > 60) _samples.removeAt(0);
      final sums = <String, double>{};
      for (final (_, s) in _samples) {
        s.forEach((k, v) => _shows(k) ? sums.update(k, (x) => x + v, ifAbsent: () => v) : null);
      }
      final top = (sums.keys.toList()..sort((a, b) => sums[b]!.compareTo(sums[a]!))).take(_lines.length).toList();
      for (var i = 0; i < _lines.length; i++) {
        if (!top.contains(_lines[i])) _lines[i] = null;
      }
      for (final k in top) {
        if (!_lines.contains(k)) _lines[_lines.indexOf(null)] = k;
      }
    }
    _at = now;
    _before = {for (final c in got) c.key: c};
  }

  bool _shows(String key) => own || !_aboutItself.hasMatch(key.substring(key.indexOf('\u0000') + 1));

  void setLive(bool on) {
    _timer?.cancel();
    setState(() {
      _samples.clear();
      _lines.fillRange(0, _lines.length, null);
      _from = on ? {for (final c in _all ?? const <Cost>[]) c.key: c} : null;
      _before = _from ?? {};
      _at = on ? DateTime.now() : null;
    });
    if (on) _timer = Timer.periodic(const Duration(seconds: 2), (_) => read());
  }

  void _setSource(bool server) {
    if (server == ofServer) return;
    if (live) setLive(false);
    setState(() {
      ofServer = server;
      _all = null;
      _error = null;
      if (by == CostBy.read && !server) by = CostBy.total;
    });
    unawaited(read());
  }

  /// Those in view, the first by the measure first.
  List<Cost> get shown {
    final word = _search.text.trim().toLowerCase();
    final all = [
      for (final c in _all ?? const <Cost>[])
        if (_shows(c.key) && (word.isEmpty || c.query.toLowerCase().contains(word) || c.user.toLowerCase() == word))
          live ? c.since(_from![c.key]) : c,
    ]..removeWhere((c) => c.calls <= 0);
    return all..sort((a, b) => (by.of(b) ?? 0).compareTo(by.of(a) ?? 0));
  }

  String _said(double? v) => v == null
      ? '–'
      : by == CostBy.total || by == CostBy.mean
      ? took(v)
      : figure(v);

  @override
  Widget build(BuildContext context) {
    final (theme, all) = (Theme.of(context), shown);
    final c = theme.colorScheme;
    final known = [
      for (final m in CostBy.values)
        if (m.index < 3 || (_all ?? const []).any((x) => m.of(x) != null)) m,
    ];
    final about = ofServer
        ? tr((widget.server!.admin!['costs'] as Json)['about'] as String)
        : tr('What was run from here, by this program\'s log.');
    final parts = <Widget>[
      _controls(known),
      Hint(live ? tr('Only what is run from now on. The figures come every two seconds.') : about),
      if (_error != null) ...[
        const SizedBox(height: 8),
        Wrong(_error!),
        if (ofServer)
          Align(
            alignment: Alignment.centerLeft,
            child: OtherButton(tr('Show what was run from here'), () => _setSource(false)),
          ),
      ] else if (_all == null)
        const SizedBox(height: 200, child: Nothing.yet())
      else ...[
        if (all.isEmpty)
          SizedBox(height: 160, child: Nothing(live ? tr('Nothing was run since.') : tr('There are none.')))
        else ...[
          const SizedBox(height: 8),
          _figures(theme, all),
        ],
        if (live) _Card(tr('Work in each second, ms'), 260, _now()),
        if (all.isNotEmpty) ...[
          LayoutBuilder(
            builder: (context, box) {
              final bars = _Card(by.said, 340, _bars(all));
              final dots = _Card(tr('Many or slow'), 340, _dots(all));
              return box.maxWidth < 760
                  ? Column(children: [bars, dots])
                  : Row(
                      children: [
                        Expanded(flex: 5, child: bars),
                        const SizedBox(width: 12),
                        Expanded(flex: 4, child: dots),
                      ],
                    );
            },
          ),
          if (_remarkable(all) case final some when some.isNotEmpty) ...[
            const SizedBox(height: 20),
            Text(tr('Worth a look'), style: theme.textTheme.titleSmall),
            for (final (x, why) in some)
              ListTile(
                contentPadding: EdgeInsets.zero,
                leading: Icon(Icons.lightbulb_outline, color: c.primary),
                title: Text(why.join(' ')),
                subtitle: Text(
                  brief(x.query, 160),
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: const TextStyle(fontFamily: codeFont, fontFamilyFallback: codeFonts, fontSize: 12),
                ),
                onTap: () => tell(x, all),
              ),
          ],
          const SizedBox(height: 20),
          Text(tr('Statements'), style: theme.textTheme.titleSmall),
        ],
      ],
    ];
    final listed = _all == null || _error != null ? const <Cost>[] : all.take(300).toList();
    return ListView.builder(
      padding: const EdgeInsets.all(16),
      itemCount: parts.length + listed.length,
      itemBuilder: (context, i) => i < parts.length ? parts[i] : _row(theme, listed[i - parts.length], all),
    );
  }

  Widget _controls(List<CostBy> known) => Wrap(
    spacing: 8,
    runSpacing: 8,
    crossAxisAlignment: WrapCrossAlignment.center,
    children: [
      if (widget.server != null)
        for (final (server, name) in [(true, tr('On the server')), (false, tr('Run from here'))])
          ChoiceChip(label: Text(name), selected: ofServer == server, onSelected: (_) => _setSource(server)),
      FilterChip(
        label: Text(tr('From now on')),
        selected: live,
        onSelected: _all == null || _error != null ? null : setLive,
      ),
      if (ofServer)
        FilterChip(
          label: Text(tr('About the server itself')),
          selected: own,
          onSelected: (v) => setState(() => own = v),
        ),
      DropdownMenu<CostBy>(
        key: ValueKey((by, known.length)),
        width: 190,
        initialSelection: by,
        label: Text(tr('Look at')),
        requestFocusOnTap: false,
        onSelected: (v) => setState(() => by = v ?? by),
        dropdownMenuEntries: [for (final m in known) DropdownMenuEntry(value: m, label: m.said)],
      ),
      SizedBox(
        width: 190,
        child: TextField(
          controller: _search,
          decoration: InputDecoration(labelText: tr('Search'), prefixIcon: const Icon(Icons.search, size: 18)),
          onChanged: (_) => setState(() {}),
        ),
      ),
      IconButton(tooltip: tr('Read it again'), icon: const Icon(Icons.refresh, size: 20), onPressed: read),
    ],
  );

  /// The headline figures.
  Widget _figures(ThemeData theme, List<Cost> all) {
    final c = theme.colorScheme;
    final time = all.fold(0.0, (s, x) => s + x.total);
    final dearest = [for (final x in all) x.total]..sort((a, b) => b.compareTo(a));
    final failed = all.any((x) => x.errors != null) ? all.fold(0.0, (s, x) => s + (x.errors ?? 0)) : null;
    Widget tile(String label, String value, {bool bad = false}) => Container(
      constraints: const BoxConstraints(minWidth: 130),
      padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 10),
      decoration: BoxDecoration(
        border: Border.all(color: bad ? c.error : c.outlineVariant),
        borderRadius: BorderRadius.circular(10),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Text(label, style: theme.textTheme.labelMedium?.copyWith(color: c.onSurfaceVariant)),
          const SizedBox(height: 2),
          Row(
            mainAxisSize: MainAxisSize.min,
            children: [
              if (bad) ...[Icon(Icons.warning_amber, size: 16, color: c.error), const SizedBox(width: 4)],
              Text(value, style: theme.textTheme.titleLarge),
            ],
          ),
        ],
      ),
    );
    return Wrap(
      spacing: 12,
      runSpacing: 12,
      children: [
        tile(tr('Statements'), count(all.length)),
        tile(tr('Runs'), figure(all.fold(0.0, (s, x) => s + x.calls))),
        tile(tr('Time in all'), took(time)),
        if (all.length > 5 && time > 0)
          tile(tr('Of it the five dearest'), '${(dearest.take(5).fold(0.0, (s, x) => s + x) / time * 100).round()}%'),
        if (failed != null) tile(tr('Failed'), figure(failed), bad: failed > 0),
      ],
    );
  }

  Widget _bars(List<Cost> all) {
    final top = [
      for (final x in all.take(12))
        if ((by.of(x) ?? 0) > 0) x,
    ];
    if (top.isEmpty) return Nothing(tr('There are none.'));
    return Chart(
      ChartSpec(
        kind: ChartKind.bars,
        labels: [for (final x in top) brief(x.query, 80)],
        series: [
          ChartSeries(by.said, [for (final x in top) by.of(x)]),
        ],
        told: (i) => _short(top[i]),
      ),
      onTap: (i) => tell(top[i], all),
    );
  }

  String _short(Cost x) => [
    brief(x.query, 160),
    tr('{0} runs, {1} each, {2} in all', [figure(x.calls), took(x.mean), took(x.total)]),
  ].join('\n');

  Widget _dots(List<Cost> all) {
    // The dearest: more would only be a cloud.
    final some = ([...all]..sort((a, b) => b.total.compareTo(a.total))).take(150).toList();
    return Chart(
      ChartSpec(
        kind: ChartKind.dots,
        log: true,
        labels: [for (final x in some) brief(x.query, 80)],
        xs: [for (final x in some) x.calls],
        series: [
          ChartSeries('', [for (final x in some) x.mean]),
        ],
        sizes: [for (final x in some) x.total],
        xName: tr('Runs: many to the right'),
        yName: tr('Time of one run, ms: slow above; the larger, the more in all'),
        told: (i) => _short(some[i]),
      ),
      onTap: (i) => tell(some[i], all),
    );
  }

  Widget _now() {
    if (_samples.length < 2) return const Nothing.yet();
    final lines = [for (final k in _lines) ?k];
    if (lines.isEmpty) return Nothing(tr('Nothing was run since.'));
    String two(int n) => '$n'.padLeft(2, '0');
    return Chart(
      ChartSpec(
        kind: ChartKind.line,
        labels: [for (final (t, _) in _samples) '${two(t.hour)}:${two(t.minute)}:${two(t.second)}'],
        slots: [
          for (final (i, k) in _lines.indexed)
            if (k != null) i,
        ],
        series: [
          for (final k in lines)
            ChartSeries(brief(k.substring(k.indexOf('\u0000') + 1), 40), [for (final (_, s) in _samples) s[k] ?? 0]),
        ],
      ),
    );
  }

  List<(Cost, List<String>)> _remarkable(List<Cost> all) {
    final dearest = [...all]..sort((a, b) => b.total.compareTo(a.total));
    return [
      for (final x in dearest)
        if (remarks(x, all) case final why when why.isNotEmpty) (x, why),
    ].take(5).toList();
  }

  Widget _row(ThemeData theme, Cost x, List<Cost> all) {
    final c = theme.colorScheme;
    final (most, mine) = (by.of(all.first) ?? 0, by.of(x) ?? 0);
    return InkWell(
      onTap: () => tell(x, all),
      child: Padding(
        padding: const EdgeInsets.symmetric(vertical: 7),
        child: Row(
          children: [
            SizedBox(
              width: 92,
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(_said(by.of(x)), maxLines: 1, style: const TextStyle(fontWeight: FontWeight.w600)),
                  const SizedBox(height: 4),
                  LinearProgressIndicator(
                    value: most <= 0 ? 0 : (mine / most).clamp(0, 1),
                    minHeight: 4,
                    borderRadius: BorderRadius.circular(2),
                    color: ChartInk.of(theme.brightness).series.first,
                    backgroundColor: c.surfaceContainerHighest,
                  ),
                ],
              ),
            ),
            const SizedBox(width: 12),
            Expanded(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(
                    brief(x.query, 300),
                    maxLines: 2,
                    overflow: TextOverflow.ellipsis,
                    style: const TextStyle(fontFamily: codeFont, fontFamilyFallback: codeFonts, fontSize: 12),
                  ),
                  Text(
                    [
                      tr('{0} runs, {1} each, {2} in all', [figure(x.calls), took(x.mean), took(x.total)]),
                      if (x.user.isNotEmpty) x.user,
                    ].join(' · '),
                    style: theme.textTheme.bodySmall?.copyWith(color: c.onSurfaceVariant),
                  ),
                ],
              ),
            ),
          ],
        ),
      ),
    );
  }

  /// All that is known of one.
  Future<void> tell(Cost x, List<Cost> all) async {
    final why = remarks(x, all);
    final open = await showDialog<bool>(
      context: context,
      builder: (context) {
        final theme = Theme.of(context);
        Widget fact(String name, String value) => Padding(
          padding: const EdgeInsets.symmetric(vertical: 2),
          child: Row(
            children: [
              Expanded(
                child: Text(name, style: TextStyle(color: theme.colorScheme.onSurfaceVariant)),
              ),
              Text(value),
            ],
          ),
        );
        return AlertDialog(
          scrollable: true,
          title: Text(tr('A statement')),
          content: SizedBox(
            width: 520,
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              mainAxisSize: MainAxisSize.min,
              children: [
                SqlView(widget.w.conn, x.query, maxLines: 10),
                const SizedBox(height: 12),
                for (final r in why)
                  Padding(
                    padding: const EdgeInsets.only(bottom: 6),
                    child: Row(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        Icon(Icons.lightbulb_outline, size: 18, color: theme.colorScheme.primary),
                        const SizedBox(width: 8),
                        Expanded(child: Text(r)),
                      ],
                    ),
                  ),
                fact(tr('Runs'), figure(x.calls)),
                fact(tr('Time in all'), took(x.total)),
                fact(tr('Time of one run'), took(x.mean)),
                if (x.max != null) fact(tr('The longest run'), took(x.max!)),
                if (x.read != null) fact(tr('Rows read'), figure(x.read!)),
                if (x.returned != null) fact(tr('Rows given or changed'), figure(x.returned!)),
                if (x.errors != null) fact(tr('Failed'), figure(x.errors!)),
                if (x.user.isNotEmpty) fact(tr('User'), x.user),
                if ((x.last ?? '').isNotEmpty) fact(tr('Last run'), _moment(x.last!)),
                if (x.runs.length > 1)
                  SizedBox(
                    height: 180,
                    child: Chart(
                      ChartSpec(
                        kind: ChartKind.line,
                        labels: [for (final (at, _) in x.runs) _moment(at)],
                        series: [
                          ChartSeries(tr('Time of one run'), [for (final (_, ms) in x.runs) ms]),
                        ],
                        yName: tr('Each run, ms'),
                      ),
                    ),
                  ),
              ],
            ),
          ),
          actions: [cancelButton(context), MainButton(tr('Open on a page'), () => Navigator.pop(context, true))],
        );
      },
    );
    if (open != true || !mounted) return;
    Navigator.popUntil(context, (r) => r.isFirst);
    widget.app.page(widget.w, x.query);
  }
}

/// Without the parts of a second.
String _moment(String at) => at.replaceFirst('T', ' ').split('.').first;

class _Card extends StatelessWidget {
  const _Card(this.title, this.height, this.child);
  final String title;
  final double height;
  final Widget child;

  @override
  Widget build(BuildContext context) => Container(
    margin: const EdgeInsets.only(top: 12),
    height: height,
    clipBehavior: Clip.antiAlias,
    decoration: BoxDecoration(
      color: ChartInk.of(Theme.of(context).brightness).surface,
      border: Border.all(color: Theme.of(context).colorScheme.outlineVariant),
      borderRadius: BorderRadius.circular(10),
    ),
    child: Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Padding(
          padding: const EdgeInsets.fromLTRB(12, 10, 12, 0),
          child: Text(
            title,
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
            style: Theme.of(context).textTheme.titleSmall,
          ),
        ),
        Expanded(child: child),
      ],
    ),
  );
}
