// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

part of 'model.dart';

/// Where an alert or a scheduled job is at work. It needs no page: it has
/// sessions of its own. Only a database in memory is its page's, and goes
/// with it.
class Place {
  Place._(
    this._app,
    this.name, {
    this.page,
    this._target,
    this._saved,
    this._branch,
    this._database,
    this._schema,
    this.locked = false,
  });

  Place._from(AppState app, Map<String, Object?> j)
    : this._(
        app,
        j['name']! as String,
        target: (j['target'] as Map?)?.cast(),
        saved: j['saved'] as String?,
        branch: j['branch'] as String?,
        database: j['database'] as String?,
        schema: j['schema'] as String?,
        locked: j['locked'] == true,
      );

  final AppState _app;
  final String name;

  /// Of a database in memory.
  final Workspace? page;
  Map<String, Object?>? _target;
  String? _saved;
  final String? _branch, _database, _schema;

  /// Its password was typed, and is not written down: known again once the
  /// user connects to it.
  bool locked;

  String get title => page?.title ?? [name, ?_database, ?_branch].join(' · ');
  bool get hides => _app.veil;

  /// Why it waits, while it is [locked].
  static String get waits => tr('Its password is not known. Connect to it, and it goes on.');

  Map<String, Object?> get _json {
    final (bare, enough) = _target == null ? (null, true) : _withoutSecrets(_target!);
    return {
      'name': name,
      'saved': ?_saved,
      'target': ?bare,
      if (!enough || locked) 'locked': true,
      'branch': ?_branch,
      'database': ?_database,
      'schema': ?_schema,
    };
  }

  bool isOf(String id) => _saved == id;

  /// Is [w] a page of it?
  bool _of(Workspace w) =>
      page == w ||
      page == null &&
          (_saved ?? _placeOf(_target)) == (w._saved ?? _placeOf(w._target)) &&
          _branch == w._openedBranch &&
          _database == w._openedDatabase;

  /// A session there, whose tables are known: to be given back with
  /// [release]. Throws why there is none.
  Future<Workspace> connect({bool Function()? stopping}) async {
    if (locked) throw CoreError(waits);
    final w =
        page ?? _app._make(name, target: _target, saved: _saved, branch: _branch, database: _database, apart: title);
    try {
      w.wake();
      final from = DateTime.now();
      Future<void> until(bool Function() f, int seconds) async {
        final end = DateTime.now().add(Duration(seconds: seconds));
        while (!f() && DateTime.now().isBefore(end)) {
          if (w._disposed || (stopping?.call() ?? false)) throw CoreError(tr('Stopped'));
          await Future<void>.delayed(const Duration(milliseconds: 50));
          w.poll();
        }
      }

      await until(() => !const {'connecting', 'none', 'asleep'}.contains(w.linkState), 60);
      if (w.linkState != 'ready' && w.linkState != 'busy') {
        final why = (w.link?['error'] as Map?)?['message'] as String?;
        throw CoreError(why ?? tr('It is not connected.'));
      }
      if (page != null) return w;
      // What is about people is told by the tables.
      final left = 60 - DateTime.now().difference(from).inSeconds;
      await until(() => w._catalog > 0 || w.linkState == 'ready' && w.link!['error'] != null, left.clamp(5, 60));
      if (_schema case final s? when w.schemas.isNotEmpty && w.schema != s) {
        w.chooseSchema(s);
        await until(() => w.schema == s || w.linkState == 'ready' && w.link!['error'] != null, 20);
        if (w.schema != s) throw CoreError(tr('The schema {0} could not be opened.', [s]));
      }
      return w;
    } on Object {
      release(w);
      rethrow;
    }
  }

  void release(Workspace w) {
    if (w != page && !w._disposed) w.dispose();
  }
}

extension Placed on Workspace {
  /// For what goes on when this page is closed.
  Place get asPlace => passing
      ? Place._(_app, _name, page: this)
      : Place._(
          _app,
          _name,
          target: _target,
          saved: _saved,
          branch: _openedBranch,
          database: _openedDatabase,
          schema: _chosenSchema,
        );
}

/// Alerts and scheduled jobs as they are written down: apart from the pages.
extension KeptTasks on AppState {
  Iterable<Place> get _places => [for (final x in watches.all) x.place, for (final x in timed.all) x.place];

  /// Writes them down, if they changed.
  Future<void> keepTasks() async {
    if (!_tasksRead || trouble != null || _disposed) return;
    final text = jsonEncode({
      'watches': [
        for (final x in watches.all)
          if (x.place.page == null) {...x.json, 'at': x.place._json},
      ],
      'timed': [
        for (final x in timed.all)
          if (x.place.page == null) {...x.json, 'at': x.place._json},
      ],
    });
    if (text == _tasksAs) return _tasksWriting;
    _tasksAs = text;
    return _tasksWriting = _tasksWriting.then((_) async {
      try {
        await Core.slow({'op': 'set_setting', 'name': 'tasks', 'value': jsonDecode(text)});
      } on CoreError {
        _tasksAs = null;
      }
    });
  }

  /// Has those of the last time; [pages] are the kept ones, which had them
  /// up to 0.7.
  Future<void> _readTasks(List<Map<String, Object?>> pages) async {
    final k = await Core.slow({'op': 'setting', 'name': 'tasks'});
    if (_disposed) return;
    List<Map<String, Object?>> all(Object? of) => [
      for (final j in of as List? ?? const []) (j as Map).cast<String, Object?>(),
    ];
    void add(List<Map<String, Object?>> w, List<Map<String, Object?>> t, [Map<String, Object?>? at]) {
      for (final (j, watch) in [for (final j in w) (j, true), for (final j in t) (j, false)]) {
        final p = Place._from(this, at ?? (j['at']! as Map).cast());
        if (p._saved case final id? when !saved.any((c) => c.id == id)) continue;
        watch ? watches.add(Watch.from(p, j)) : timed.add(Timed.from(p, j));
      }
    }

    if (k is Map) {
      add(all(k['watches']), all(k['timed']));
    } else {
      for (final p in pages) {
        if (!_inMemory((p['target'] as Map?)?.cast())) add(all(p['watches']), all(p['timed']), p);
      }
    }
    for (final p in pages) {
      if (_inMemory((p['target'] as Map?)?.cast())) continue;
      p
        ..remove('watches')
        ..remove('timed');
    }
    _tasksRead = true;
  }

  /// [w] is connected, now with its password: what waited for that goes on.
  void _unlock(Workspace w) {
    if (_disposed || w._target == null && w._saved == null) return;
    final at = _placeOf(w._target ?? w.target);
    for (final p in _places) {
      if (!p.locked || _placeOf(p._target) != at) continue;
      p
        .._target = w._target
        .._saved = w._saved
        ..locked = false;
    }
    watches.goOn();
    timed.goOn();
    touch();
  }

  /// Shows a page of [p]: one that is open, or a new one.
  void turnTo(Place p) {
    if (p.locked) return show(null);
    if (p.page ?? open.where(p._of).firstOrNull case final w?) return show(w);
    final w = connect(p.name, target: p._target, saved: p._saved, branch: p._branch, database: p._database);
    if (p._schema case final s?) w.chooseSchema(s);
  }

  /// How many alerts and jobs work over the saved connection [id].
  int tasksOf(String id) => _places.where((p) => p._saved == id).length;
}
