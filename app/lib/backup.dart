// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

part of 'files.dart';

const _script = [
  XTypeGroup(label: 'SQL', extensions: ['sql', 'gz']),
];

/// A table by its schema (empty: the page's own) and name.
typedef TableId = (String, String);

/// What a backup is to have.
class BackupChoice {
  const BackupChoice({
    this.schemas = const [],
    this.tables,
    this.what = 'all',
    this.there = 'fail',
    this.packed = false,
  });

  /// Named in the file; none: the page's own, unnamed.
  final List<String> schemas;
  final List<TableId>? tables;
  final String what;
  final String there;
  final bool packed;

  Map<String, Object?> get json => {
    'schemas': schemas,
    'tables': tables == null ? null : _ids(tables!),
    'what': what,
    'there': there,
    'packed': packed,
  };
}

List<List<String>> _ids(Iterable<TableId> all) => [
  for (final (s, n) in all) [s, n],
];

Map<String, String> get _whats => {
  'all': tr('Structure and rows'),
  'structure': tr('Only the structure'),
  'rows': tr('Only the rows'),
};

Widget _pick(String label, String value, Map<String, String> all, void Function(String) onChanged) => Padding(
  padding: const EdgeInsets.only(top: 12),
  child: DropdownButtonFormField<String>(
    key: ValueKey('$label $value'),
    initialValue: value,
    isExpanded: true,
    decoration: InputDecoration(labelText: label, border: const OutlineInputBorder()),
    items: [
      for (final e in all.entries)
        DropdownMenuItem(
          value: e.key,
          child: Text(e.value, overflow: TextOverflow.ellipsis),
        ),
    ],
    onChanged: (v) => onChanged(v!),
  ),
);

Widget _hint(BuildContext context, String text, {bool strong = false}) => Padding(
  padding: const EdgeInsets.only(top: 6, bottom: 4),
  child: Text(
    text,
    style: TextStyle(
      fontSize: 12.5,
      color: strong ? Theme.of(context).colorScheme.error : Theme.of(context).colorScheme.onSurfaceVariant,
    ),
  ),
);

/// Tables to tick, by schema where there are several.
class _Ticks extends StatelessWidget {
  const _Ticks(this.all, this.chosen, this.onChanged, {this.about});
  final List<TableId> all;
  final Set<TableId> chosen;
  final VoidCallback onChanged;

  /// What is said of one: under it, and at its end.
  final (String?, String?) Function(TableId)? about;

  Widget _group(String title, List<TableId> of, {double left = 0}) {
    final n = of.where(chosen.contains).length;
    return CheckboxListTile(
      contentPadding: EdgeInsets.only(left: left),
      controlAffinity: ListTileControlAffinity.leading,
      dense: left > 0,
      tristate: true,
      title: Text(title),
      value: n == of.length ? true : (n == 0 ? false : null),
      onChanged: of.isEmpty
          ? null
          : (_) {
              n == of.length ? chosen.removeAll(of) : chosen.addAll(of);
              onChanged();
            },
    );
  }

  @override
  Widget build(BuildContext context) {
    final schemas = {for (final (s, _) in all) s};
    final named = schemas.length > 1 || schemas.any((s) => s.isNotEmpty);
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        _group(tr('{0} of {1} tables', [count(all.where(chosen.contains).length), count(all.length)]), all),
        for (final s in schemas) ...[
          if (named) _group(s, [...all.where((t) => t.$1 == s)], left: 20),
          for (final t in all.where((t) => t.$1 == s))
            Builder(
              builder: (context) {
                final (under, end) = about?.call(t) ?? (null, null);
                return CheckboxListTile(
                  contentPadding: EdgeInsets.only(left: named ? 40 : 20),
                  controlAffinity: ListTileControlAffinity.leading,
                  dense: true,
                  title: Text(t.$2),
                  subtitle: under == null ? null : Text(under),
                  secondary: end == null ? null : Text(end),
                  value: chosen.contains(t),
                  onChanged: (v) {
                    v! ? chosen.add(t) : chosen.remove(t);
                    onChanged();
                  },
                );
              },
            ),
        ],
      ],
    );
  }
}

/// The frame both forms have.
Widget _form(
  BuildContext context, {
  required String title,
  required List<Widget>? parts,
  required String? error,
  required String yes,
  required VoidCallback? onYes,
}) {
  final t = Theme.of(context);
  return Dialog(
    insetPadding: const EdgeInsets.all(16),
    child: ConstrainedBox(
      constraints: const BoxConstraints(maxWidth: 520, maxHeight: 680),
      child: Padding(
        padding: const EdgeInsets.all(20),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Text(title, style: t.textTheme.titleLarge, maxLines: 2, overflow: TextOverflow.ellipsis),
            const SizedBox(height: 4),
            Expanded(
              child: error != null
                  ? SingleChildScrollView(
                      child: SelectableText(error, style: TextStyle(color: t.colorScheme.error)),
                    )
                  : parts == null
                  ? const Center(child: CircularProgressIndicator())
                  : ListView(children: parts),
            ),
            const SizedBox(height: 12),
            OverflowBar(
              alignment: MainAxisAlignment.end,
              spacing: 8,
              children: [
                TextButton(onPressed: () => Navigator.pop(context), child: Text(tr('Cancel'))),
                FilledButton(onPressed: onYes, child: Text(yes)),
              ],
            ),
          ],
        ),
      ),
    ),
  );
}

Map<String, Object?> _on(Workspace w) => {'conn': w.conn, 'schema': w.schemas.isEmpty ? '' : w.schema};

/// Gives the [BackupChoice].
class BackupForm extends StatefulWidget {
  const BackupForm(this.w, {super.key});
  final Workspace w;

  @override
  State<BackupForm> createState() => _BackupFormState();
}

class _BackupFormState extends State<BackupForm> {
  late final bool _can = widget.w.design?['several_schemas'] == true && widget.w.schemas.isNotEmpty;
  bool _several = false;
  List<TableId>? _all;
  final Set<TableId> _chosen = {};
  String _what = 'all';
  String _there = 'fail';
  bool _packed = false;
  String? _error;

  @override
  void initState() {
    super.initState();
    unawaited(_load());
  }

  Future<void> _load() async {
    final several = _several;
    setState(() => _all = null);
    try {
      final r = await Core.slow({
        'op': 'backup_tables',
        ..._on(widget.w),
        'schemas': several ? widget.w.schemas : const <String>[],
      }) as List;
      if (!mounted || several != _several) return;
      setState(() {
        _all = [
          for (final [String s, List<dynamic> names] in r.cast<List<dynamic>>())
            for (final n in names) (s, n as String),
        ];
        _chosen
          ..clear()
          ..addAll(_all!);
      });
    } on CoreError catch (e) {
      if (mounted) setState(() => _error = e.message);
    }
  }

  void _done() {
    final whole = _chosen.length == _all!.length;
    Navigator.pop(
      context,
      BackupChoice(
        schemas: _several
            ? [
                for (final s in widget.w.schemas)
                  if (_chosen.any((t) => t.$1 == s)) s,
              ]
            : const [],
        tables: whole ? null : [..._all!.where(_chosen.contains)],
        what: _what,
        there: _what == 'rows' ? 'fail' : _there,
        packed: _packed,
      ),
    );
  }

  @override
  Widget build(BuildContext context) => _form(
    context,
    title: tr('Back up “{0}”', [widget.w.title]),
    error: _error,
    yes: tr('Choose the file…'),
    onYes: _chosen.isEmpty || _all == null ? null : _done,
    parts: _all == null
        ? null
        : [
            if (_can)
              _pick(
                tr('From'),
                _several ? 'all' : 'one',
                {
                  'one': tr('The schema {0}', [widget.w.schema]),
                  'all': tr('The whole database, or some of its schemas'),
                },
                (v) {
                  _several = v == 'all';
                  unawaited(_load());
                },
              ),
            if (_can)
              _hint(
                context,
                _several
                    ? tr('The file names its schemas, and is loaded into the same ones.')
                    : tr('The file does not name the schema, so it can be loaded into any.'),
              ),
            _pick(tr('What'), _what, _whats, (v) => setState(() => _what = v)),
            if (_what != 'rows') ...[
              _pick(tr('The file makes each table'), _there, {
                'fail': tr('CREATE: fails if it is there'),
                'keep': tr('Only if it is not there'),
                'replace': tr('Again: it is dropped first if it is there'),
              }, (v) => setState(() => _there = v)),
              _hint(context, switch (_there) {
                'keep' when _what == 'all' => tr(
                  'This is for running the file elsewhere. A table that is there is kept as it is, and the rows are still added to it: those with the same keys fail.',
                ),
                'keep' => tr(
                  'This is for running the file elsewhere. A table that is there is kept as it is, even if it differs.',
                ),
                'replace' => tr('Whoever runs the file loses the rows of the tables that are there.'),
                _ => tr('When it is loaded here you can still choose what to do with tables that are there.'),
              }, strong: _there == 'replace'),
            ],
            CheckboxListTile(
              contentPadding: EdgeInsets.zero,
              controlAffinity: ListTileControlAffinity.leading,
              title: Text(tr('Compressed (.sql.gz)')),
              value: _packed,
              onChanged: (v) => setState(() => _packed = v!),
            ),
            _hint(
              context,
              tr('The file is not encrypted: keep it where only those may read it who may read the database.'),
            ),
            _Ticks(_all!, _chosen, () => setState(() {})),
          ],
  );
}

/// Asks what goes into the backup, and where.
Future<void> showBackup(BuildContext context, AppState app, Workspace w) async {
  final choice = await showDialog<BackupChoice>(context: context, builder: (_) => BackupForm(w));
  if (choice == null) return;
  final folder = app.export.folder;
  final place = await getSaveLocation(
    initialDirectory: folder,
    suggestedName: freeName(folder, w, choice.packed ? 'sql.gz' : 'sql'),
    acceptedTypeGroups: choice.packed
        ? [
            XTypeGroup(label: tr('Compressed SQL'), extensions: ['gz']),
          ]
        : _sql,
  );
  if (place != null && context.mounted) await backupTo(context, app, w, place.path, choice: choice);
}

Future<void> backupTo(
  BuildContext context,
  AppState app,
  Workspace w,
  String path, {
  BackupChoice choice = const BackupChoice(),
}) async {
  final of = choice.schemas.isNotEmpty ? choice.schemas.join(', ') : w.schema;
  final r = await _work(context, app, w, tr('Backing up {0}', [w.title]), {
    'op': 'backup',
    'path': path,
    'choice': choice.json,
    'of': '${w.address}${of.isEmpty ? '' : ', $of'}, ${DateTime.now().toIso8601String().substring(0, 19)}',
  });
  if (r == null) return;
  final what = tr('{0} tables, {1}, {2}', [
    count(r['tables'] as int),
    choice.what == 'structure' ? tr('without rows') : tr('{0} rows', [count(r['rows'] as int)]),
    size(r['bytes'] as int),
  ]);
  app.record(
    LogEntry(
      at: DateTime.now(),
      connection: w.title,
      outcome: 'done',
      message: tr('Backed up into {0}: {1}', [path, what]),
      rows: r['rows'] as int,
    ),
  );
  if (!context.mounted) return;
  await _tell(context, tr('Backed up'), '$what\n$path${_mind(r['notes'])}');
}

String _mind(dynamic notes) => (notes as List).isEmpty ? '' : tr('\n\nMind that:\n• {0}', [notes.join('\n• ')]);

Future<void> showRunFile(BuildContext context, AppState app, Workspace w) async {
  final f = await openFile(acceptedTypeGroups: _script);
  if (f != null && context.mounted) await askRunFile(context, app, w, f.path);
}

/// What to load of a backup, and how: the order's `how`.
class RestoreForm extends StatefulWidget {
  const RestoreForm(this.w, this.path, this.looked, {super.key});
  final Workspace w;
  final String path;
  final Map<String, dynamic> looked;

  @override
  State<RestoreForm> createState() => _RestoreFormState();
}

class _RestoreFormState extends State<RestoreForm> {
  late final Map<TableId, Map<String, dynamic>> _all = {
    for (final t in (widget.looked['tables'] as List).cast<Map<String, dynamic>>())
      (t['schema'] as String, t['name'] as String): t,
  };
  late final Set<TableId> _chosen = {..._all.keys};
  late final String _has = (widget.looked['about'] as Map)['what'] as String;
  late String _what = _has;
  String _there = 'stop';
  bool _looking = false;

  bool _met(TableId t) => _all[t]!['there'] == true;

  /// Why it cannot be loaded so.
  String? get _why {
    final met = _chosen.where(_met).length;
    if (_what == 'rows') {
      final gone = _chosen.length - met;
      return gone == 0 ? null : tr('Rows need their table: {0} of those chosen are not there.', [count(gone)]);
    }
    return met > 0 && _there == 'stop'
        ? tr('{0} of the chosen tables are there already: say what to do.', [count(met)])
        : null;
  }

  Future<void> _done() async {
    final drops = [if (_what != 'rows' && _there == 'replace') ..._chosen.where(_met)];
    if (drops.isNotEmpty) {
      setState(() => _looking = true);
      List<String> lost;
      try {
        lost = (await Core.slow({'op': 'losing', ..._on(widget.w), 'path': widget.path, 'tables': _ids(drops)}) as List)
            .cast();
      } on CoreError catch (e) {
        if (!mounted) return;
        setState(() => _looking = false);
        return say(context, e.message);
      }
      if (!mounted) return;
      setState(() => _looking = false);
      final yes = await _ask(
        context,
        tr('Drop {0}?', [
          drops.length == 1 ? drops.single.$2 : tr('{0} tables', [count(drops.length)]),
        ]),
        tr('This is lost, and the backup’s tables take their place:\n\n• {0}\n\n{1}', [
          lost.join('\n• '),
          widget.w.design?['together'] == true
              ? tr('If the backup fails to load, all of it stays as it is now.')
              : tr('If the backup fails to load they are lost all the same: this database cannot take it back.'),
        ]),
        [(tr('Drop and load'), true)],
      );
      if (yes != true || !mounted) return;
    }
    Navigator.pop(context, <String, Object?>{
      'tables': _chosen.length == _all.length ? null : _ids(_all.keys.where(_chosen.contains)),
      'what': _what,
      'there': _what == 'rows' ? 'add' : _there,
    });
  }

  @override
  Widget build(BuildContext context) {
    final w = widget.w;
    final schemas = ((widget.looked['about'] as Map)['schemas'] as List).cast<String>();
    final met = _chosen.any(_met);
    final why = _why;
    return _form(
      context,
      title: tr('Load {0}', [_name(widget.path)]),
      error: null,
      yes: tr('Load'),
      onYes: _chosen.isEmpty || why != null || _looking ? null : _done,
      parts: [
        _hint(
          context,
          tr('Into “{0}”{1}. {2}', [
            w.title,
            schemas.isNotEmpty
                ? tr(', the schemas {0}', [schemas.join(', ')])
                : w.schema.isEmpty
                ? ''
                : tr(', schema {0}', [w.schema]),
            w.design?['together'] == true
                ? tr('If a statement fails, none of it stays.')
                : tr('If a statement fails, those before it stay: this database cannot take them back.'),
          ]),
        ),
        _pick(tr('What'), _what, {
          for (final e in _whats.entries)
            if (_has == 'all' || _has == e.key) e.key: e.value,
        }, (v) => setState(() => _what = v)),
        if (met && _what != 'rows') ...[
          _pick(tr('Tables that are there already'), _there, {
            'stop': tr('Load nothing'),
            'skip': tr('Leave them as they are'),
            if (_what == 'all') 'add': tr('Add the rows to theirs'),
            'replace': tr('Drop them and make them again'),
          }, (v) => setState(() => _there = v)),
          if (_there == 'add')
            _hint(context, tr('A row whose key is there already makes it fail: no row there is changed.')),
          if (_there == 'replace') _hint(context, tr('You are shown what would be lost before it is.'), strong: true),
        ],
        if (why != null) _hint(context, why, strong: true),
        _Ticks(
          _all.keys.toList(),
          _chosen,
          () => setState(() {}),
          about: (t) {
            final x = _all[t]!;
            final differs = (x['differs'] as List).cast<String>();
            return (
              !_met(t)
                  ? null
                  : [
                      tr('Already there'),
                      if (differs.isNotEmpty) tr('not alike: {0}', [differs.join('; ')]),
                    ].join(', '),
              x['rows'] == null ? null : tr('{0} rows', [count(x['rows'] as int)]),
            );
          },
        ),
      ],
    );
  }
}

/// Asks how to load a backup, or says what would happen, then does it.
Future<void> askRunFile(BuildContext context, AppState app, Workspace w, String path) async {
  String? whose;
  Map<String, dynamic>? looked;
  try {
    whose = await Core.slow({'op': 'whose_backup', 'path': path}) as String?;
    if (whose != null && whose == w.design?['kind']) {
      looked = await Core.slow({'op': 'look_backup', ..._on(w), 'path': path}) as Map<String, dynamic>?;
    }
  } on CoreError catch (e) {
    if (context.mounted) say(context, e.message);
    return;
  }
  if (!context.mounted) return;
  if (looked case final looked?) {
    final how = await showDialog<Map<String, Object?>>(context: context, builder: (_) => RestoreForm(w, path, looked));
    if (how != null && context.mounted) await restoreFile(context, app, w, path, how);
    return;
  }
  final other = whose != null && whose != w.design?['kind'];
  var goOn = false;
  final yes = await showDialog<bool>(
    context: context,
    builder: (context) => StatefulBuilder(
      builder: (context, set) => AlertDialog(
        scrollable: true,
        constraints: const BoxConstraints(minWidth: 280, maxWidth: 480),
        title: Text(whose == null ? tr('Run {0}?', [_name(path)]) : tr('Load this backup?')),
        content: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Text(
              tr('All of {0} is run on “{1}”{2}.\n\n{3}{4}', [
                _name(path),
                w.title,
                w.schema.isEmpty ? '' : tr(', schema {0}', [w.schema]),
                goOn
                    ? tr(
                        'Each statement is run by itself: those that fail are passed over and told at the end, the others stay.',
                      )
                    : w.design?['together'] == true
                    ? tr('If a statement fails, none of it stays.')
                    : tr('If a statement fails, those before it stay: this database cannot take them back.'),
                other
                    ? tr(
                        '\n\nThe backup is of another kind of database ({0}). It will probably fail: copy the tables instead.',
                        [whose],
                      )
                    : '',
              ]),
            ),
            const SizedBox(height: 8),
            CheckboxListTile(
              contentPadding: EdgeInsets.zero,
              controlAffinity: ListTileControlAffinity.leading,
              title: Text(tr('Go on after errors')),
              value: goOn,
              onChanged: (v) => set(() => goOn = v!),
            ),
          ],
        ),
        actions: [
          TextButton(onPressed: () => Navigator.pop(context), child: Text(tr('Cancel'))),
          FilledButton(
            onPressed: () => Navigator.pop(context, true),
            child: Text(whose == null ? tr('Run') : tr('Load')),
          ),
        ],
      ),
    ),
  );
  if (yes == true && context.mounted) await runFile(context, app, w, path, goOn: goOn);
}

Future<void> runFile(BuildContext context, AppState app, Workspace w, String path, {bool goOn = false}) =>
    _run(context, app, w, path, tr('Running'), {'op': 'run_file', 'go_on': goOn});

/// Loads a backup as [how] says: `tables`, `what`, `there`.
Future<void> restoreFile(BuildContext context, AppState app, Workspace w, String path, Map<String, Object?> how) =>
    _run(context, app, w, path, tr('Loading'), {'op': 'restore', 'how': how});

Future<void> _run(
  BuildContext context,
  AppState app,
  Workspace w,
  String path,
  String doing,
  Map<String, Object?> order,
) async {
  final name = _name(path);
  final r = await _work(context, app, w, '$doing $name', {...order, 'path': path});
  if (r == null) return;
  if (!w.running && app.open.contains(w)) w.reconnect();
  final n = tr('{0} statements', [count(r['statements'] as int)]);
  final e = r['error'] as Map<String, dynamic>?;
  final undone = r['undone'] == true;
  final failed = r['failed'] as int;
  app.record(
    LogEntry(
      at: DateTime.now(),
      connection: w.title,
      outcome: e == null && failed == 0 ? 'done' : 'failed',
      message: e != null
          ? tr('{0}, line {1}: {2}', [name, r['line'], e['message']])
          : tr('{0}: {1}{2}', [
              name,
              n,
              failed == 0 ? '' : tr(', {0} failed', [count(failed)]),
            ]),
    ),
  );
  if (!context.mounted) return;
  if (e != null) {
    return _tell(
      context,
      r['line'] == 0 ? tr('Not loaded') : tr('Failed at line {0}', [r['line']]),
      '${e['message']}\n\n${r['at']}\n\n'
      '${undone ? tr('Nothing of the file stayed.') : tr('The {0} before it are in effect.', [n])}',
    );
  }
  if (failed > 0) {
    final all = (r['failures'] as List).cast<Map<String, dynamic>>();
    return _tell(
      context,
      tr('{0} statements failed', [count(failed)]),
      tr('{0} were run. These failed{1}:\n\n{2}', [
        n,
        failed > all.length ? tr(' (the first {0})', [all.length]) : '',
        [
          for (final f in all) tr('Line {0}: {1}\n{2}', [f['line'], f['message'], f['at']]),
        ].join('\n\n'),
      ]),
    );
  }
  if ((r['notes'] as List).isNotEmpty) {
    return _tell(context, tr('Loaded'), tr('{0}: {1} run.{2}', [name, n, _mind(r['notes'])]));
  }
  say(context, tr('{0}: {1} run.', [name, n]));
}
