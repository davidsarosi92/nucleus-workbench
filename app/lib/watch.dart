// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

/// Queries asked again and again, that tell when a value crosses a limit.
/// Each works over a session of its own, whether its page is open or not.
library;

import 'dart:async';
import 'dart:io';

import 'package:material_ui/material_ui.dart';

import 'core.dart';
import 'events.dart';
import 'model.dart';
import 'notebook.dart' show CellAnswer;
import 'ui.dart';
import 'words.dart';

/// What a value is held against.
enum Limit {
  above,
  below,
  equal,
  other,
  changed;

  String get label => switch (this) {
    above => tr('is above'),
    below => tr('is below'),
    equal => tr('is'),
    other => tr('is not'),
    changed => tr('changes'),
  };
}

class Watch {
  Watch({
    required Workspace w,
    required this.name,
    required this.sql,
    required this.limit,
    this.column,
    this.value = '',
    this.every = const Duration(seconds: 30),
  }) : place = w.asPlace;

  Watch.from(this.place, Map<String, Object?> j)
    : name = j['name']! as String,
      sql = j['sql']! as String,
      column = j['column'] as String?,
      limit = Limit.values.firstWhere((l) => l.name == j['limit'], orElse: () => Limit.changed),
      value = j['value'] as String? ?? '',
      every = Duration(seconds: j['every'] as int? ?? 30);

  final Place place;
  final String name, sql;

  /// Of the first row; null: how many rows there are.
  final String? column;
  final Limit limit;
  final String value;
  final Duration every;

  Map<String, Object?> get json => {
    'name': name,
    'sql': sql,
    'column': ?column,
    'limit': limit.name,
    'value': value,
    'every': every.inSeconds,
  };

  /// What was last found; null: nothing yet.
  String? last;

  /// It is about people, and not told while such things are hidden.
  bool private = false;

  String get shown => private && place.hides ? Core.veil : last ?? '';

  /// Why it could not be asked, the last time.
  String? error;
  DateTime? asked;

  /// Since when what it watches for is so; null: it is not.
  DateTime? since;

  /// It is so, and the user has not said that it was seen.
  bool rings = false;

  /// Over which it is asked; its page's own sessions are the page's.
  Workspace? _own;
  int? _conn;
  Timer? _timer;
  bool _gone = false, _busy = false, _waits = false;

  /// What is watched, in words.
  String get what => '${column ?? tr('the number of rows')} ${limit.label}${limit == Limit.changed ? '' : ' $value'}';

  /// Whether [now] is what it waits for, after [before].
  static bool met(Limit limit, String? before, String now, String value) {
    final (a, b) = (double.tryParse(now), double.tryParse(value.trim()));
    return switch (limit) {
      Limit.above => a != null && b != null && a > b,
      Limit.below => a != null && b != null && a < b,
      Limit.equal => a != null && b != null ? a == b : now == value,
      Limit.other => a != null && b != null ? a != b : now != value,
      Limit.changed => before != null && now != before,
    };
  }
}

/// Asks over a session of its own beside [w]'s; which one, to ask it again.
Future<(int, CellAnswer)> _ask(Workspace w, int? conn, String sql) async {
  var c = conn;
  if (c == null) {
    c = await Core.slow({'op': 'beside', 'conn': w.conn, 'temp': Directory.systemTemp.path}) as int;
    if (w.schemas.isNotEmpty) Core.chooseSchema(c, w.schema);
  }
  try {
    final r = await Core.slow({'op': 'cell', 'conn': c, 'sql': sql, 'target': w.target, 'hide': true});
    return (c, CellAnswer(w, r as Map<String, dynamic>));
  } on Object {
    // It may be the session that is lost: the next time has another.
    Core.disconnect(c);
    rethrow;
  }
}

class Watches extends ChangeNotifier {
  Watches(this._app);
  final AppState _app;
  List<Watch> all = [];

  /// Tests do not disturb who sits there.
  static bool tellsSystem = true;

  List<Watch> get ringing => [
    for (final x in all)
      if (x.rings) x,
  ];
  Iterable<Watch> of(Workspace w) => all.where((x) => x.place.page == w);

  void add(Watch x) {
    all = [...all, x];
    unawaited(_look(x));
    _app.touch();
    notifyListeners();
  }

  void remove(Watch x) {
    all = [...all]..remove(x);
    x._gone = true;
    x._timer?.cancel();
    _drop(x);
    _app.touch();
    notifyListeners();
  }

  void closed(Workspace w) => [...of(w)].forEach(remove);

  /// Its session, not the watch.
  void _drop(Watch x) {
    if (x._conn case final c?) Core.disconnect(c);
    x._conn = null;
    if (x._own case final w?) x.place.release(w);
    x._own = null;
  }

  /// The saved connection [id] is another now: asked anew, over a new session.
  void renew(String id) {
    for (final x in all.where((x) => id.isNotEmpty && x.place.isOf(id) && !x._busy)) {
      x._timer?.cancel();
      _drop(x);
      unawaited(_look(x));
    }
  }

  void forgotten(String id) => [...all.where((x) => x.place.isOf(id))].forEach(remove);

  /// Those that waited for a password and have it now.
  void goOn() {
    for (final x in all.where((x) => x._waits && !x.place.locked)) {
      x._waits = false;
      unawaited(_look(x));
    }
  }

  /// The app ends: nothing is asked any more.
  void rest() {
    _rests = true;
    for (final x in all) {
      x._timer?.cancel();
      _drop(x);
    }
  }

  bool _rests = false;

  void seen(Watch x) {
    x.rings = false;
    notifyListeners();
  }

  Future<void> _look(Watch x) async {
    if (x._gone || x._busy || _rests) return;
    if (x.place.page?.linkState case 'asleep' || 'connecting') {
      return _again(x, const Duration(milliseconds: 500));
    }
    final before = x.last;
    x._busy = true;
    try {
      final CellAnswer a;
      if (x.place.page case final page?) {
        final (c, got) = await _ask(page, x._conn, x.sql);
        if (x._gone || _rests) return Core.disconnect(c);
        x._conn = c;
        a = got;
      } else {
        final w = x._own ??= await x.place.connect(stopping: () => x._gone || _rests);
        if (x._gone || _rests) return _drop(x);
        final r = await Core.slow({'op': 'cell', 'conn': w.conn, 'sql': x.sql, 'target': w.target, 'hide': true});
        if (x._gone || _rests) return;
        a = CellAnswer(w, r as Map<String, dynamic>);
      }
      final at = x.column == null ? -1 : a.columns.indexWhere((c) => c.name == x.column);
      if (x.column != null && at < 0) throw CoreError(tr('There is no column {0} in it.', [x.column]));
      final now = x.column == null ? '${a.rows.length}' : a.rows.firstOrNull?[at] ?? 'NULL';
      x.last = now;
      x.private = a.hidden.contains(at);
      if (x.error != null) x.error = null;
      if (Watch.met(x.limit, before, now, x.value)) {
        // Told once, until it is over; a change is told each time.
        if (x.since == null || x.limit == Limit.changed) _ring(x, '${x.what}: ${x.shown}');
        x.since ??= DateTime.now();
      } else if (x.limit != Limit.changed) {
        x.since = null;
      }
    } on CoreError catch (e) {
      // It may be the session that is lost: the next time has another. One of
      // [_ask] is closed already.
      x._conn = null;
      _drop(x);
      if (x._gone || _rests) return;
      // What does not watch any more is worth telling too, once.
      if (x.error == null) _ring(x, tr('It cannot be watched: {0}', [e.message]), failed: true);
      x.error = e.message;
    } finally {
      x._busy = false;
    }
    if (x.place.locked) {
      x._waits = true;
      return notifyListeners();
    }
    x.asked = DateTime.now();
    if (!x._gone) notifyListeners();
    _again(x, x.every);
  }

  void _again(Watch x, Duration after) {
    if (!x._gone) x._timer = Timer(after, () => unawaited(_look(x)));
  }

  void _ring(Watch x, String text, {bool failed = false}) {
    x.rings = true;
    _app.record(
      LogEntry(
        at: DateTime.now(),
        connection: x.place.title,
        outcome: failed ? 'failed' : 'done',
        sql: x.sql,
        message: '${x.name}: $text',
      ),
    );
    _app.happened(
      Rang(
        at: DateTime.now(),
        name: x.name,
        connection: x.place.title,
        text: text,
        failed: failed,
        personal: x.private && !failed,
      ),
    );
    if (tellsSystem) unawaited(_tellSystem('${x.name} · ${x.place.title}', text));
  }

  /// In the system's own way, for when another window is in front. The texts
  /// are arguments, never part of a script.
  static Future<void> _tellSystem(String title, String text) async {
    try {
      if (Platform.isMacOS) {
        await Process.run('/usr/bin/osascript', [
          '-e',
          'on run argv',
          '-e',
          'display notification (item 2 of argv) with title (item 1 of argv)',
          '-e',
          'end run',
          title,
          text,
        ]);
      } else if (Platform.isLinux) {
        await Process.run('notify-send', ['--app-name=nucleus workbench', '--', title, text]);
      }
    } on Object {
      // The bar in the app says it anyway.
    }
  }

  @override
  void dispose() {
    [...all].forEach(remove);
    super.dispose();
  }
}

/// Over every page, while a watched value is past its limit unseen.
class WatchesBar extends StatelessWidget {
  const WatchesBar(this.app, {super.key});
  final AppState app;

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: app.watches,
    builder: (context, _) {
      final all = app.watches.ringing;
      if (all.isEmpty) return const SizedBox.shrink();
      final c = Theme.of(context).colorScheme;
      final x = all.first;
      final words = x.error != null ? tr('It cannot be watched: {0}', [x.error]) : '${x.what}: ${x.shown}';
      return Material(
        color: c.errorContainer,
        child: InkWell(
          onTap: () => WatchesPage.show(context, app),
          child: Padding(
            padding: const EdgeInsets.fromLTRB(16, 4, 8, 4),
            child: Row(
              children: [
                Icon(Icons.notifications_active_outlined, size: 18, color: c.onErrorContainer),
                const SizedBox(width: 10),
                Expanded(
                  child: Text(
                    '${x.name} · $words${all.length > 1 ? '  +${all.length - 1}' : ''}',
                    maxLines: 2,
                    overflow: TextOverflow.ellipsis,
                    style: TextStyle(color: c.onErrorContainer),
                  ),
                ),
                TextButton(onPressed: () => app.watches.seen(x), child: Text(tr('Seen'))),
              ],
            ),
          ),
        ),
      );
    },
  );
}

/// All that is watched, and a new one of the page's statement.
class WatchesPage extends StatelessWidget {
  const WatchesPage(this.app, {super.key});
  final AppState app;

  static Future<void> show(BuildContext context, AppState app) async {
    if (context.findAncestorWidgetOfExactType<WatchesPage>() != null) return;
    await Navigator.of(context).push(MaterialPageRoute<void>(builder: (_) => WatchesPage(app)));
  }

  @override
  Widget build(BuildContext context) => Scaffold(
    appBar: AppBar(title: Text(tr('Alerts'))),
    bottomNavigationBar: app.active == null
        ? null
        : PageBar(children: [MainButton(tr('New alert…'), () => askWatch(context, app, app.active!))]),
    body: SafeArea(
      child: ListenableBuilder(
        listenable: app.watches,
        builder: (context, _) {
          final c = Theme.of(context).colorScheme;
          final all = app.watches.all;
          return ListView(
            padding: const EdgeInsets.all(16),
            children: [
              Hint(
                tr(
                  'A query asked again and again, that tells when a value crosses a limit. It watches while the workbench runs, also when its page is closed.',
                ),
              ),
              const SizedBox(height: 12),
              if (all.isEmpty)
                Nothing(tr('Nothing is watched. Write a query that gives one number, and make an alert of it.')),
              for (final x in all)
                ListTile(
                  contentPadding: const EdgeInsets.symmetric(horizontal: 4),
                  leading: Icon(
                    x.error != null
                        ? Icons.notifications_off_outlined
                        : x.since != null
                        ? Icons.notifications_active_outlined
                        : Icons.notifications_none,
                    color: x.error != null || x.since != null ? c.error : c.primary,
                  ),
                  title: Text('${x.name} · ${x.place.title}', maxLines: 1, overflow: TextOverflow.ellipsis),
                  subtitle: Text(
                    [
                      x.what,
                      x.error ?? (x.last == null ? tr('not asked yet') : tr('now {0}', [x.shown])),
                      if (x.asked case final at?)
                        tr('asked at {0}', [
                          MaterialLocalizations.of(context).formatTimeOfDay(TimeOfDay.fromDateTime(at)),
                        ]),
                    ].join(' · '),
                    maxLines: 3,
                    overflow: TextOverflow.ellipsis,
                  ),
                  onTap: () {
                    app.watches.seen(x);
                    app.turnTo(x.place);
                    Navigator.pop(context);
                  },
                  trailing: IconButton(
                    tooltip: tr('Do not watch it any more'),
                    icon: const Icon(Icons.close, size: 18),
                    onPressed: () => app.watches.remove(x),
                  ),
                ),
            ],
          );
        },
      ),
    ),
  );
}

/// Asks how the statement at the cursor of [w] is watched, and begins.
Future<void> askWatch(BuildContext context, AppState app, Workspace w) async {
  final sql = w.chosenFilled();
  if (sql == null || sql.trim().isEmpty) return say(context, tr('There is no statement at the cursor.'));
  final x = await showDialog<Watch>(context: context, builder: (_) => WatchForm(w, sql.trim()));
  if (x != null) app.watches.add(x);
}

class WatchForm extends StatefulWidget {
  const WatchForm(this.w, this.sql, {super.key});
  final Workspace w;
  final String sql;

  @override
  State<WatchForm> createState() => WatchFormState();
}

class WatchFormState extends State<WatchForm> {
  final _name = TextEditingController(text: tr('Alert'));
  final _value = TextEditingController();
  CellAnswer? found;
  String? _error;
  String? _column;
  Limit _limit = Limit.above;
  int _every = 30;

  @override
  void initState() {
    super.initState();
    unawaited(_try());
  }

  @override
  void dispose() {
    _name.dispose();
    _value.dispose();
    super.dispose();
  }

  /// What it gives now: its columns to choose from.
  Future<void> _try() async {
    try {
      final (c, a) = await _ask(widget.w, null, widget.sql);
      Core.disconnect(c);
      if (!mounted) return;
      setState(() {
        found = a;
        _column = a.rows.length == 1 ? a.columns.firstOrNull?.name : null;
        _name.text = _column ?? _name.text;
      });
    } on CoreError catch (e) {
      if (mounted) setState(() => _error = e.message);
    }
  }

  String _at(CellAnswer a, String column) {
    final i = a.columns.indexWhere((c) => c.name == column);
    return a.hidden.contains(i) && widget.w.hides ? Core.veil : a.rows.first[i] ?? 'NULL';
  }

  String? get _wrong {
    if (_limit == Limit.changed) return null;
    if (_value.text.trim().isEmpty) return tr('It needs a limit.');
    if ((_limit == Limit.above || _limit == Limit.below) && double.tryParse(_value.text.trim()) == null) {
      return tr('It has to be a number.');
    }
    return null;
  }

  @override
  Widget build(BuildContext context) {
    final f = found;
    final now = f == null ? '' : (_column == null ? '${f.rows.length}' : _at(f, _column!));
    Widget gap(Widget child) => Padding(padding: const EdgeInsets.only(top: 12), child: child);
    return AlertDialog(
      scrollable: true,
      title: Text(tr('New alert')),
      content: SizedBox(
        width: 440,
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          mainAxisSize: MainAxisSize.min,
          children: [
            SqlView(widget.w.conn, widget.sql),
            if (_error case final e?) Wrong(e) else if (f == null) const LinearProgressIndicator(),
            if (f != null) ...[
              gap(
                TextField(
                  controller: _name,
                  decoration: InputDecoration(labelText: tr('Its name')),
                ),
              ),
              gap(
                DropdownButtonFormField<String?>(
                  initialValue: _column,
                  isExpanded: true,
                  decoration: InputDecoration(
                    labelText: tr('Tell when'),
                    helperText: tr('now {0}', [now]),
                    helperMaxLines: 2,
                  ),
                  items: [
                    DropdownMenuItem(child: Text(tr('the number of rows'))),
                    if (f.rows.isNotEmpty)
                      for (final n in {for (final c in f.columns) c.name})
                        DropdownMenuItem(
                          value: n,
                          child: Text(n, overflow: TextOverflow.ellipsis),
                        ),
                  ],
                  onChanged: (v) => setState(() => _column = v),
                ),
              ),
              gap(
                Row(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Expanded(
                      child: DropdownButtonFormField<Limit>(
                        initialValue: _limit,
                        isExpanded: true,
                        items: [for (final l in Limit.values) DropdownMenuItem(value: l, child: Text(l.label))],
                        onChanged: (v) => setState(() => _limit = v!),
                      ),
                    ),
                    if (_limit != Limit.changed) ...[
                      const SizedBox(width: 12),
                      Expanded(
                        child: TextField(
                          controller: _value,
                          autofocus: true,
                          onChanged: (_) => setState(() {}),
                          decoration: InputDecoration(
                            labelText: tr('Limit'),
                            errorText: _value.text.isEmpty ? null : _wrong,
                            errorMaxLines: 2,
                          ),
                        ),
                      ),
                    ],
                  ],
                ),
              ),
              gap(
                DropdownButtonFormField<int>(
                  initialValue: _every,
                  isExpanded: true,
                  decoration: InputDecoration(labelText: tr('Ask it every')),
                  items: [
                    for (final (s, words) in [
                      (5, tr('{0} seconds', [5])),
                      (30, tr('{0} seconds', [30])),
                      (60, tr('minute')),
                      (300, tr('{0} minutes', [5])),
                      (900, tr('{0} minutes', [15])),
                      (3600, tr('hour')),
                    ])
                      DropdownMenuItem(value: s, child: Text(words)),
                  ],
                  onChanged: (v) => setState(() => _every = v!),
                ),
              ),
            ],
          ],
        ),
      ),
      actions: [
        cancelButton(context),
        MainButton(
          tr('Watch it'),
          f == null || _wrong != null
              ? null
              : () => Navigator.pop(
                  context,
                  Watch(
                    w: widget.w,
                    name: _name.text.trim().isEmpty ? tr('Alert') : _name.text.trim(),
                    sql: widget.sql,
                    column: _column,
                    limit: _limit,
                    value: _value.text.trim(),
                    every: Duration(seconds: _every),
                  ),
                ),
        ),
      ],
    );
  }
}
