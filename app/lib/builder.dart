// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

/// A query put together with the mouse: tables on the paper, joined by their
/// relations or by drawing one column to another; what is shown, summed up,
/// sorted and asked for beside them. The core writes the SQL.
part of 'diagram.dart';

/// What has been chosen so far. Tables are known by their places in the list,
/// as the same one can be there twice.
class Asked {
  final List<({DbTable table, _Place at})> tables = [];

  /// As the core reads them (`building.rs`).
  final List<Json> joins = [], fields = [], conditions = [];
  bool any = false, distinct = false;
  int? most;

  Json get json => {
    'tables': [
      for (final t in tables) {'schema': t.table.schema, 'table': t.table.name},
    ],
    'joins': joins,
    'fields': fields,
    'conditions': conditions,
    'any': any,
    'distinct': distinct,
    'most': most,
  };

  /// Told apart from the same one before it.
  String name(int i) {
    final path = tables[i].table.path;
    final n = tables.take(i + 1).where((t) => t.table.path == path).length;
    return n == 1 ? path : '$path ($n)';
  }

  void remove(int i) {
    tables.removeAt(i);
    joins.removeWhere((j) => j['from'] == i || j['to'] == i);
    for (final all in [fields, conditions]) {
      all.removeWhere((f) => f['table'] == i);
      for (final f in all) {
        if (f['table'] as int > i) f['table'] = (f['table'] as int) - 1;
      }
    }
    for (final j in joins) {
      for (final k in const ['from', 'to']) {
        if (j[k] as int > i) j[k] = (j[k] as int) - 1;
      }
    }
  }

  void relate(int from, String column, int to, String other) {
    final both = joins.where((j) => {j['from'], j['to']}.containsAll([from, to]));
    if (both.firstOrNull case final j?) {
      final pair = j['from'] == from ? [column, other] : [other, column];
      final on = j['on'] as List;
      if (!on.any((p) => listEquals((p as List).cast<String>(), pair))) on.add(pair);
    } else {
      joins.add({
        'from': from,
        'to': to,
        'keep': 'inner',
        'on': [
          [column, other],
        ],
      });
    }
  }
}

class _Place {
  Offset offset = Offset.zero;
}

const _made = ['itself', 'count', 'count_distinct', 'sum', 'avg', 'min', 'max'];
String _madeName(String m) => switch (m) {
  'count' => tr('How many'),
  'count_distinct' => tr('How many different'),
  'sum' => tr('Sum'),
  'avg' => tr('Average'),
  'min' => tr('Smallest'),
  'max' => tr('Largest'),
  _ => tr('As it is'),
};

const _is = [
  'same',
  'not',
  'less',
  'at_most',
  'more',
  'at_least',
  'between',
  'one_of',
  'has',
  'starts',
  'ends',
  'empty',
  'given',
];
String _isName(String i) => switch (i) {
  'same' => tr('is'),
  'not' => tr('is not'),
  'less' => tr('is less than'),
  'at_most' => tr('is at most'),
  'more' => tr('is more than'),
  'at_least' => tr('is at least'),
  'between' => tr('is between'),
  'one_of' => tr('is one of'),
  'has' => tr('has in it'),
  'starts' => tr('starts with'),
  'ends' => tr('ends with'),
  'empty' => tr('is not given (NULL)'),
  _ => tr('is given'),
};

class BuilderPage extends StatefulWidget {
  const BuilderPage(this.app, this.w, {super.key});
  final AppState app;
  final Workspace w;

  static Future<void> show(BuildContext context, AppState app, Workspace w) =>
      Navigator.of(context).push(MaterialPageRoute<void>(builder: (_) => BuilderPage(app, w)));

  @override
  State<BuilderPage> createState() => BuilderPageState();
}

class BuilderPageState extends State<BuilderPage> with _Paper {
  /// As it was left, for as long as the connection is open.
  static final _kept = Expando<Asked>();

  late Asked asked = _kept[widget.w] ??= Asked();
  int? line;
  ({int table, String column})? _pulled;
  Offset _at = Offset.zero;
  String sql = '';
  String? wrong;
  late final _most = TextEditingController(text: asked.most?.toString() ?? '');

  @override
  void initState() {
    super.initState();
    _draw();
  }

  @override
  void dispose() {
    _most.dispose();
    drawing?.forget();
    super.dispose();
  }

  void change(void Function() f) => setState(() {
    f();
    _draw();
  });

  void _draw() {
    drawing?.forget();
    drawing = Drawing(
      [
        for (final (i, t) in asked.tables.indexed)
          DiagramTable(
            DbTable({'name': asked.name(i), 'schema': '', 'sql': '', 'columns': <Object>[], 'kind': t.table.kind}),
            [for (final c in t.table.columns) (name: c.name, type: c.type, key: c.key, refers: false)],
          )..place = t.at.offset,
      ],
      [
        for (final j in asked.joins)
          (
            from: j['from'] as int,
            to: j['to'] as int,
            columns: [for (final p in j['on'] as List) (p as List)[0] as String],
            toColumns: [for (final p in j['on'] as List) (p as List)[1] as String],
            one: false,
            reads: false,
          ),
      ],
    )..measure();
    if (asked.tables.isEmpty) {
      sql = '';
      wrong = null;
      return;
    }
    try {
      sql = Core.ask({'op': 'query_text', 'conn': widget.w.conn, 'query': asked.json}) as String;
      wrong = null;
    } on CoreError catch (e) {
      wrong = e.message;
    }
  }

  // --------------------------------------------------------------- the tables

  Future<void> choose() async {
    final all = widget.w.tables;
    if (all.isEmpty) return say(context, tr('The database has no tables yet.'));
    final names = await showDialog<Set<String>>(
      context: context,
      builder: (_) => _Choose(
        [for (final t in all) t.path],
        all: false,
        views: {
          for (final t in all)
            if (t.isView) t.path,
        },
      ),
    );
    if (names == null || !mounted) return;
    add([
      for (final t in all)
        if (names.contains(t.path)) t,
    ]);
  }

  /// Joined with those here by the relations between them.
  void add(Iterable<DbTable> all) => change(() {
    for (final t in all) {
      final bounds = drawing!.bounds;
      asked.tables.add((
        table: t,
        at: _Place()..offset = asked.tables.isEmpty ? Offset.zero : Offset(bounds.right + 50, bounds.top + 24),
      ));
      final got = Core.ask({
        'op': 'query_joins',
        'conn': widget.w.conn,
        'tables': asked.json['tables'],
        'at': asked.tables.length - 1,
      });
      asked.joins.addAll((got as List).cast<Json>());
      _draw();
      _besideIts(asked.tables.length - 1);
    }
    _fit = true;
  });

  /// To the table that it is joined with, where there is room: a line that
  /// passed behind a third would seem to be that one's.
  void _besideIts(int i) {
    final all = drawing!.tables, me = all[i];
    final j = asked.joins.where((j) => j['from'] == i || j['to'] == i).firstOrNull;
    if (j == null) return;
    final its = all[(j['from'] == i ? j['to'] : j['from']) as int].rect;
    for (final to in [
      Offset(its.right + 80, its.top),
      Offset(its.left, its.bottom + 60),
      Offset(its.left - me.size.width - 80, its.top),
      Offset(its.left, its.top - me.size.height - 60),
    ]) {
      final room = (to & me.size).inflate(30);
      if (all.any((t) => t != me && t.rect.overlaps(room))) continue;
      asked.tables[i].at.offset = to;
      return _draw();
    }
  }

  void _remove(int i) => change(() {
    asked.remove(i);
    _chosen = line = null;
  });

  Json? fieldOf(int table, String column) =>
      asked.fields.where((f) => f['table'] == table && f['column'] == column).firstOrNull;

  static const _paperKey = ValueKey('the paper of a query');

  /// For tests: the paper itself, and where on it a place is seen.
  @visibleForTesting
  bool isPaper(Widget x) => x.key == _paperKey;
  @visibleForTesting
  Offset onScreen(Offset world) => (world - _origin) * _scale;

  /// Shown, or no longer.
  void toggle(int table, String column) => change(() {
    final f = fieldOf(table, column);
    f == null ? asked.fields.add({'table': table, 'column': column, 'made': 'itself'}) : asked.fields.remove(f);
  });

  void _tap(Offset p) {
    final hit = _hit(p);
    final column = hit == null ? null : _fieldAt(hit, _world(p));
    if (hit != null && column != null && _scale >= 0.4) {
      _chosen = line = null;
      return toggle(hit, column);
    }
    setState(() {
      _chosen = hit;
      line = hit == null ? _lineAt(_world(p)) : null;
    });
  }

  void _start(ScaleStartDetails e) {
    _last = _at = e.localFocalPoint;
    _from = _scale;
    _held = _pulled = null;
    if (e.pointerCount != 1 || e.kind == PointerDeviceKind.trackpad) return;
    final i = _hit(e.localFocalPoint);
    if (i == null) return;
    final column = e.kind == PointerDeviceKind.touch ? null : _fieldAt(i, _world(e.localFocalPoint));
    if (column != null && _scale >= 0.4) {
      setState(() => _pulled = (table: i, column: column));
    } else {
      _held = drawing!.tables[i];
    }
  }

  void _move(ScaleUpdateDetails e) {
    if (_pulled != null && e.pointerCount == 1) return setState(() => _at = e.localFocalPoint);
    _pulled = null;
    _slide(e);
    if (_held case final h?) asked.tables[drawing!.tables.indexOf(h)].at.offset = h.place;
  }

  void _end(ScaleEndDetails _) {
    _held = null;
    final from = _pulled;
    if (from == null) return;
    setState(() => _pulled = null);
    final hit = _hit(_at);
    if (hit == null) return;
    final column = _fieldAt(hit, _world(_at));
    if (hit == from.table) {
      // Let go where it was taken: a tap that shook.
      if (column == from.column) toggle(hit, from.column);
      return;
    }
    if (column == null) return say(context, tr('Drop it on a field of {0}.', [asked.name(hit)]));
    change(() => asked.relate(from.table, from.column, hit, column));
  }

  // ------------------------------------------------------------- the choices

  Future<void> condition([Json? of]) async {
    final made = await showDialog<Json>(context: context, builder: (_) => _ConditionForm(asked, of));
    if (made == null || !mounted) return;
    change(() {
      final i = of == null ? -1 : asked.conditions.indexOf(of);
      i < 0 ? asked.conditions.add(made) : asked.conditions[i] = made;
    });
  }

  String _said(Json f) {
    final (table, column) = (asked.name(f['table'] as int), f['column'] as String? ?? '');
    if (column.isEmpty) return tr('Rows');
    return asked.tables.length == 1 ? column : '$table.$column';
  }

  String _condition(Json c) {
    final made = c['made'] as String? ?? 'itself', column = c['column'] as String? ?? '';
    return [
      if (made != 'itself' && column.isNotEmpty) '${_madeName(made)}:',
      _said(c),
      _isName(c['is'] as String),
      if (!const ['empty', 'given'].contains(c['is'])) c['value'],
      if (c['is'] == 'between') '– ${c['to']}',
    ].join(' ');
  }

  Widget _field(int i, ColorScheme c) {
    final f = asked.fields[i], made = f['made'] as String, sort = f['sort'] as String?, hidden = f['hidden'] == true;
    return ListTile(
      key: ObjectKey(f),
      dense: true,
      contentPadding: const EdgeInsets.only(left: 12),
      leading: ReorderableDragStartListener(
        index: i,
        child: Tooltip(message: tr('Drag it to its place'), child: const Icon(Icons.drag_indicator, size: 18)),
      ),
      title: Text(
        _said(f),
        overflow: TextOverflow.ellipsis,
        style: hidden ? TextStyle(color: c.outline) : null,
      ),
      subtitle: (f['column'] as String? ?? '').isEmpty
          ? Text(_madeName('count'))
          : Align(
              alignment: Alignment.centerLeft,
              child: PopupMenuButton<String>(
                tooltip: tr('What is made of its values'),
                onSelected: (m) => change(() => f['made'] = m),
                itemBuilder: (_) => [for (final m in _made) PopupMenuItem(value: m, child: Text(_madeName(m)))],
                child: Padding(
                  padding: const EdgeInsets.symmetric(vertical: 4),
                  child: Text('${_madeName(made)} ▾', style: TextStyle(color: c.primary)),
                ),
              ),
            ),
      trailing: Row(
        mainAxisSize: MainAxisSize.min,
        children: [
          IconButton(
            tooltip: switch (sort) {
              null => tr('Not sorted by it'),
              'up' => tr('Smallest first'),
              _ => tr('Largest first'),
            },
            icon: Icon(switch (sort) {
              null => Icons.swap_vert,
              'up' => Icons.arrow_upward,
              _ => Icons.arrow_downward,
            }, size: 18),
            color: sort == null ? c.outline : c.primary,
            onPressed: () => change(
              () => f['sort'] = switch (sort) {
                null => 'up',
                'up' => 'down',
                _ => null,
              },
            ),
          ),
          IconButton(
            tooltip: hidden ? tr('Show it in the result') : tr('Leave it out of the result'),
            icon: Icon(hidden ? Icons.visibility_off_outlined : Icons.visibility_outlined, size: 18),
            onPressed: () => change(() => f['hidden'] = !hidden),
          ),
          IconButton(
            tooltip: tr('Remove'),
            icon: const Icon(Icons.close, size: 18),
            onPressed: () => change(() => asked.fields.removeAt(i)),
          ),
        ],
      ),
    );
  }

  Widget _choices(ThemeData t) {
    final c = t.colorScheme;
    return CustomScrollView(
      slivers: [
        SliverPadding(
          padding: const EdgeInsets.fromLTRB(12, 12, 12, 0),
          sliver: SliverList.list(
            children: [
              Text(tr('What is shown'), style: t.textTheme.titleSmall),
              if (asked.fields.isEmpty) Hint(tr('Every column. Tap those you want in the tables.')),
            ],
          ),
        ),
        SliverReorderableList(
          itemCount: asked.fields.length,
          itemBuilder: (_, i) => Material(key: ObjectKey(asked.fields[i]), child: _field(i, c)),
          onReorderItem: (from, to) => change(() => asked.fields.insert(to, asked.fields.removeAt(from))),
        ),
        SliverPadding(
          padding: const EdgeInsets.fromLTRB(12, 0, 12, 12),
          sliver: SliverList.list(
            children: [
              Align(
                alignment: Alignment.centerLeft,
                child: TextButton.icon(
                  icon: const Icon(Icons.tag, size: 18),
                  label: Text(tr('How many rows')),
                  onPressed: asked.tables.isEmpty
                      ? null
                      : () => change(() => asked.fields.add({'table': 0, 'column': '', 'made': 'count'})),
                ),
              ),
              const Divider(),
              Text(tr('Which rows'), style: t.textTheme.titleSmall),
              if (asked.conditions.isEmpty) Hint(tr('All of them.')),
              if (asked.conditions.length > 1)
                Padding(
                  padding: const EdgeInsets.only(top: 8),
                  child: SegmentedButton<bool>(
                    showSelectedIcon: false,
                    segments: [
                      ButtonSegment(value: false, label: Text(tr('All must hold'))),
                      ButtonSegment(value: true, label: Text(tr('One is enough'))),
                    ],
                    selected: {asked.any},
                    onSelectionChanged: (s) => change(() => asked.any = s.single),
                  ),
                ),
              for (final k in asked.conditions)
                ListTile(
                  dense: true,
                  contentPadding: EdgeInsets.zero,
                  title: Text(_condition(k)),
                  onTap: () => condition(k),
                  trailing: IconButton(
                    tooltip: tr('Remove'),
                    icon: const Icon(Icons.close, size: 18),
                    onPressed: () => change(() => asked.conditions.remove(k)),
                  ),
                ),
              Align(
                alignment: Alignment.centerLeft,
                child: TextButton.icon(
                  icon: const Icon(Icons.add, size: 18),
                  label: Text(tr('Add a condition…')),
                  onPressed: asked.tables.isEmpty ? null : condition,
                ),
              ),
              const Divider(),
              CheckboxListTile(
                dense: true,
                contentPadding: EdgeInsets.zero,
                controlAffinity: ListTileControlAffinity.leading,
                value: asked.distinct,
                title: Text(tr('The same row only once')),
                onChanged: (on) => change(() => asked.distinct = on!),
              ),
              const SizedBox(height: 8),
              TextField(
                controller: _most,
                keyboardType: TextInputType.number,
                inputFormatters: [FilteringTextInputFormatter.digitsOnly],
                decoration: InputDecoration(labelText: tr('At most this many rows'), hintText: tr('All')),
                onChanged: (v) => change(() => asked.most = int.tryParse(v)),
              ),
            ],
          ),
        ),
      ],
    );
  }

  // --------------------------------------------------------------- the paper

  Widget _card(List<Widget> children) => Card(
    elevation: 4,
    child: Padding(
      padding: const EdgeInsets.fromLTRB(16, 8, 8, 8),
      child: Wrap(spacing: 8, crossAxisAlignment: WrapCrossAlignment.center, children: children),
    ),
  );

  Widget? _about() {
    if (line case final n? when n < asked.joins.length) {
      final j = asked.joins[n];
      final (from, to) = (asked.name(j['from'] as int), asked.name(j['to'] as int));
      return _card([
        Text(
          [for (final p in j['on'] as List) '$from.${(p as List)[0]} = $to.${p[1]}'].join(', '),
          style: const TextStyle(fontWeight: FontWeight.w600),
        ),
        DropdownButton<String>(
          value: j['keep'] as String,
          isDense: true,
          items: [
            for (final (k, label) in [
              ('inner', tr('Only rows that have a pair')),
              ('left', tr('Every row of {0}', [from])),
              ('right', tr('Every row of {0}', [to])),
              if (widget.w.design?['kind'] case != 'mysql' && != 'mariadb') ('full', tr('Every row of both')),
            ])
              DropdownMenuItem(value: k, child: Text(label)),
          ],
          onChanged: (k) => change(() => j['keep'] = k),
        ),
        TextButton(
          onPressed: () => change(() {
            asked.joins.removeAt(n);
            line = null;
          }),
          child: Text(tr('Remove')),
        ),
      ]);
    }
    final i = _chosen;
    if (i == null || i >= asked.tables.length) return null;
    final columns = asked.tables[i].table.columns;
    return _card([
      Text(asked.name(i), style: const TextStyle(fontWeight: FontWeight.w600)),
      TextButton(
        onPressed: () => change(() {
          for (final c in columns) {
            if (fieldOf(i, c.name) == null) asked.fields.add({'table': i, 'column': c.name, 'made': 'itself'});
          }
        }),
        child: Text(tr('Show every column')),
      ),
      if (asked.tables.length > 1) TextButton(onPressed: () => _relate(i), child: Text(tr('Join it by…'))),
      TextButton(onPressed: () => _remove(i), child: Text(tr('Take it out'))),
    ]);
  }

  /// Where there is no mouse to draw from one column to another.
  Future<void> _relate(int i) async {
    final made = await showDialog<(String, int, String)>(context: context, builder: (_) => _JoinForm(asked, i));
    if (made == null || !mounted) return;
    change(() => asked.relate(i, made.$1, made.$2, made.$3));
  }

  Widget _paper(ThemeData t) => LayoutBuilder(
    builder: (context, box) {
      _seen(box.biggest);
      final about = _about(), pulled = _pulled;
      return Stack(
        children: [
          Positioned.fill(
            child: Listener(
              onPointerSignal: _wheel,
              child: GestureDetector(
                behavior: HitTestBehavior.opaque,
                onTapUp: (e) => _tap(e.localPosition),
                onScaleStart: _start,
                onScaleUpdate: _move,
                onScaleEnd: _end,
                child: ClipRect(
                  child: CustomPaint(
                    key: _paperKey,
                    painter: _Painter(
                      drawing!,
                      DiagramColors(t.colorScheme),
                      _origin,
                      _scale,
                      _chosen,
                      line: line,
                      pulled: pulled == null ? null : (pulled.table, pulled.column, _world(_at)),
                      picked: {
                        for (final f in asked.fields)
                          if (f['hidden'] != true) (f['table'] as int, f['column'] as String),
                      },
                    ),
                  ),
                ),
              ),
            ),
          ),
          if (asked.tables.isEmpty)
            Center(
              child: SingleChildScrollView(
                padding: const EdgeInsets.all(24),
                child: Column(
                  mainAxisSize: MainAxisSize.min,
                  children: [
                    Text(
                      tr('Choose tables, tap the columns you want to see, and the query is written.'),
                      textAlign: TextAlign.center,
                    ),
                    const SizedBox(height: 16),
                    FilledButton.tonal(onPressed: choose, child: Text(tr('Choose tables…'))),
                  ],
                ),
              ),
            )
          else
            Positioned(right: 12, top: 12, child: _zooms()),
          if (about != null)
            Positioned(
              left: 12,
              right: 12,
              bottom: 12,
              child: Center(
                child: ConstrainedBox(
                  constraints: BoxConstraints(maxHeight: box.maxHeight * 0.6),
                  child: SingleChildScrollView(child: about),
                ),
              ),
            ),
        ],
      );
    },
  );

  Widget _written() => SingleChildScrollView(
    padding: const EdgeInsets.all(12),
    child: Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        if (wrong case final why?) Hint(why, strong: true),
        if (sql.isEmpty) Hint(tr('The query appears here.')) else SqlView(widget.w.conn, sql),
      ],
    ),
  );

  void _open({required bool run}) {
    final w = widget.app.page(widget.w, sql);
    Navigator.pop(context);
    if (run) w.whenReady(w.executeAll);
  }

  @override
  Widget build(BuildContext context) {
    final t = Theme.of(context), size = MediaQuery.sizeOf(context);
    _lit(t.brightness);
    final can = sql.isNotEmpty && wrong == null;
    final roomy = size.width >= 900 && size.height >= 480;
    return DefaultTabController(
      length: 3,
      child: Scaffold(
        appBar: AppBar(
          title: Text(tr('Build a query')),
          actions: [
            IconButton(tooltip: tr('Add a table'), icon: const Icon(Icons.add_box_outlined), onPressed: choose),
            IconButton(
              tooltip: tr('Begin again'),
              icon: const Icon(Icons.restart_alt),
              onPressed: asked.tables.isEmpty
                  ? null
                  : () => change(() {
                      asked = _kept[widget.w] = Asked();
                      _most.clear();
                      _chosen = line = null;
                    }),
            ),
          ],
          bottom: roomy
              ? null
              : TabBar(
                  tabs: [
                    Tab(text: tr('Tables')),
                    Tab(text: tr('Choices')),
                    const Tab(text: 'SQL'),
                  ],
                ),
        ),
        bottomNavigationBar: PageBar(
          children: [
            OtherButton(tr('Open as SQL'), can ? () => _open(run: false) : null),
            MainButton(tr('Run'), can ? () => _open(run: true) : null),
          ],
        ),
        body: roomy
            ? Row(
                children: [
                  Expanded(
                    child: Column(
                      children: [
                        Expanded(child: _paper(t)),
                        const Divider(height: 1),
                        SizedBox(height: size.height * 0.24, child: _written()),
                      ],
                    ),
                  ),
                  const VerticalDivider(width: 1),
                  SizedBox(width: 360, child: _choices(t)),
                ],
              )
            : TabBarView(physics: const NeverScrollableScrollPhysics(), children: [_paper(t), _choices(t), _written()]),
      ),
    );
  }
}

/// Columns of the query's tables, to choose one from.
class _ColumnField extends StatelessWidget {
  const _ColumnField(this.asked, this.value, this.onChanged, {this.of, this.label, this.rows = false});
  final Asked asked;
  final (int, String)? value;
  final void Function((int, String)) onChanged;

  /// Only of this table; the rows themselves too.
  final bool Function(int table)? of;
  final String? label;
  final bool rows;

  @override
  Widget build(BuildContext context) => DropdownButtonFormField<(int, String)>(
    initialValue: value,
    isExpanded: true,
    decoration: InputDecoration(labelText: label ?? tr('Column')),
    items: [
      if (rows) DropdownMenuItem(value: const (0, ''), child: Text(tr('How many rows'))),
      for (final (i, t) in asked.tables.indexed)
        if (of?.call(i) ?? true)
          for (final c in t.table.columns)
            DropdownMenuItem(
              value: (i, c.name),
              child: Text(
                asked.tables.length == 1 ? c.name : '${asked.name(i)}.${c.name}',
                overflow: TextOverflow.ellipsis,
              ),
            ),
    ],
    onChanged: (v) => onChanged(v!),
  );
}

class _ConditionForm extends StatefulWidget {
  const _ConditionForm(this.asked, this.of);
  final Asked asked;
  final Json? of;

  @override
  State<_ConditionForm> createState() => _ConditionFormState();
}

class _ConditionFormState extends State<_ConditionForm> {
  late (int, String)? _column = switch (widget.of) {
    final c? => (c['table'] as int, c['column'] as String),
    _ => null,
  };
  late String _what = widget.of?['made'] as String? ?? 'itself', _how = widget.of?['is'] as String? ?? 'same';
  late final _value = TextEditingController(text: widget.of?['value'] as String? ?? '');
  late final _to = TextEditingController(text: widget.of?['to'] as String? ?? '');

  bool get _valued => !const ['empty', 'given'].contains(_how);
  bool get _ready =>
      _column != null && (!_valued || _value.text.isNotEmpty) && (_how != 'between' || _to.text.isNotEmpty);

  @override
  void dispose() {
    _value.dispose();
    _to.dispose();
    super.dispose();
  }

  void _done() => Navigator.pop<Json>(context, {
    'table': _column!.$1,
    'column': _column!.$2,
    'made': _column!.$2.isEmpty ? 'count' : _what,
    'is': _how,
    'value': _value.text,
    'to': _to.text,
  });

  @override
  Widget build(BuildContext context) => AlertDialog(
    scrollable: true,
    title: Text(tr('Which rows')),
    content: Column(
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        const SizedBox(height: 8),
        _ColumnField(widget.asked, _column, (c) => setState(() => _column = c), rows: true),
        if (_column?.$2 != '') ...[
          const SizedBox(height: 12),
          DropdownButtonFormField<String>(
            initialValue: _what,
            isExpanded: true,
            decoration: InputDecoration(labelText: tr('What is made of its values')),
            items: [for (final m in _made) DropdownMenuItem(value: m, child: Text(_madeName(m)))],
            onChanged: (m) => setState(() => _what = m!),
          ),
        ],
        const SizedBox(height: 12),
        DropdownButtonFormField<String>(
          initialValue: _how,
          isExpanded: true,
          decoration: InputDecoration(labelText: tr('Condition')),
          items: [for (final i in _is) DropdownMenuItem(value: i, child: Text(_isName(i)))],
          onChanged: (i) => setState(() => _how = i!),
        ),
        if (_valued) ...[
          const SizedBox(height: 12),
          TextField(
            controller: _value,
            autocorrect: false,
            decoration: InputDecoration(
              labelText: _how == 'one_of' ? tr('Values, with commas between them') : tr('Value'),
            ),
            onChanged: (_) => setState(() {}),
            onSubmitted: (_) => _ready ? _done() : null,
          ),
          if (_how == 'between') ...[
            const SizedBox(height: 12),
            TextField(
              controller: _to,
              autocorrect: false,
              decoration: InputDecoration(labelText: tr('To')),
              onChanged: (_) => setState(() {}),
              onSubmitted: (_) => _ready ? _done() : null,
            ),
          ],
          Hint(tr('Written as :name it is asked for each time the query runs.')),
        ],
      ],
    ),
    actions: [cancelButton(context), MainButton(tr('Done'), _ready ? _done : null)],
  );
}

class _JoinForm extends StatefulWidget {
  const _JoinForm(this.asked, this.table);
  final Asked asked;
  final int table;

  @override
  State<_JoinForm> createState() => _JoinFormState();
}

class _JoinFormState extends State<_JoinForm> {
  (int, String)? _own, _other;

  @override
  Widget build(BuildContext context) => AlertDialog(
    scrollable: true,
    title: Text(tr('Join {0}', [widget.asked.name(widget.table)])),
    content: Column(
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        const SizedBox(height: 8),
        _ColumnField(widget.asked, _own, (c) => setState(() => _own = c), of: (i) => i == widget.table),
        const SizedBox(height: 12),
        _ColumnField(
          widget.asked,
          _other,
          (c) => setState(() => _other = c),
          of: (i) => i != widget.table,
          label: tr('is the same as'),
        ),
      ],
    ),
    actions: [
      cancelButton(context),
      MainButton(
        tr('Done'),
        _own == null || _other == null ? null : () => Navigator.pop(context, (_own!.$2, _other!.$1, _other!.$2)),
      ),
    ],
  );
}
