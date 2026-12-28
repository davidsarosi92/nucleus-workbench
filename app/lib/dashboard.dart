// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

/// Several statements' results on one page, asked again by themselves: a
/// figure, a chart, or rows. Each connection has one, kept on this device;
/// its rows are not.
library;

import 'dart:async';
import 'dart:io';

import 'package:material_ui/material_ui.dart';

import 'chart.dart';
import 'core.dart';
import 'model.dart';
import 'notebook.dart' show AnswerRows, CellAnswer;
import 'report.dart';
import 'result_chart.dart';
import 'timed.dart';
import 'ui.dart';
import 'words.dart';

class BoardTile {
  BoardTile({required this.title, required this.sql, this.plan, this.drawn});

  BoardTile.from(Map<String, Object?> j)
    : title = j['title']! as String,
      sql = j['sql']! as String,
      drawn = j['drawn'] as bool?,
      plan = j['plan'] == null ? null : ChartPlan.of((j['plan']! as Map).cast());

  String title, sql;
  ChartPlan? plan;

  /// As a chart, or not; null: not decided before its first answer.
  bool? drawn;

  CellAnswer? answer;
  String? error;
  bool busy = false;

  Map<String, Object?> get json => {'title': title, 'sql': sql, 'drawn': ?drawn, 'plan': ?plan?.json};

  void take(CellAnswer a) {
    answer = a;
    error = null;
    drawn ??= a.rows.length > 1 && a.rows.length <= 60 && ChartPlan.guess(a.columns) != null;
    if (drawn! && !(plan?.fits(a.columns) ?? false)) plan = ChartPlan.guess(a.columns);
  }
}

/// What a connection's dashboard has, as it is kept.
class Board {
  Board(this.tiles, this.every);
  final List<BoardTile> tiles;

  /// Seconds between two askings; 0: only when told.
  int every;

  static const _setting = 'dashboards';

  static Future<Map<String, Object?>> _all() async =>
      ((await Core.slow({'op': 'setting', 'name': _setting}) as Map?) ?? const {}).cast();

  /// Of databases that are gone when the workbench is closed.
  static final _passing = <Object?, Map<String, Object?>>{};
  static Object? _of(Workspace w) => w.target?['path'];

  static Future<Board> read(Workspace w) async {
    final j = w.passing ? _passing[_of(w)] : (await _all())[w.keptUnder] as Map?;
    return Board([
      for (final t in j?['tiles'] as List? ?? const []) BoardTile.from((t as Map).cast()),
    ], j?['every'] as int? ?? 60);
  }

  Future<void> write(Workspace w) async {
    final j = {
      'every': every,
      'tiles': [for (final t in tiles) t.json],
    };
    if (w.passing) {
      _passing[_of(w)] = j;
      return;
    }
    await Core.slow({
      'op': 'set_setting',
      'name': _setting,
      'value': {...await _all(), w.keptUnder: j},
    });
  }
}

/// Puts a statement on the dashboard of [w], under a title it asks for.
Future<void> askTile(BuildContext context, AppState app, Workspace w, String? sql, {ChartPlan? plan}) async {
  if (sql == null || sql.trim().isEmpty) return say(context, tr('There is no statement at the cursor.'));
  final title = await showDialog<String>(context: context, builder: (_) => _TitleForm(w, sql.trim()));
  if (title == null || !context.mounted) return;
  try {
    final b = await Board.read(w);
    b.tiles.add(BoardTile(title: title, sql: sql.trim(), plan: plan, drawn: plan == null ? null : true));
    await b.write(w);
    if (!context.mounted) return;
    say(
      context,
      tr('It is on the dashboard.'),
      action: SnackBarAction(label: tr('Open'), onPressed: () => DashboardPage.show(context, app, w)),
    );
  } on CoreError catch (e) {
    if (context.mounted) fail(context, e.message);
  }
}

class _TitleForm extends StatefulWidget {
  const _TitleForm(this.w, this.sql, {this.title = ''});
  final Workspace w;
  final String sql, title;

  @override
  State<_TitleForm> createState() => _TitleFormState();
}

class _TitleFormState extends State<_TitleForm> {
  late final _title = TextEditingController(text: widget.title);

  @override
  void dispose() {
    _title.dispose();
    super.dispose();
  }

  void _done() => Navigator.pop(context, _title.text.trim());

  @override
  Widget build(BuildContext context) => AlertDialog(
    scrollable: true,
    title: Text(tr('On the dashboard')),
    content: SizedBox(
      width: 440,
      child: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          SqlView(widget.w.conn, widget.sql, maxLines: 8),
          const SizedBox(height: 12),
          TextField(
            controller: _title,
            autofocus: true,
            decoration: InputDecoration(labelText: tr('Its title')),
            onChanged: (_) => setState(() {}),
            onSubmitted: (_) => _title.text.trim().isEmpty ? null : _done(),
          ),
        ],
      ),
    ),
    actions: [cancelButton(context), MainButton(tr('Put it there'), _title.text.trim().isEmpty ? null : _done)],
  );
}

class DashboardPage extends StatefulWidget {
  const DashboardPage(this.app, this.w, {super.key});
  final AppState app;
  final Workspace w;

  static Future<void> show(BuildContext context, AppState app, Workspace w) =>
      Navigator.of(context).push(MaterialPageRoute<void>(builder: (_) => DashboardPage(app, w)));

  @override
  State<DashboardPage> createState() => DashboardPageState();
}

class DashboardPageState extends State<DashboardPage> {
  Board? board;
  String? _error;
  DateTime? asked;

  /// A session of its own: long work in the page's does not hold it up.
  Future<int>? _conn;
  Timer? _timer;
  bool _busy = false, _gone = false;

  Workspace get w => widget.w;

  @override
  void initState() {
    super.initState();
    unawaited(_read());
  }

  @override
  void dispose() {
    _gone = true;
    _timer?.cancel();
    _conn?.then(Core.disconnect).ignore();
    super.dispose();
  }

  Future<void> _read() async {
    try {
      final b = await Board.read(w);
      if (_gone) return;
      setState(() => board = b);
      await refresh();
    } on CoreError catch (e) {
      if (!_gone) setState(() => _error = e.message);
    }
  }

  Future<int> _session() => _conn ??= () async {
    final c = await Core.slow({'op': 'beside', 'conn': w.conn, 'temp': Directory.systemTemp.path}) as int;
    if (w.schemas.isNotEmpty) Core.chooseSchema(c, w.schema);
    return c;
  }();

  Future<void> _ask(BoardTile t) async {
    setState(() => t.busy = true);
    CellAnswer? a;
    String? error;
    try {
      final r = await Core.slow({
        'op': 'cell',
        'conn': await _session(),
        'sql': t.sql,
        'target': w.target,
        'hide': true,
      });
      a = CellAnswer(w, r as Map<String, dynamic>);
    } on CoreError catch (e) {
      error = e.message;
      // It may be the session that is lost: the next has another.
      final old = _conn;
      _conn = null;
      old?.then(Core.disconnect).ignore();
    }
    if (_gone) return;
    setState(() {
      t.busy = false;
      // The last answer stays under what went wrong with this one.
      a == null ? t.error = error : t.take(a);
    });
  }

  /// All of them, one after the other; the next time is counted from its end.
  Future<void> refresh() async {
    if (_busy) return;
    _timer?.cancel();
    _busy = true;
    for (final t in [...board!.tiles]) {
      if (_gone) return;
      if (board!.tiles.contains(t)) await _ask(t);
    }
    _busy = false;
    if (_gone) return;
    setState(() => asked = DateTime.now());
    _wait();
  }

  void _wait() {
    _timer?.cancel();
    if (board!.every > 0) _timer = Timer(Duration(seconds: board!.every), () => unawaited(refresh()));
  }

  /// Makes a change and keeps it.
  Future<void> change(VoidCallback f) async {
    setState(f);
    try {
      await board!.write(w);
    } on CoreError catch (e) {
      if (mounted) fail(context, e.message);
    }
  }

  Future<void> _add() async {
    final sql = w.chosenFilled();
    if (sql == null || sql.trim().isEmpty) return say(context, tr('There is no statement at the cursor.'));
    final title = await showDialog<String>(context: context, builder: (_) => _TitleForm(w, sql.trim()));
    if (title == null || !mounted) return;
    final t = BoardTile(title: title, sql: sql.trim());
    await change(() => board!.tiles.add(t));
    if (!_gone) await _ask(t);
    await change(() {});
  }

  Future<void> _rename(BoardTile t) async {
    final title = await showDialog<String>(
      context: context,
      builder: (_) => _TitleForm(w, t.sql, title: t.title),
    );
    if (title != null && mounted) await change(() => t.title = title);
  }

  void _move(BoardTile t, int by) => change(() {
    final all = board!.tiles, i = all.indexOf(t);
    all
      ..removeAt(i)
      ..insert(i + by, t);
  });

  Future<void> _settings(BoardTile t) => showDialog<void>(
    context: context,
    builder: (c) => StatefulBuilder(
      builder: (c, again) => AlertDialog(
        scrollable: true,
        title: Text(t.title),
        content: SizedBox(
          width: 520,
          child: ChartChoices(
            plan: t.plan!,
            columns: t.answer!.columns,
            change: (f) {
              change(() => f(t.plan!));
              again(() {});
            },
          ),
        ),
        actions: [closeButton(c)],
      ),
    ),
  );

  Widget _inside(BoardTile t) {
    final a = t.answer;
    if (a == null) {
      return t.error == null ? const SizedBox() : SingleChildScrollView(child: Wrong(t.error!));
    }
    final Widget shown;
    if (t.drawn! && t.plan != null) {
      final made = chartOf(t.plan!, a.columns, a.rows.length, a.at);
      shown = made.spec == null
          ? SingleChildScrollView(child: Column(children: [for (final n in made.notes) Hint(n)]))
          : ColoredBox(
              color: ChartInk.of(Theme.of(context).brightness).surface,
              child: SizedBox.expand(child: Chart(made.spec!)),
            );
    } else if (a.rows.length == 1 && a.columns.length == 1) {
      shown = Center(
        child: FittedBox(
          fit: BoxFit.scaleDown,
          child: Text(a.at(0, 0) ?? 'NULL', style: Theme.of(context).textTheme.displayMedium),
        ),
      );
    } else {
      shown = SingleChildScrollView(child: AnswerRows(a, most: 50, height: double.infinity));
    }
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Expanded(child: shown),
        if (t.error case final e?)
          Text(
            e,
            maxLines: 2,
            overflow: TextOverflow.ellipsis,
            style: TextStyle(color: Theme.of(context).colorScheme.error, fontSize: 12),
          ),
      ],
    );
  }

  Widget _tile(BoardTile t) {
    final c = Theme.of(context).colorScheme, all = board!.tiles, i = all.indexOf(t), a = t.answer;
    return DecoratedBox(
      decoration: BoxDecoration(
        border: Border.all(color: c.outlineVariant),
        borderRadius: BorderRadius.circular(8),
      ),
      child: Padding(
        padding: const EdgeInsets.fromLTRB(12, 4, 4, 10),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Row(
              children: [
                Expanded(
                  child: Text(
                    t.title,
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: Theme.of(context).textTheme.titleSmall,
                  ),
                ),
                if (t.busy) const SizedBox.square(dimension: 14, child: CircularProgressIndicator(strokeWidth: 2)),
                PopupMenuButton<VoidCallback>(
                  tooltip: tr('More'),
                  icon: const Icon(Icons.more_horiz, size: 18),
                  onSelected: (f) => f(),
                  itemBuilder: (_) => [
                    if (a != null)
                      PopupMenuItem(
                        value: () {
                          final p = t.drawn! ? null : (t.plan ?? ChartPlan.guess(a.columns));
                          if (!t.drawn! && p == null) {
                            return say(context, tr('There is no number in it to be drawn.'));
                          }
                          change(() {
                            t.drawn = !t.drawn!;
                            if (t.drawn!) t.plan = p;
                          });
                        },
                        child: Text(t.drawn! ? tr('Show it as rows') : tr('Show it as a chart')),
                      ),
                    if (a != null && t.drawn! && t.plan != null)
                      PopupMenuItem(value: () => _settings(t), child: Text(tr('How it is drawn…'))),
                    PopupMenuItem(value: () => _rename(t), child: Text(tr('Rename…'))),
                    PopupMenuItem(
                      value: () {
                        widget.app.page(w, t.sql);
                        Navigator.pop(context);
                      },
                      child: Text(tr('Open in the editor')),
                    ),
                    PopupMenuItem(enabled: i > 0, value: () => _move(t, -1), child: Text(tr('Move forward'))),
                    PopupMenuItem(enabled: i < all.length - 1, value: () => _move(t, 1), child: Text(tr('Move back'))),
                    PopupMenuItem(value: () => change(() => all.remove(t)), child: Text(tr('Remove'))),
                  ],
                ),
              ],
            ),
            Expanded(
              child: Padding(padding: const EdgeInsets.only(right: 8), child: _inside(t)),
            ),
          ],
        ),
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final b = board;
    return Scaffold(
      appBar: AppBar(
        title: Text('${tr('Dashboard')} · ${w.title}', overflow: TextOverflow.ellipsis),
        actions: [
          if (b != null)
            PopupMenuButton<int>(
              tooltip: tr('Ask it every'),
              initialValue: b.every,
              icon: const Icon(Icons.schedule, size: 20),
              onSelected: (s) => change(() {
                b.every = s;
                _wait();
              }),
              itemBuilder: (_) => [
                for (final (s, words) in [
                  (0, tr('Only when told')),
                  (10, tr('{0} seconds', [10])),
                  (60, tr('minute')),
                  (300, tr('{0} minutes', [5])),
                  (900, tr('{0} minutes', [15])),
                  (3600, tr('hour')),
                ])
                  PopupMenuItem(value: s, child: Text(words)),
              ],
            ),
          if (b != null && b.tiles.isNotEmpty)
            PopupMenuButton<VoidCallback>(
              tooltip: tr('More'),
              onSelected: (f) => f(),
              itemBuilder: (_) => [
                PopupMenuItem(
                  value: () => askReport(
                    context,
                    widget.app,
                    w,
                    '${tr('Dashboard')} ${w.title}',
                    (statements) => boardParts(b, statements: statements),
                  ),
                  child: Text(tr('Save as PDF…')),
                ),
                PopupMenuItem(
                  value: () => TimedForm.ask(context, widget.app, w, report: '', name: '${tr('Dashboard')} ${w.title}'),
                  child: Text(tr('Make a report regularly…')),
                ),
              ],
            ),
          const SizedBox(width: 8),
        ],
      ),
      bottomNavigationBar: b == null
          ? null
          : PageBar(
              children: [
                OtherButton(tr('Ask again now'), b.tiles.isEmpty || _busy ? null : refresh),
                MainButton(tr('Add the statement at the cursor…'), _add),
              ],
            ),
      body: SafeArea(
        child: _error != null
            ? Padding(padding: const EdgeInsets.all(20), child: Wrong(_error!))
            : b == null
            ? const Center(child: Nothing.yet())
            : b.tiles.isEmpty
            ? Center(
                child: Nothing(
                  tr(
                    'Nothing is here yet. Write a query that reads, and put it on the dashboard: it is asked again by itself.',
                  ),
                ),
              )
            : LayoutBuilder(
                builder: (context, box) {
                  final n = (box.maxWidth / 380).floor().clamp(1, 3);
                  return GridView.builder(
                    padding: const EdgeInsets.all(14),
                    gridDelegate: SliverGridDelegateWithFixedCrossAxisCount(
                      crossAxisCount: n,
                      mainAxisExtent: 300,
                      mainAxisSpacing: 12,
                      crossAxisSpacing: 12,
                    ),
                    itemCount: b.tiles.length,
                    itemBuilder: (_, i) => KeyedSubtree(key: ObjectKey(b.tiles[i]), child: _tile(b.tiles[i])),
                  );
                },
              ),
      ),
    );
  }
}
