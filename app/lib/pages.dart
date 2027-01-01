// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

part of 'model.dart';

/// Where a target leads, whatever else is set about it.
String _placeOf(Map<String, Object?>? t) => jsonEncode([
  for (final k in const ['driver', 'host', 'port', 'user', 'database', 'id', 'path']) t?[k],
  _bareUrl(t?['url'] as String?),
]);

final _urlSecrets = [
  (RegExp(r'((?:password|passwd|pwd|secret|token)\w*=)[^;&]*', caseSensitive: false), r'='),
  (RegExp(r'(//[^:/@]*):[^@/]*@'), '@'),
  (RegExp(r'(thin:[^/@]*)/[^@]*@', caseSensitive: false), '@'),
];

/// An address without the passwords in it.
String? _bareUrl(String? url) {
  if (url == null) return null;
  for (final (r, end) in _urlSecrets) {
    url = url!.replaceAllMapped(r, (m) => end == '=' ? m[1]! : '${m[1]}$end');
  }
  return url;
}

/// [t] as it may be written down, and whether that is enough to connect.
(Map<String, Object?>, bool) _withoutSecrets(Map<String, Object?> t) {
  final ssh = t['ssh'] as Map?;
  final bare = {
    for (final e in t.entries)
      if (e.key != 'password') e.key: e.value,
    if (ssh != null) 'ssh': {...ssh}..remove('secret'),
    'url': ?_bareUrl(t['url'] as String?),
  };
  bool given(Object? s) => s is String && s.isNotEmpty;
  return (bare, !given(t['password']) && !given(ssh?['secret']) && bare['url'] == t['url']);
}

/// What is in it is gone with the app.
bool _inMemory(Map<String, Object?>? t) =>
    t?['simulated'] == true || t?['driver'] == 'local' && '${t!['path']}'.startsWith(':memory:');

/// The pages as they were left, there again at the next start: what is in
/// their editors, not their results. Nothing is run again.
extension KeptPages on AppState {
  /// Something of a page changed: it is written down soon.
  void touch() {
    if (!_restored || _leaving || _disposed || _keeping != null) return;
    final large = (_keptAs?.length ?? 0) > 1 << 20;
    _keeping = Timer(Duration(seconds: large ? 10 : 1), keepPages);
  }

  /// Writes them down now, if they changed; whether they are kept.
  Future<bool> keepPages() async {
    _keeping?.cancel();
    _keeping = null;
    // First: up to 0.7 the pages had them.
    await keepTasks();
    if (!keeps || !_restored || trouble != null || _disposed) return false;
    final text = jsonEncode({
      'pages': [for (final w in open) ?w._kept(), ...held],
      'active': active == null ? null : open.where((w) => w._kept() != null).toList().indexOf(active!),
    });
    if (text == _keptAs) {
      await _writing;
      return _keptAs == text;
    }
    _keptAs = text;
    // One after the other: the last one stays.
    return _writing = _writing.then((_) async {
      try {
        await Core.slow({'op': 'set_setting', 'name': 'pages', 'value': jsonDecode(text)});
        return true;
      } on CoreError {
        _keptAs = null;
        return false;
      }
    });
  }

  Future<void> setKeeps(bool on) async {
    keeps = on;
    if (!on) held = [];
    changed();
    await Core.slow({'op': 'set_setting', 'name': 'keeps_pages', 'value': on});
    if (on) {
      await keepPages();
    } else {
      _keptAs = null;
      await _writing;
      await Core.slow({'op': 'set_setting', 'name': 'pages', 'value': null});
    }
  }

  /// Opens the pages of the last time. Only the one shown connects; the
  /// others when they are turned to.
  Future<void> restore() async {
    if (trouble != null || _restored) return;
    try {
      final k = keeps ? await Core.slow({'op': 'setting', 'name': 'pages'}) : null;
      final all = [
        if (k is Map)
          for (final p in (k['pages'] as List? ?? const [])) (p as Map).cast<String, Object?>(),
      ];
      final at = k is Map ? k['active'] as int? : null;
      for (final p in all) {
        // What another program wrote meanwhile, unless it was changed here.
        if (p['file'] is! String || p['was'] != null) continue;
        try {
          final r = await Core.slow({'op': 'open_sql', 'path': p['file']}) as Map<String, dynamic>;
          p['sql'] = (r['text'] as String).replaceAll('\r\n', '\n');
        } on CoreError {
          p.remove('file'); // gone: its text is not
        }
      }
      if (_disposed) return;
      try {
        await _readTasks(all);
      } on Object catch (e) {
        // What is written down stays as it is.
        fail?.call(tr('The alerts and scheduled jobs could not be read: {0}', [e is CoreError ? e.message : e]));
      }
      if (_disposed) return;
      final before = active;
      for (final (i, p) in all.indexed) {
        if (p['locked'] == true) {
          held.add(p);
          continue;
        }
        if (p['saved'] case final id? when !saved.any((c) => c.id == id)) continue;
        final w = _openKept(p, p['target'] as Map?);
        if (i == at && before == null) active = w;
      }
    } on Object catch (e) {
      // Not worth keeping the app from starting.
      fail?.call(tr('The pages of the last time could not be opened: {0}', [e is CoreError ? e.message : e]));
    }
    _restored = true;
    active?.wake();
    changed();
  }

  Workspace _openKept(Map<String, Object?> p, Map? target) {
    var t = target?.cast<String, Object?>();
    if (_inMemory(t) && t!['simulated'] != true) {
      t = {...t, 'path': ':memory:${DateTime.now().microsecondsSinceEpoch}'};
    }
    final w = _add(
      p['name'] as String,
      target: t,
      saved: p['saved'] as String?,
      branch: p['branch'] as String?,
      database: p['database'] as String?,
      asleep: true,
    );
    return w.._show(p);
  }

  /// Its address is connected again, now with its password: so its pages
  /// come back, the first of them on [w].
  void _give(Workspace w) {
    if (_places.any((p) => p.locked)) {
      if (w.linkState == 'ready' || w.linkState == 'busy') {
        _unlock(w);
      } else {
        w.whenReady(() => _unlock(w));
      }
    }
    if (held.isEmpty) return;
    final place = _placeOf(w.target);
    final own = held.where((p) => _placeOf((p['target'] as Map).cast()) == place).toList();
    if (own.isEmpty) return;
    held = [...held.where((p) => !own.contains(p))];
    final first = own.where((p) => p['branch'] == w._openedBranch && p['database'] == w._openedDatabase).firstOrNull;
    if (first != null) {
      own.remove(first);
      w._show(first);
    }
    for (final p in own) {
      _openKept({...p, 'saved': w._saved}, w._target);
    }
  }

  /// Those that wait for a password, by where they lead.
  List<List<Map<String, Object?>>> get heldPlaces {
    final by = <String, List<Map<String, Object?>>>{};
    for (final p in held) {
      (by[_placeOf((p['target'] as Map).cast())] ??= []).add(p);
    }
    return [...by.values];
  }

  void dropHeld(List<Map<String, Object?>> pages) {
    held = [...held.where((p) => !pages.contains(p))];
    changed();
    touch();
  }

  /// Every page's session is closed, properly where the server answers.
  Future<void> closeSessions() async {
    for (final j in copies) {
      j.stopping = true;
      Core.stopJob(j.id);
    }
    final from = DateTime.now();
    while (copies.isNotEmpty && DateTime.now().difference(from).inSeconds < 3) {
      await Future<void>.delayed(const Duration(milliseconds: 20));
    }
    watches.rest();
    final pages = [...open];
    open.clear();
    active = null;
    changed();
    // After the frame that stops showing them.
    await Future<void>.delayed(const Duration(milliseconds: 20));
    for (final w in pages) {
      w.dispose();
    }
    try {
      await Core.slow({'op': 'leave'});
    } on CoreError {
      // Nothing more can be done about it.
    }
  }

  /// Wakes the pages that are asleep, and waits a little for those: not for
  /// others, that may be on their way to a server that does not answer.
  Future<void> wakeAll() async {
    final woken = [
      for (final w in open)
        if (w.linkState == 'asleep') w,
    ];
    for (final w in woken) {
      w.wake();
    }
    final from = DateTime.now();
    while (woken.any((w) => w.linkState == 'connecting') && DateTime.now().difference(from).inMilliseconds < 1500) {
      await Future<void>.delayed(const Duration(milliseconds: 30));
    }
  }
}

extension KeptPage on Workspace {
  /// What is kept for its database, whichever page of it asks: its key.
  bool get passing => _inMemory(_target);
  String get keptUnder => [_saved ?? _placeOf(_target), ?_openedDatabase].join(' · ');

  /// What there is to keep of it; null: nothing.
  Map<String, Object?>? _kept() {
    final passing = _inMemory(target);
    if (tour != null || passing && sql.text.trim().isEmpty) return null;
    final (bare, enough) = _target == null ? (null, true) : _withoutSecrets(_target!);
    final s = sql.selection;
    final f = file;
    return {
      'name': _name,
      'saved': ?_saved,
      'target': ?bare,
      if (!enough) 'locked': true,
      'branch': ?_openedBranch,
      'database': ?_openedDatabase,
      'schema': ?_chosenSchema,
      'sql': sql.text,
      if (s.isValid) 'at': [s.baseOffset, s.extentOffset],
      if (f != null) ...{'file': f.path, 'crlf': f.crlf, if (edited) 'was': f.text},
      'query': ?query?.id,
      if (passing) ...{
        'watches': [for (final x in _app.watches.of(this)) x.json],
        'timed': [for (final x in _app.timed.of(this)) x.json],
      },
      'params': [
        for (final p in _given.values)
          if (p.said) p.json,
      ],
    };
  }

  /// Has what [p], from [_kept], tells.
  void _show(Map<String, Object?> p) {
    for (final j in p['params'] as List? ?? const []) {
      final q = QueryParam((j as Map).cast())..said = true;
      _given[q.name] = q;
    }
    final text = p['sql'] as String? ?? '';
    int within(Object? n) => (n as int).clamp(0, text.length);
    final at = p['at'] as List? ?? [text.length, text.length];
    sql.value = TextEditingValue(
      text: text,
      selection: TextSelection(baseOffset: within(at[0]), extentOffset: within(at[1])),
    );
    if (p['file'] case final String path) {
      file = SqlFile(path, p['was'] as String? ?? text, crlf: p['crlf'] == true);
    } else if (p['query'] case final String id) {
      query = _app.queries.where((q) => q.id == id).firstOrNull;
    }
    if (p['schema'] case final String s) chooseSchema(s);
    for (final x in passing ? p['watches'] as List? ?? const [] : const []) {
      _app.watches.add(Watch.from(asPlace, (x as Map).cast()));
    }
    for (final x in passing ? p['timed'] as List? ?? const [] : const []) {
      _app.timed.add(Timed.from(asPlace, (x as Map).cast()));
    }
  }

  /// Connects, if it was only put there at the start.
  void wake() {
    if (linkState != 'asleep') return;
    reconnect();
    link = {...link!, 'link': 'connecting'};
  }
}
