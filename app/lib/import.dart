// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

part of 'files.dart';

List<XTypeGroup> get _rowFiles => [
  XTypeGroup(label: tr('Rows'), extensions: ['csv', 'tsv', 'txt', 'tab', 'xlsx', 'xlsm', 'json', 'jsonl', 'ndjson']),
];

Map<String, String> get _types => {
  'text': tr('text'),
  'integer': tr('integer'),
  'bigint': tr('big integer'),
  'numeric': tr('number'),
  'double precision': tr('floating number'),
  'boolean': tr('yes or no'),
  'date': tr('date'),
  'timestamp': tr('date and time'),
  'timestamptz': tr('date, time and zone'),
  'uuid': 'UUID',
  'jsonb': 'JSON',
};

/// A column of the file: whether it is taken, and where to.
class _Taken {
  _Taken(this.at, Map<String, dynamic> j)
    : name = j['name'] as String,
      type = j['type_name'] as String,
      nulls = j['nulls'] as bool;
  final int at;
  final String name;
  final bool nulls;
  String type;
  bool on = true;
  bool key = false;
  late final to = TextEditingController(text: name);

  /// The column of a table that is there; null: none.
  String? into;
}

/// What of a file goes where; gives the order's `options` and `plan`.
class ImportForm extends StatefulWidget {
  const ImportForm(this.w, this.path, {super.key, this.table});
  final Workspace w;
  final String path;
  final DbTable? table;

  @override
  State<ImportForm> createState() => ImportFormState();
}

class ImportFormState extends State<ImportForm> {
  Map<String, Object?> _options = {};
  Map<String, dynamic>? looked;
  List<_Taken> _columns = [];
  late DbTable? _table = widget.table;
  late final _new = TextEditingController(
    text: _name(widget.path)
        .replaceFirst(RegExp(r'\.[^.]*$'), '')
        .toLowerCase()
        .replaceAll(RegExp(r'[^\p{L}\p{N}]+', unicode: true), '_'),
  );
  bool _emptied = false;
  String? _error;
  Job? _job;

  /// Only the schema in use can be written into from here.
  late final List<DbTable> _tables = [
    ...widget.w.tables.where((t) => t.schema.isEmpty),
    if (widget.table case final t? when t.schema.isNotEmpty) t,
  ];

  @override
  void initState() {
    super.initState();
    unawaited(_look());
  }

  @override
  void dispose() {
    if (_job case final j?) Core.stopJob(j.id);
    _new.dispose();
    for (final c in _columns) {
      c.to.dispose();
    }
    super.dispose();
  }

  Future<void> _look() async {
    if (_job case final j?) Core.stopJob(j.id);
    final job = _job = Job(tr('Looking'));
    setState(() {
      looked = null;
      _error = null;
    });
    try {
      final r = await Core.slow({
        'op': 'import_look',
        'path': widget.path,
        'options': _options,
        'job': job.id,
      }) as Map<String, dynamic>;
      if (!mounted || job != _job) return;
      _job = null;
      setState(() {
        looked = r;
        _options = (r['options'] as Map).cast();
        _columns = [for (final (i, c) in (r['columns'] as List).indexed) _Taken(i, c as Map<String, dynamic>)];
        // A key by its name, when each row has one.
        _columns.where((c) => c.name.toLowerCase() == 'id' && !c.nulls).firstOrNull?.key = true;
        _match();
      });
    } on CoreError catch (e) {
      if (!mounted || job != _job) return;
      _job = null;
      setState(() => _error = e.message);
    }
  }

  /// Columns of the same name go together; without any the same place does.
  void _match() {
    final t = _table;
    if (t == null) return;
    String plain(String s) => s.toLowerCase().replaceAll(RegExp(r'[\s_\-]+'), '');
    for (final c in _columns) {
      c.into = t.columns.where((x) => plain(x.name) == plain(c.name)).firstOrNull?.name;
    }
    if (_columns.every((c) => c.into == null) && _options['header'] != true) {
      for (final (i, c) in _columns.indexed) {
        c.into = t.columns.elementAtOrNull(i)?.name;
      }
    }
  }

  void _set(String name, Object? value) {
    _options = {..._options, name: value};
    // The numbers' way depends on it.
    if (name == 'separator') _options['decimal_comma'] = null;
    unawaited(_look());
  }

  List<(_Taken, String)> get _goes => [
    for (final c in _columns)
      if (_table == null ? c.on : c.into != null) (c, _table == null ? c.to.text.trim() : c.into!),
  ];

  String? get _why {
    final all = _goes;
    if (all.isEmpty) return tr('No column goes anywhere yet.');
    if (all.any((c) => c.$2.isEmpty)) return tr('A column has no name.');
    if ({for (final c in all) c.$2.toLowerCase()}.length < all.length) return tr('Two columns go to the same place.');
    if (_table == null && _new.text.trim().isEmpty) return tr('The new table needs a name.');
    if (_table == null && _tables.any((t) => t.name.toLowerCase() == _new.text.trim().toLowerCase())) {
      return tr('{0} is there already: choose it as the table, or another name.', [_new.text.trim()]);
    }
    return null;
  }

  void _done() => Navigator.pop(context, <String, Object?>{
    'options': _options,
    'plan': {
      'schema': _table?.schema ?? '',
      'table': _table?.name ?? _new.text.trim(),
      'new': _table == null,
      'emptied': _emptied,
      'columns': [
        for (final (c, to) in _goes) {'from': c.at, 'name': to, 'type_name': c.type},
      ],
      'names': [for (final c in _columns) c.name],
      'key': [
        if (_table == null)
          for (final (c, to) in _goes)
            if (c.key) to,
      ],
    },
  });

  Widget _column(_Taken c) {
    final t = Theme.of(context);
    final example = [
      for (final r in (looked!['sample'] as List).cast<List<dynamic>>())
        if (r[c.at] case final String v when v.trim().isNotEmpty) v.replaceAll('\n', '↵'),
    ].take(3).join(', ');
    final from = Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Text(c.name, maxLines: 1, overflow: TextOverflow.ellipsis),
        Text(
          example.isEmpty ? tr('nothing in it') : example,
          maxLines: 1,
          overflow: TextOverflow.ellipsis,
          style: TextStyle(fontSize: 11.5, color: t.colorScheme.outline),
        ),
      ],
    );
    const box = InputDecoration(isDense: true, border: OutlineInputBorder());
    if (_table case final table?) {
      return Padding(
        padding: const EdgeInsets.symmetric(vertical: 4),
        child: Row(
          children: [
            Expanded(child: from),
            const Padding(padding: EdgeInsets.symmetric(horizontal: 6), child: Icon(Icons.arrow_forward, size: 14)),
            Expanded(
              child: DropdownButtonFormField<String?>(
                key: ValueKey((c.at, c.into, table.name)),
                initialValue: c.into,
                isExpanded: true,
                decoration: box,
                items: [
                  DropdownMenuItem(
                    child: Text(tr('Left out'), style: TextStyle(color: t.colorScheme.outline)),
                  ),
                  for (final x in table.columns)
                    DropdownMenuItem(
                      value: x.name,
                      child: Text('${x.name} · ${x.type}', overflow: TextOverflow.ellipsis),
                    ),
                ],
                onChanged: (v) => setState(() => c.into = v),
              ),
            ),
          ],
        ),
      );
    }
    return Padding(
      padding: const EdgeInsets.symmetric(vertical: 4),
      child: Row(
        children: [
          Checkbox(value: c.on, onChanged: (v) => setState(() => c.on = v!)),
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                from,
                if (c.on) ...[
                  const SizedBox(height: 4),
                  Row(
                    children: [
                      Expanded(
                        child: TextField(controller: c.to, decoration: box, onChanged: (_) => setState(() {})),
                      ),
                      const SizedBox(width: 6),
                      Expanded(
                        child: DropdownButtonFormField<String>(
                          initialValue: c.type,
                          isExpanded: true,
                          decoration: box,
                          items: [
                            for (final e in _types.entries)
                              DropdownMenuItem(
                                value: e.key,
                                child: Text(e.value, overflow: TextOverflow.ellipsis),
                              ),
                          ],
                          onChanged: (v) => setState(() => c.type = v!),
                        ),
                      ),
                      IconButton(
                        tooltip: c.key ? tr('Part of the primary key') : tr('Make it the primary key'),
                        isSelected: c.key,
                        icon: const Icon(Icons.key_off_outlined, size: 16),
                        selectedIcon: Icon(Icons.key, size: 16, color: t.colorScheme.primary),
                        onPressed: () => setState(() => c.key = !c.key),
                      ),
                    ],
                  ),
                ],
              ],
            ),
          ),
        ],
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final l = looked;
    final kind = _options['kind'];
    final why = l == null ? null : _why;
    return _form(
      context,
      title: tr('Import {0}', [_name(widget.path)]),
      error: _error,
      yes: tr('Import'),
      onYes: l == null || why != null ? null : _done,
      parts: l == null
          ? null
          : [
              _hint(
                context,
                tr('{0} rows{1}. All of them go in or none.', [
                  count(l['rows'] as int),
                  l['whole'] == true ? '' : tr(' looked at, there are more'),
                ]),
              ),
              if (kind == 'xlsx' && (l['sheets'] as List).length > 1)
                _pick(tr('Sheet'), '${_options['sheet']}', {
                  for (final s in l['sheets'] as List) s as String: s,
                }, (v) => _set('sheet', v)),
              if (kind == 'csv') ...[
                _pick(tr('Between values'), '${_options['separator']}', {
                  ',': tr('Comma ( , )'),
                  ';': tr('Semicolon ( ; )'),
                  '\t': tr('Tab'),
                  '|': tr('Bar ( | )'),
                }, (v) => _set('separator', v)),
                _pick(tr('Encoding'), '${_options['encoding']}', {
                  for (final e in {
                    '${_options['encoding']}',
                    'utf-8',
                    'windows-1250',
                    'iso-8859-2',
                    'windows-1252',
                    'utf-16le',
                  })
                    e: e,
                }, (v) => _set('encoding', v)),
              ],
              if (kind != 'json')
                CheckboxListTile(
                  contentPadding: EdgeInsets.zero,
                  dense: true,
                  controlAffinity: ListTileControlAffinity.leading,
                  title: Text(tr('The first row has the columns’ names')),
                  value: _options['header'] == true,
                  onChanged: (v) => _set('header', v),
                ),
              if (kind == 'csv')
                CheckboxListTile(
                  contentPadding: EdgeInsets.zero,
                  dense: true,
                  controlAffinity: ListTileControlAffinity.leading,
                  title: Text(tr('Numbers have a decimal comma')),
                  value: _options['decimal_comma'] == true,
                  onChanged: (v) => _set('decimal_comma', v),
                ),
              _pick(
                tr('Into'),
                _table?.sql ?? '',
                {'': tr('A new table'), for (final t in _tables) t.sql: t.name},
                (v) => setState(() {
                  _table = _tables.where((t) => t.sql == v).firstOrNull;
                  _match();
                }),
              ),
              if (_table == null)
                Padding(
                  padding: const EdgeInsets.only(top: 12),
                  child: TextField(
                    controller: _new,
                    onChanged: (_) => setState(() {}),
                    decoration: InputDecoration(labelText: tr('Its name'), border: OutlineInputBorder()),
                  ),
                )
              else ...[
                CheckboxListTile(
                  contentPadding: EdgeInsets.zero,
                  dense: true,
                  controlAffinity: ListTileControlAffinity.leading,
                  title: Text(tr('Delete the rows it has first')),
                  value: _emptied,
                  onChanged: (v) => setState(() => _emptied = v!),
                ),
                if (_emptied) _hint(context, tr('They come back only if the import fails.'), strong: true),
              ],
              const SizedBox(height: 8),
              if (why != null) _hint(context, why, strong: true),
              for (final c in _columns) _column(c),
            ],
    );
  }
}

Future<void> showImport(BuildContext context, AppState app, Workspace w, {DbTable? table}) async {
  final f = await openFile(acceptedTypeGroups: _rowFiles);
  if (f != null && context.mounted) await askImport(context, app, w, f.path, table: table);
}

Future<void> askImport(BuildContext context, AppState app, Workspace w, String path, {DbTable? table}) async {
  final how = await showDialog<Map<String, Object?>>(
    context: context,
    builder: (_) => ImportForm(w, path, table: table),
  );
  if (how == null || !context.mounted) return;
  final name = (how['plan']! as Map)['table'];
  final r = await _work(context, app, w, tr('Importing {0}', [_name(path)]), {'op': 'import', 'path': path, ...how});
  if (r == null) return;
  if (!w.running && app.open.contains(w)) w.reconnect();
  final text = tr('{0} rows of {1} are in {2} now.', [count(r['rows'] as int), _name(path), name]);
  app.record(LogEntry(at: DateTime.now(), connection: w.title, outcome: 'done', message: text, rows: r['rows'] as int));
  if (!context.mounted) return;
  (r['notes'] as List).isEmpty ? say(context, text) : await _tell(context, tr('Imported'), '$text${_mind(r['notes'])}');
}
