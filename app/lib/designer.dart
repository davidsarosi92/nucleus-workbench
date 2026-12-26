// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

/// A schema drawn before it is made: tables, fields and relations put on
/// paper by hand. The database is not touched until the plan is looked over
/// beside it and applied.
part of 'diagram.dart';

const _kinds = {
  'nucleus': 'nucleus',
  'postgres': 'PostgreSQL',
  'mysql': 'MySQL',
  'mariadb': 'MariaDB',
  'sqlserver': 'SQL Server',
  'oracle': 'Oracle',
};

/// A table of a plan, or a view: as it is to be, and where it stands. A
/// view is made by its query (`sql`); its fields are what that shows.
class PlanTable {
  PlanTable(Json design, this.place) : design = _whole(design);
  Json design;
  Offset place;

  static const _table = {
    'was': null,
    'name': '',
    'comment': '',
    'columns': <Object>[],
    'key_name': '',
    'key': <Object>[],
    'indexes': <Object>[],
    'checks': <Object>[],
    'foreign_keys': <Object>[],
  };
  static const _parts = <String, Map<String, Object?>>{
    'columns': {
      'was': null,
      'name': '',
      'type_name': '',
      'nullable': false,
      'default': '',
      'comment': '',
      'generated': '',
      'identity': false,
      'extra': '',
    },
    'indexes': {
      'was': null,
      'name': '',
      'columns': <Object>[],
      'unique': false,
      'method': '',
      'constraint': false,
      'special': false,
      'definition': '',
    },
    'checks': {'was': null, 'name': '', 'expression': ''},
    'foreign_keys': {
      'was': null,
      'name': '',
      'columns': <Object>[],
      'to_schema': '',
      'to': '',
      'to_columns': <Object>[],
      'on_delete': '',
      'on_update': '',
    },
  };

  /// With all its fields, and nothing of it shared with another.
  static Json _whole(Json t) {
    final out = jsonDecode(jsonEncode({..._table, ...t})) as Json;
    for (final e in _parts.entries) {
      out[e.key] = <Json>[
        for (final x in out[e.key] as List) jsonDecode(jsonEncode({...e.value, ...x as Map})) as Json,
      ];
    }
    return out;
  }

  /// Without what says nothing: a file to be read by people too.
  static Json _short(Map<Object?, Object?> t) => {
    for (final e in t.entries)
      if (e.value is List && (e.value! as List).isNotEmpty)
        '${e.key}': [for (final x in e.value! as List) x is Map ? _short(x) : x]
      else if (e.value != null && e.value != '' && e.value != false && e.value is! List)
        '${e.key}': e.value,
  };

  Json get short => {
    ..._short(isView ? ({...design}..remove('columns')) : design),
    'at': [place.dx.round(), place.dy.round()],
  };

  String get name => design['name'] as String;

  /// Empty in a plan of one schema.
  String get schema => design['schema'] as String? ?? '';
  String get path => DbTable.pathOf(schema, name);
  bool get isView => design['sql'] != null;
  bool get kept => design['materialized'] == true;
  String get sql => design['sql'] as String;

  /// Of a view: the paths of what it reads from.
  List<(String, String)> reads = const [];
  List<Json> get columns => (design['columns'] as List).cast();
  List<String> get key => (design['key'] as List).cast();
  List<Json> get indexes => (design['indexes'] as List).cast();
  List<Json> get relations => (design['foreign_keys'] as List).cast();
  Json? column(String name) => columns.where((c) => c['name'] == name).firstOrNull;

  /// Whether what these hold together is there once.
  bool once(List<String> columns) =>
      setEquals({...key}, {...columns}) ||
      indexes.any(
        (i) =>
            i['unique'] == true &&
            '${i['condition'] ?? ''}'.isEmpty &&
            setEquals({...i['columns'] as List}, {...columns}),
      );

  /// Whether each value of it is there once.
  bool single(String column) => once([column]);

  /// [name], or with a number after it if that is taken.
  String free(String name) {
    var out = name;
    for (var i = 2; column(out) != null; i++) {
      out = '${name}_$i';
    }
    return out;
  }
}

/// Tables on paper, for one kind of database.
class Plan {
  Plan(this.kind, [List<PlanTable>? tables, List<String>? schemas]) : tables = tables ?? [], schemas = schemas ?? [];

  factory Plan.read(String text) {
    try {
      final j = jsonDecode(text) as Json;
      if (!const [1, 2].contains(j['workbench_diagram'])) throw const FormatException();
      PlanTable one(Json t) => PlanTable(
        {...t}..remove('at'),
        Offset(((t['at'] as List)[0] as num).toDouble(), ((t['at'] as List)[1] as num).toDouble()),
      );
      return Plan(
        j['kind'] as String,
        [
          for (final t in (j['tables'] as List).cast<Json>()) one(t),
          for (final v in (j['views'] as List? ?? const []).cast<Json>()) one({...v, 'sql': v['sql'] ?? ''}),
        ],
        [...(j['schemas'] as List? ?? const []).cast<String>()],
      );
    } on Object {
      throw FormatException(tr('It is no diagram of the workbench, or of a later one.'));
    }
  }

  final String kind;
  final List<PlanTable> tables;

  /// Those it is about, if it is about several: then each table says its
  /// own. None: it is for whichever schema it is applied to.
  final List<String> schemas;
  bool get several => schemas.isNotEmpty;
  Iterable<PlanTable> get views => tables.where((t) => t.isView);

  /// As older ones read it, where it has nothing they do not know.
  String write() =>
      '${const JsonEncoder.withIndent('  ').convert({
        'workbench_diagram': several || views.isNotEmpty ? 2 : 1,
        'kind': kind,
        if (several) 'schemas': schemas,
        'tables': [for (final t in tables)
          if (!t.isView) t.short],
        if (views.isNotEmpty) 'views': [for (final t in views) t.short],
      })}\n';

  List<Json> get designs => [
    for (final t in tables)
      if (!t.isView) t.design,
  ];

  /// As the core takes it.
  Json get drawing => {
    'schemas': schemas,
    'tables': designs,
    'views': [
      for (final v in views) {...v.design}..remove('columns'),
    ],
  };

  /// In [schema], or the first of that name.
  PlanTable? of(String name, [String? schema]) =>
      tables.where((t) => t.name == name && (schema == null || t.schema == schema)).firstOrNull;
  PlanTable? at(String path) => tables.where((t) => t.path == path).firstOrNull;

  String free(String name, [String schema = '']) {
    var out = name;
    for (var i = 2; of(out, schema) != null; i++) {
      out = '${name}_$i';
    }
    return out;
  }

  /// Whether [k], of [o], refers to [t].
  bool _here(PlanTable o, Json k, PlanTable t) =>
      !t.isView && k['to'] == t.name && (k['to_schema'] == '' ? o.schema : k['to_schema']) == t.schema;

  /// The table [k] refers to, if it is on the paper.
  PlanTable? target(PlanTable o, Json k) => tables.where((t) => _here(o, k, t)).firstOrNull;

  /// Changes what a table is called by, and what refers to it with it.
  void _called(PlanTable t, VoidCallback change) {
    final all = [
      for (final o in tables)
        for (final k in o.relations) (o, k, target(o, k), k['to_schema'] == '' ? o.schema : k['to_schema']),
    ];
    change();
    for (final (o, k, to, schema) in all) {
      final there = to?.schema ?? schema;
      k['to_schema'] = there == o.schema ? '' : there;
      if (to != null) k['to'] = to.name;
    }
  }

  void renameTable(PlanTable t, String name) => _called(t, () => t.design['name'] = name);

  void moveTable(PlanTable t, String schema) => _called(t, () => t.design['schema'] = schema);

  /// It is about these from now on; what has none yet is in [home].
  void spread(List<String> all, String home) {
    if (!several) {
      for (final t in tables) {
        t.design['schema'] = home;
        if (t.design['was'] != null) t.design['was_schema'] = home;
      }
    }
    schemas
      ..clear()
      ..addAll(all);
  }

  void renameColumn(PlanTable t, String old, String name) {
    List<String> renamed(Object? all) => [for (final c in all! as List) c == old ? name : c as String];
    t.column(old)!['name'] = name;
    t.design['key'] = renamed(t.design['key']);
    for (final i in t.indexes) {
      i['columns'] = renamed(i['columns']);
    }
    for (final k in t.relations) {
      k['columns'] = renamed(k['columns']);
    }
    for (final o in tables) {
      for (final k in o.relations) {
        if (_here(o, k, t)) k['to_columns'] = renamed(k['to_columns']);
      }
    }
  }

  /// Off the paper, with the relations to it.
  void drop(PlanTable t) {
    for (final o in tables) {
      if (o != t) o.relations.removeWhere((k) => _here(o, k, t));
    }
    tables.remove(t);
  }

  /// And what stands on it.
  void dropColumn(PlanTable t, String name) {
    t.columns.removeWhere((c) => c['name'] == name);
    t.key.remove(name);
    t.indexes.removeWhere((i) => (i['columns'] as List).contains(name));
    t.relations.removeWhere((k) => (k['columns'] as List).contains(name));
    for (final o in tables) {
      o.relations.removeWhere((k) => _here(o, k, t) && (k['to_columns'] as List).contains(name));
    }
  }

  Json addColumn(PlanTable t, String name, String type, {bool nullable = true}) {
    final c = {...PlanTable._parts['columns']!, 'name': name, 'type_name': type, 'nullable': nullable};
    t.columns.add(c);
    return c;
  }

  void _relation(PlanTable a, List<String> columns, PlanTable b, List<String> there, {String onDelete = ''}) =>
      a.relations.add(
        {
          ...PlanTable._parts['foreign_keys']!,
          'columns': columns,
          'to_schema': a.schema == b.schema ? '' : b.schema,
          'to': b.name,
          'to_columns': there,
          'on_delete': onDelete,
          'on_update': 'no action',
        }..update('on_delete', (d) => d == '' ? 'no action' : d),
      );

  /// One field refers to another; from the one that is no key to the one
  /// that is, whichever was taken first. In words: what to think over.
  String? relate(PlanTable a, String column, PlanTable b, String there) {
    if (!b.single(there) && a.single(column)) (a, column, b, there) = (b, there, a, column);
    final known = a.relations.any(
      (k) =>
          _here(a, k, b) && listEquals(k['columns'] as List, [column]) && listEquals(k['to_columns'] as List, [there]),
    );
    if (known) return tr('They are related already.');
    // A new field is made of the type of what it refers to.
    final own = a.column(column)!;
    if (own['was'] == null) own['type_name'] = b.column(there)!['type_name'];
    _relation(a, [column], b, [there]);
    return b.single(there)
        ? null
        : tr('{0}.{1} is neither a key nor unique alone: most databases refuse a relation to it.', [b.name, there]);
  }

  List<String> _fields(PlanTable a, PlanTable b, {required bool nullable}) => [
    for (final k in b.key)
      addColumn(a, a.free('${b.name}_$k'), b.column(k)!['type_name'] as String, nullable: nullable)['name'] as String,
  ];

  /// New fields in [a] for the key of [b], and the relation.
  String? refer(PlanTable a, PlanTable b) {
    if (b.key.isEmpty) return tr('{0} has no key to refer to.', [b.name]);
    _relation(a, _fields(a, b, nullable: true), b, [...b.key]);
    return null;
  }

  /// One to one, or many to one.
  void setOne(PlanTable t, Json k, bool one) {
    final columns = (k['columns'] as List).cast<String>();
    if (one == t.once(columns)) return;
    one
        ? t.indexes.add({
            ...PlanTable._parts['indexes']!,
            'columns': [...columns],
            'unique': true,
          })
        : t.indexes.removeWhere((i) => i['unique'] == true && setEquals({...i['columns'] as List}, {...columns}));
  }

  bool needed(PlanTable t, Json k) => (k['columns'] as List).every((c) => t.column(c as String)?['nullable'] != true);

  /// Whether a row can be without it.
  void setNeeded(PlanTable t, Json k, bool needed) {
    for (final c in k['columns'] as List) {
      if (!t.key.contains(c)) t.column(c as String)!['nullable'] = !needed;
    }
    // What takes no NULL cannot be set to it.
    for (final rule in needed ? const ['on_delete', 'on_update'] : const <String>[]) {
      if (k[rule] == 'set null') k[rule] = 'no action';
    }
  }

  void setRule(PlanTable t, Json k, String rule, String to) {
    k[rule] = to;
    if (to == 'set null') setNeeded(t, k, false);
  }

  /// Its own fields that nothing else stands on.
  List<String> spare(PlanTable t, Json k) => [
    for (final c in (k['columns'] as List).cast<String>())
      if (!t.key.contains(c) &&
          !t.relations.any((o) => !identical(o, k) && (o['columns'] as List).contains(c)) &&
          !tables.any((o) => o.relations.any((r) => _here(o, r, t) && (r['to_columns'] as List).contains(c))))
        c,
  ];

  /// The other way round: that table refers to this one's key. [without]:
  /// the fields it needs no more.
  Json turn(PlanTable t, Json k, List<String> without) {
    final b = target(t, k)!, own = (k['columns'] as List).cast<String>();
    final one = t.once(own), keyed = setEquals({...t.key}, {...own});
    t.relations.remove(k);
    final columns = keyed ? [...(k['to_columns'] as List).cast<String>()] : _fields(b, t, nullable: true);
    _relation(b, columns, t, keyed ? [...own] : [...t.key]);
    final out = b.relations.last;
    setOne(b, out, one || b.once(columns));
    setRule(b, out, 'on_delete', k['on_delete'] == 'set null' && keyed ? 'no action' : k['on_delete'] as String);
    without.forEach(_dropper(t));
    return out;
  }

  void Function(String) _dropper(PlanTable t) =>
      (c) => dropColumn(t, c);

  /// Many to many instead: by a table between the two.
  PlanTable? between(PlanTable t, Json k, List<String> without, {required bool cascade}) {
    final made = join(t, target(t, k)!, cascade: cascade);
    if (made == null) return null;
    t.relations.remove(k);
    without.forEach(_dropper(t));
    return made;
  }

  /// Many to many: a table between the two.
  PlanTable? join(PlanTable a, PlanTable b, {required bool cascade}) {
    if (a.key.isEmpty || b.key.isEmpty) return null;
    final t = PlanTable({
      'name': free('${a.name}_${b.name}', a.schema),
      if (several) 'schema': a.schema,
    }, (a.place + b.place) / 2 + const Offset(0, 40));
    tables.add(t);
    for (final to in [a, b]) {
      final columns = _fields(t, to, nullable: false);
      t.key.addAll(columns);
      _relation(t, columns, to, [...to.key], onDelete: cascade ? 'cascade' : '');
    }
    return t;
  }
}

/// What the next tap on a table or a field says.
enum _Next { refer, join, field }

/// Where something is typed over the drawing: [column] of a table, null
/// with [head] false: a field that is not there yet.
typedef _Spot = ({PlanTable table, String? column, bool head});

class DesignerPage extends StatefulWidget {
  const DesignerPage(this.app, this.w, {super.key, this.plan});
  final AppState app;
  final Workspace w;

  /// Null: an empty one.
  final Plan? plan;

  static Future<void> show(BuildContext context, AppState app, Workspace w, {Plan? plan}) =>
      Navigator.of(context).push(MaterialPageRoute<void>(builder: (_) => DesignerPage(app, w, plan: plan)));

  @override
  State<DesignerPage> createState() => DesignerPageState();
}

class DesignerPageState extends State<DesignerPage> with _Paper {
  late Plan plan = widget.plan ?? Plan(_rules['kind'] as String);
  late final Json _rules = widget.w.design!;
  late final types = KnownTypes((_rules['types'] as List).cast());

  /// The offered type the arrow keys are at.
  int _picked = -1;

  /// As it was before each change, and those taken back.
  final List<String> _past = [], _future = [];
  late String _saved = Plan(plan.kind).write();
  String? _path;

  /// Of the chosen table, or a relation instead.
  String? field;
  int? line;
  _Next? _next;

  /// The relations drawn, as the drawing has them; what views read follows.
  List<(PlanTable, Json)> _drawn = const [];
  List<String> get _views => (_rules['views'] as List? ?? const []).cast();

  /// A field being drawn to another, and where the pointer is.
  ({PlanTable table, String column})? _pulled;
  Offset _at = Offset.zero;
  _Spot? _spot;

  /// A relation's name is being typed: the keys are its own.
  bool _naming = false;

  /// For its properties on a page of their own.
  final _changes = ValueNotifier(0);
  final _text = TextEditingController();
  final _focus = FocusNode();
  final _keys = FocusNode();

  /// The last tap: twice at one place opens what is there.
  DateTime _tapped = DateTime(0);
  Offset _where = Offset.zero;

  /// Undone as one: a table moved.
  String? _before;

  PlanTable? get chosen => _chosen == null || _chosen! >= plan.tables.length ? null : plan.tables[_chosen!];
  bool get edited => plan.write() != _saved;

  @override
  void initState() {
    super.initState();
    widget.app.guards.add(_leave);
    unawaited(types.load(widget.w));
    types.addListener(() => setState(() {}));
    _text.addListener(_typing);
    _draw();
    if (widget.plan != null) unawaited(_place());
  }

  @override
  void dispose() {
    widget.app.guards.remove(_leave);
    types.dispose();
    drawing?.forget();
    _changes.dispose();
    _text.dispose();
    _focus.dispose();
    _keys.dispose();
    super.dispose();
  }

  // ------------------------------------------------------------ the drawing

  void _draw() {
    drawing?.forget();
    _shape();
    final places = {for (final (i, t) in plan.tables.indexed) t: i};
    final tables = [
      for (final t in plan.tables)
        DiagramTable(
          DbTable({
            'name': t.name,
            'schema': '',
            'sql': t.name,
            'columns': <Object>[],
            'kind': !t.isView
                ? 'table'
                : t.kept
                ? 'materialized'
                : 'view',
          }),
          [
            for (final c in t.columns)
              (
                name: c['name'] as String,
                type: '${c['type_name']}${c['nullable'] == true ? '?' : ''}',
                key: t.key.contains(c['name']),
                refers: t.relations.any((k) => (k['columns'] as List).contains(c['name'])),
              ),
          ],
          frame: plan.several ? (name: t.schema, hue: plan.schemas.indexOf(t.schema)) : null,
        )..place = t.place,
    ];
    _drawn = [
      for (final t in plan.tables)
        for (final k in t.relations)
          if (plan.target(t, k) != null && (k['columns'] as List).isNotEmpty)
            if ((k['to_columns'] as List).length == (k['columns'] as List).length) (t, k),
    ];
    drawing = Drawing(tables, [
      for (final (t, k) in _drawn)
        (
          from: places[t]!,
          to: places[plan.target(t, k)]!,
          columns: (k['columns'] as List).cast<String>(),
          toColumns: (k['to_columns'] as List).cast<String>(),
          one: t.once((k['columns'] as List).cast<String>()),
          reads: false,
        ),
      for (final v in plan.views)
        for (final (schema, name) in v.reads)
          if (plan.of(name, schema) case final t?)
            (from: places[v]!, to: places[t]!, columns: const [], toColumns: const [], one: false, reads: true),
    ])..measure();
  }

  /// The schema names are looked up in, if the plan names schemas at all.
  String get _home => plan.several ? widget.w.schema : '';

  Json _core(String op, [Json more = const {}]) => {
    'op': op,
    'conn': widget.w.conn,
    'plan': plan.drawing,
    'home': _home,
    ...more,
  };

  /// What each view shows, by its query.
  void _shape() {
    if (plan.views.isEmpty) return;
    try {
      final all = Core.ask(_core('drawing_shapes')) as List;
      for (final (i, v) in plan.views.indexed) {
        final s = all[i] as Json;
        v.design['columns'] = <Json>[
          for (final c in (s['columns'] as List).cast<List<dynamic>>())
            {...PlanTable._parts['columns']!, 'name': c[0], 'type_name': c[1]},
        ];
        v.reads = [for (final r in (s['reads'] as List).cast<List<dynamic>>()) (r[0] as String, r[1] as String)];
      }
    } on CoreError {
      // Not connected just now: they stay as they were.
    }
  }

  /// The relation of the plan that a line is.
  (PlanTable, Json)? _relationOf(int line) => _drawn.elementAtOrNull(line);

  /// Every change goes through here: it can be taken back.
  void change(VoidCallback f) {
    final was = plan.write();
    f();
    if (plan.write() != was) {
      _past.add(was);
      if (_past.length > 200) _past.removeAt(0);
      _future.clear();
    }
    setState(() {
      _draw();
      if (_chosen != null && _chosen! >= plan.tables.length) _chosen = null;
      if (field != null && chosen?.column(field!) == null) field = null;
    });
    _changes.value++;
  }

  void _go(List<String> from, List<String> to) {
    if (from.isEmpty) return;
    to.add(plan.write());
    final path = chosen?.path;
    setState(() {
      plan = Plan.read(from.removeLast());
      _choose(plan.tables.indexWhere((t) => t.path == path));
      _spot = null;
      _draw();
    });
  }

  void undo() => _go(_past, _future);
  void redo() => _go(_future, _past);

  void _choose(int? table, {String? column, int? relation}) {
    _chosen = table == null || table < 0 ? null : table;
    field = _chosen == null ? null : column;
    line = relation;
  }

  /// Tables without a place are given one, the rest stay.
  Future<void> _place({bool all = false, Iterable<PlanTable>? of}) async {
    final some = of ?? (all ? plan.tables : plan.tables.where((t) => t.place == Offset.zero));
    final those = {...some};
    if (those.isEmpty) return;
    final d = drawing!;
    final index = [
      for (final (i, t) in plan.tables.indexed)
        if (those.contains(t)) i,
    ];
    try {
      final got = await Core.slow({
        'op': 'layout',
        'sizes': [
          for (final i in index) [d.tables[i].size.width, d.tables[i].size.height],
        ],
        'links': [
          for (final r in d.relations)
            if (index.contains(r.from) && index.contains(r.to)) [index.indexOf(r.from), index.indexOf(r.to)],
        ],
        if (plan.several) 'groups': [for (final i in index) plan.schemas.indexOf(plan.tables[i].schema)],
      }) as List;
      if (!mounted) return;
      final rest = [
        for (final (i, t) in d.tables.indexed)
          if (!index.contains(i)) t.rect.bottom + 60,
      ];
      final below = rest.isEmpty ? 0.0 : rest.reduce(max);
      void put() {
        for (final (n, i) in index.indexed) {
          final p = got[n] as List;
          plan.tables[i].place = Offset((p[0] as num).toDouble(), (p[1] as num).toDouble() + below);
        }
      }

      all ? change(put) : setState(put);
      setState(() {
        _draw();
        _fit = true;
      });
    } on CoreError catch (e) {
      if (mounted) fail(context, e.message);
    }
  }

  // --------------------------------------------------------- pointer and tap

  Offset _world(Offset p) => _origin + p / _scale;

  /// The field drawn at a place of the paper.
  String? _fieldAt(int table, Offset world) {
    final t = drawing!.tables[table];
    final i = ((world.dy - t.place.dy - _head - 4) / _line).floor();
    return i < 0 || i >= t.columns.length ? null : t.columns[i].name;
  }

  int? _lineAt(Offset world) {
    var near = 8 / _scale;
    int? found;
    for (final (i, r) in drawing!.relations.indexed) {
      if (r.reads) break;
      final (a, b, sa, sb) = drawing!.ends(r);
      final reach = Drawing._reach(a, b, sa, sb);
      final p = a.translate(sa * reach, 0), q = b.translate(sb * reach, 0);
      for (var n = 0; n <= 40; n++) {
        final t = n / 40, u = 1 - t;
        final at = a * (u * u * u) + p * (3 * u * u * t) + q * (3 * u * t * t) + b * (t * t * t);
        final d = (at - world).distance;
        if (d < near) (near, found) = (d, i);
      }
    }
    return found;
  }

  void _tap(Offset p) {
    _keys.requestFocus();
    if (_spot != null) _write();
    final world = _world(p);
    final hit = _hit(p);
    final column = hit == null ? null : _fieldAt(hit, world);
    final twice = DateTime.now().difference(_tapped).inMilliseconds < 400 && (p - _where).distance < 12;
    _tapped = twice ? DateTime(0) : DateTime.now();
    _where = p;
    if (_next case final next?) return _said(next, hit, column);
    if (twice) {
      if (hit == null) return addTable(world);
      final t = plan.tables[hit];
      if (t.isView) return unawaited(query(t));
      return _type((table: t, column: column, head: column == null));
    }
    setState(() {
      hit == null
          ? _choose(null, relation: _lineAt(world))
          : _choose(hit, column: plan.tables[hit].isView ? null : column);
    });
  }

  /// A tap that finishes what a button began.
  void _said(_Next next, int? hit, String? column) {
    final from = chosen;
    setState(() => _next = null);
    if (hit == null || from == null) return;
    final to = plan.tables[hit];
    if (to.isView) return fail(context, tr('{0} is a view: only tables are referred to.', [to.name]));
    String? why;
    switch (next) {
      case _Next.refer:
        change(() => why = plan.refer(from, to));
      case _Next.join:
        join(from, to);
      case _Next.field:
        final own = field;
        if (own == null) return;
        if (column == null && !(to.key.length == 1)) {
          why = tr('Tap a field of {0}, not the table.', [to.name]);
        } else {
          change(() => why = plan.relate(from, own, to, column ?? to.key.single));
        }
    }
    if (why != null) fail(context, why!);
  }

  void join(PlanTable a, PlanTable b) {
    PlanTable? t;
    change(() => t = plan.join(a, b, cascade: (_rules['on_delete'] as List).contains('cascade')));
    if (t == null) return say(context, tr('Both tables need a key first.'));
    setState(() => _choose(plan.tables.indexOf(t!)));
  }

  void _start(ScaleStartDetails e) {
    if (_spot != null) _write();
    _last = _at = e.localFocalPoint;
    _from = _scale;
    _held = null;
    _pulled = null;
    if (e.pointerCount != 1 || e.kind == PointerDeviceKind.trackpad) return;
    final i = _hit(e.localFocalPoint);
    if (i == null) return;
    // With a finger a field is no smaller than what scrolls: it is tapped.
    final column = e.kind == PointerDeviceKind.touch ? null : _fieldAt(i, _world(e.localFocalPoint));
    if (column != null && _scale >= 0.4 && !plan.tables[i].isView) {
      setState(() {
        _pulled = (table: plan.tables[i], column: column);
        _choose(i, column: column);
      });
    } else {
      _held = drawing!.tables[i];
      _before = plan.write();
    }
  }

  void _move(ScaleUpdateDetails e) {
    if (_pulled != null && e.pointerCount == 1) return setState(() => _at = e.localFocalPoint);
    _pulled = null;
    _slide(e);
    _at = e.localFocalPoint;
    if (_held case final h?) plan.tables[drawing!.tables.indexOf(h)].place = h.place;
  }

  void _end(ScaleEndDetails _) {
    if (_held case final h?) {
      // Dropped on a view: it reads from it from now on.
      final t = plan.tables[drawing!.tables.indexOf(h)], at = _world(_at);
      final v = plan.tables.where((v) => v.isView && v != t && _rect(v).contains(at)).firstOrNull;
      if (v != null && _before != null) {
        final was = Plan.read(_before!).at(t.path)?.place;
        _held = null;
        setState(() {
          if (was != null) t.place = was;
          _draw();
        });
        return readAlso(v, t);
      }
    }
    if (_held != null && _before != null && plan.write() != _before) {
      _past.add(_before!);
      _future.clear();
    }
    _held = null;
    final from = _pulled;
    if (from == null) return;
    setState(() => _pulled = null);
    final hit = _hit(_at);
    if (hit == null) return;
    if (plan.tables[hit].isView) return readAlso(plan.tables[hit], from.table);
    final to = plan.tables[hit], column = _fieldAt(hit, _world(_at));
    // Let go where it was taken: a tap that shook.
    if (to == from.table && (column == null || column == from.column)) return;
    final there = column ?? (to.key.length == 1 ? to.key.single : null);
    if (there == null) return say(context, tr('Drop it on a field of {0}.', [to.name]));
    String? why;
    change(() => why = plan.relate(from.table, from.column, to, there));
    if (why != null) fail(context, why!);
  }

  // ----------------------------------------------------------------- typing

  Rect _rect(PlanTable t) => drawing!.tables[plan.tables.indexOf(t)].rect;

  /// Where a new one goes: the chosen one's schema, or the one in use.
  String get _schema => !plan.several
      ? ''
      : chosen?.schema ?? (plan.schemas.contains(widget.w.schema) ? widget.w.schema : plan.schemas.first);

  /// A view of the chosen table, or of none yet; its query is asked for.
  Future<void> addView({List<PlanTable> of = const []}) async {
    final schema = _schema;
    final v = PlanTable({
      'name': plan.free('view_1', schema),
      if (plan.several) 'schema': schema,
      'materialized': !_views.contains('view'),
      'sql': of.isEmpty ? '' : _joined(of),
    }, of.isEmpty ? _world(_view.center(Offset.zero)) : _rect(of.first).topRight + const Offset(80, 0));
    final said = await _ViewForm.ask(context, this, v);
    if (said == null || !mounted) return;
    change(() {
      v.design.addAll(said);
      plan.tables.add(v);
    });
    setState(() => _choose(plan.tables.indexOf(v)));
  }

  /// A view's name and query, to be changed.
  Future<void> query(PlanTable v) async {
    final said = await _ViewForm.ask(context, this, v);
    if (said == null || !mounted) return;
    change(() {
      final name = said['name'] as String;
      if (name != v.name) plan.renameTable(v, name);
      v.design.addAll(said);
    });
  }

  /// The query that shows these, joined by their relations.
  String _joined(Iterable<PlanTable> of) {
    if (of.isEmpty) return '';
    try {
      return Core.ask(
        _core('drawing_join', {
          'names': [
            for (final t in of) [t.schema, t.name],
          ],
        }),
      ) as String;
    } on CoreError {
      return '';
    }
  }

  static String _plain(String sql) => sql.replaceAll(RegExp(r'\s+'), ' ').trim();

  /// What [v] reads from, if its query is still the one made of that; null:
  /// somebody wrote it.
  List<PlanTable>? _made(PlanTable v, String sql, List<(String, String)> reads) {
    if (sql.trim().isEmpty) return const [];
    final of = [for (final (schema, name) in reads) ?plan.of(name, schema)];
    return _plain(_joined(of)) == _plain(sql) ? of : null;
  }

  /// [t] too is shown by the view [v].
  void readAlso(PlanTable v, PlanTable t) {
    final of = _made(v, v.sql, v.reads);
    if (of == null) {
      return say(context, tr('The query of {0} was written by hand: add {1} to it there.', [v.name, t.name]));
    }
    if (of.contains(t)) return say(context, tr('{0} reads from {1} already.', [v.name, t.name]));
    change(() => v.design['sql'] = _joined([...of, t]));
    setState(() => _choose(plan.tables.indexOf(v)));
  }

  /// To another schema of the plan.
  void move(PlanTable t, String schema) {
    if (plan.of(t.name, schema) != null) return fail(context, tr('{0} has a {1} already.', [schema, t.name]));
    change(() => plan.moveTable(t, schema));
    unawaited(_place(all: true));
  }

  /// Which schemas it is about.
  Future<void> chooseSchemas() async {
    final said = await showDialog<List<String>>(
      context: context,
      builder: (_) => _Schemas(
        there: widget.w.schemas,
        on: plan.several ? plan.schemas : [widget.w.schema],
        used: {for (final t in plan.tables) plan.several ? t.schema : widget.w.schema},
        make: _rules['create_schema'] == true || _rules['create_database'] == true,
      ),
    );
    if (said == null || !mounted) return;
    change(() => plan.spread(said, widget.w.schema));
    unawaited(_place(all: true));
  }

  void addTable([Offset? at]) {
    final schema = _schema, name = plan.free('table_1', schema);
    final t = PlanTable({
      'name': name,
      if (plan.several) 'schema': schema,
      'columns': [
        {'name': 'id', 'type_name': (_rules['types'] as List).first},
      ],
      'key': ['id'],
    }, at ?? _world(_view.center(Offset.zero)) + Offset(plan.tables.length % 5 * 24, plan.tables.length % 5 * 24));
    change(() => plan.tables.add(t));
    setState(() => _choose(plan.tables.length - 1));
    _type((table: t, column: null, head: true));
  }

  static final _nameAndType = RegExp(r'^(?:"([^"]+)"|(\S+))\s*(.*)$');

  String _was = '';
  void _typing() {
    if (_spot == null || _text.text == _was) return;
    setState(() {
      _was = _text.text;
      _picked = -1;
    });
  }

  /// The types to choose from, once a field has a name.
  List<TypeOption> _offered(_Spot s) {
    final typed = _text.text.trimLeft();
    final m = s.head ? null : _nameAndType.firstMatch(typed);
    return m == null ? const [] : types.like(m[3]!);
  }

  /// The [name] of a type in the place of what is typed of it.
  void _typeIs(String name) {
    final m = _nameAndType.firstMatch(_text.text.trim());
    if (m == null) return;
    final text = '${m[1] == null ? m[2] : '"${m[1]}"'} $name';
    // Its length is the next thing to be thought of.
    final from = text.lastIndexOf('('), to = text.lastIndexOf(')');
    _text.value = TextEditingValue(
      text: text,
      selection: from < 0 || to < from || text.length != to + 1
          ? TextSelection.collapsed(offset: text.length)
          : TextSelection(baseOffset: from + 1, extentOffset: to),
    );
    _focus.requestFocus();
  }

  /// Opens a line to type on, over what it is of.
  void _type(_Spot s) {
    final c = s.column == null ? null : s.table.column(s.column!);
    final name = c == null ? '' : c['name'] as String;
    _text.text = s.head
        ? s.table.name
        : c == null
        ? ''
        : '${name.contains(' ') ? '"$name"' : name} ${c['type_name']}';
    _text.selection = TextSelection(baseOffset: 0, extentOffset: s.head ? _text.text.length : name.length);
    _was = _text.text;
    _picked = -1;
    setState(() {
      _spot = s;
      final i = plan.tables.indexOf(s.table);
      _choose(i, column: s.column);
      // With room for the types under what is typed.
      final of = drawing!.tables[i].rect;
      final r = s.head ? of : of.topLeft & of.size + Offset(0, (56 + TypeList.heightOf(5)) / max(_scale, 1));
      final seen = _origin & _view / _scale;
      if (_scale < 0.7 || seen.expandToInclude(r) != seen && r.height * _scale < _view.height) {
        _scale = max(_scale, 1);
        _origin = r.center - _view.center(Offset.zero) / _scale;
      }
    });
    _focus.requestFocus();
  }

  /// Takes what was typed; false: it cannot be so, and stays open.
  bool _write() {
    final s = _spot;
    if (s == null) return true;
    final typed = _text.text.trim();
    setState(() => _spot = null);
    if (typed.isEmpty || !plan.tables.contains(s.table)) return true;
    if (s.head) {
      if (typed == s.table.name) return true;
      if (plan.of(typed, s.table.schema) != null) {
        say(context, tr('There is a {0} already.', [typed]));
        return false;
      }
      change(() => plan.renameTable(s.table, typed));
      return true;
    }
    final m = _nameAndType.firstMatch(typed)!;
    final name = m[1] ?? m[2]!, type = m[3]!.trim();
    if (name != s.column && s.table.column(name) != null) {
      say(context, tr('{0} has a {1} already.', [s.table.name, name]));
      return false;
    }
    if (type.isNotEmpty && type != (s.column == null ? null : s.table.column(s.column!)?['type_name'])) {
      if (types.wrong(type) case final why?) {
        fail(context, why);
        return false;
      }
    }
    change(() {
      if (s.column case final old?) {
        if (old != name) plan.renameColumn(s.table, old, name);
        if (type.isNotEmpty) s.table.column(name)!['type_name'] = type;
      } else {
        final usual = (_rules['types'] as List).cast<String>();
        final text = usual.firstWhere(
          (t) => t.toLowerCase().contains(RegExp('text|varchar')),
          orElse: () => usual.first,
        );
        plan.addColumn(s.table, name, type.isEmpty ? text : type);
      }
    });
    setState(() => field = name);
    return true;
  }

  /// What is typed is done with: the next one, or none.
  void entered() {
    final s = _spot;
    if (s == null) return;
    if (_picked >= 0) return _typeIs(_offered(s)[_picked].name);
    final empty = _text.text.trim().isEmpty;
    final typed = _text.text;
    if (!_write()) {
      _type(s);
      // As it was typed, to be put right.
      _text.value = TextEditingValue(
        text: typed,
        selection: TextSelection.collapsed(offset: typed.length),
      );
      return;
    }
    // One field after the other, until one is left empty.
    if (!empty && (s.head || s.column == null)) {
      _type((table: s.table, column: null, head: false));
    } else {
      _keys.requestFocus();
    }
  }

  /// Where a table's name or a field is on the paper as it is seen.
  Offset on(String table, [String? column]) {
    final t = drawing!.tables[plan.tables.indexWhere((t) => t.name == table)];
    return (Offset(t.place.dx, column == null ? t.place.dy + _head / 2 : t.lineOf(column)) - _origin) * _scale;
  }

  Widget _editor(_Spot s) {
    final t = drawing!.tables[plan.tables.indexOf(s.table)];
    final at = s.head || s.column != null
        ? on(s.table.name, s.column) - Offset(0, s.head ? _head / 2 * _scale : _line / 2 * _scale)
        : (t.rect.bottomLeft - _origin) * _scale;
    final width = min(max(t.size.width * _scale, 280.0), _view.width - 16);
    final offered = _offered(s), list = TypeList.heightOf(offered.length);
    // Above the line where there is no room under it.
    final above = at.dy + 48 + list > _view.height && at.dy > list;
    final types = [if (offered.isNotEmpty) TypeList(offered, picked: _picked, onChosen: _typeIs)];
    return Positioned(
      left: at.dx.clamp(8, max(8, _view.width - width - 8)),
      top: (at.dy - (above ? list : 0)).clamp(0, max(0, _view.height - 48 - list)),
      width: width,
      child: Material(
        elevation: 6,
        borderRadius: BorderRadius.circular(6),
        child: CallbackShortcuts(
          bindings: {
            const SingleActivator(LogicalKeyboardKey.escape): () {
              setState(() => _spot = null);
              _keys.requestFocus();
            },
            if (offered.isNotEmpty) ...{
              const SingleActivator(LogicalKeyboardKey.arrowDown): () =>
                  setState(() => _picked = (_picked + 1) % offered.length),
              const SingleActivator(LogicalKeyboardKey.arrowUp): () =>
                  setState(() => _picked = (_picked <= 0 ? offered.length : _picked) - 1),
            },
          },
          child: Column(
            mainAxisSize: MainAxisSize.min,
            children: [
              if (above) ...types,
              TextField(
                controller: _text,
                focusNode: _focus,
                autocorrect: false,
                enableSuggestions: false,
                style: const TextStyle(fontSize: 14),
                decoration: InputDecoration(
                  hintText: s.head
                      ? tr('The table’s name')
                      : tr('name type, such as price {0}', [(_rules['types'] as List).first]),
                  suffixIcon: IconButton(
                    tooltip: tr('Done'),
                    icon: const Icon(Icons.keyboard_return, size: 18),
                    onPressed: entered,
                  ),
                ),
                onEditingComplete: entered,
              ),
              if (!above) ...types,
            ],
          ),
        ),
      ),
    );
  }

  // ------------------------------------------------------ files and database

  /// The whole of a table: its indexes, checks and the rest.
  Future<void> open(PlanTable t) async {
    final draft = Draft.of(PlanTable._whole(t.design));
    final names = {for (final c in draft.columns) c: c.name};
    final done = await DesignPage.plan(context, widget.app, widget.w, draft, [
      for (final o in plan.tables)
        if (!o.isView && o.schema == t.schema) o.design,
    ]);
    if (done != true || !mounted) return;
    final name = draft.name.trim();
    if (name != t.name && plan.of(name, t.schema) != null) return say(context, tr('There is a {0} already.', [name]));
    change(() {
      // Others follow its names.
      for (final e in names.entries) {
        if (!draft.columns.contains(e.key)) plan.dropColumn(t, e.value);
      }
      final left = {
        for (final e in names.entries)
          if (draft.columns.contains(e.key)) e.key: e.value,
      };
      // Through names nobody has, as two may have changed places.
      for (final (i, old) in left.values.indexed) {
        plan.renameColumn(t, old, '\u0000$i');
      }
      for (final (i, c) in left.keys.indexed) {
        plan.renameColumn(t, '\u0000$i', c.name.trim());
      }
      plan.renameTable(t, name);
      t.design = PlanTable._whole({
        ...draft.after,
        for (final k in const ['schema', 'was_schema']) k: ?t.design[k],
      });
    });
  }

  /// Tables and views of the database, chosen by the user, as they are there.
  Future<void> take() async {
    try {
      final all = await readDrawing(widget.w, plan.schemas);
      if (!mounted) return;
      final left = [
        for (final t in all)
          if (plan.of(t.name, t.schema) == null) t,
      ];
      if (left.isEmpty) {
        return say(context, all.isEmpty ? tr('The database has no tables yet.') : tr('All of its tables are here.'));
      }
      final names = await showDialog<Set<String>>(
        context: context,
        builder: (_) => _Choose(
          [for (final t in left) t.path],
          views: {
            for (final t in left)
              if (t.isView) t.path,
          },
        ),
      );
      if (names == null || names.isEmpty || !mounted) return;
      final came = [
        for (final t in left)
          if (names.contains(t.path)) t,
      ];
      change(() => plan.tables.addAll(came));
      await _place(of: came);
    } on CoreError catch (e) {
      if (mounted) fail(context, e.message);
    }
  }

  Future<void> apply() async {
    if (_spot != null && !_write()) return;
    final made = await ComparePage.apply(context, widget.app, widget.w, plan.drawing);
    if (made == null || !mounted) return;
    // What was made is known by the database's own words from now on.
    try {
      final now = await readDrawing(made, plan.schemas);
      if (!mounted) return;
      final capitals = {for (final t in now) t.path.toLowerCase(): t};
      change(() {
        for (final t in plan.tables) {
          final there = now.where((n) => n.path == t.path).firstOrNull ?? capitals[t.path.toLowerCase()];
          final same =
              there != null &&
              there.isView == t.isView &&
              (t.isView ||
                  setEquals(
                    {for (final c in there.columns) (c['name'] as String).toLowerCase()},
                    {for (final c in t.columns) (c['name'] as String).toLowerCase()},
                  ));
          if (same) t.design = there.design;
        }
      });
    } on CoreError catch (e) {
      if (mounted) fail(context, e.message);
    }
  }

  static List<XTypeGroup> get _files => [
    XTypeGroup(label: tr('Diagram'), extensions: const ['json']),
  ];
  static const _keptIn = 'diagrams';

  Future<Json> _kept() async => {
    ...?(await Core.slow({'op': 'setting', 'name': _keptIn}) as Json?),
  };

  Future<bool> save({bool as = false}) async {
    if (_spot != null && !_write()) return false;
    final text = plan.write();
    try {
      if (hasFiles) {
        var path = as ? null : _path;
        path ??= (await getSaveLocation(suggestedName: 'schema.diagram.json', acceptedTypeGroups: _files))?.path;
        if (path == null) return false;
        await File(path).writeAsString(text, flush: true);
        _path = path;
      } else {
        // Phones keep it in the app.
        final name = as || _path == null ? await _askName() : _path;
        if (name == null) return false;
        final all = await _kept()
          ..[name] = text;
        await Core.slow({'op': 'set_setting', 'name': _keptIn, 'value': all});
        _path = name;
      }
    } on FileSystemException catch (e) {
      if (mounted) fail(context, tr('Not saved: {0}', [e.osError?.message ?? e.message]));
      return false;
    } on CoreError catch (e) {
      if (mounted) fail(context, e.message);
      return false;
    }
    if (mounted) setState(() => _saved = text);
    return true;
  }

  Future<String?> _askName() {
    final name = TextEditingController(text: _path ?? '');
    return showDialog<String>(
      context: context,
      builder: (context) => AlertDialog(
        scrollable: true,
        title: Text(tr('Keep the diagram')),
        content: TextField(
          controller: name,
          autofocus: true,
          decoration: InputDecoration(labelText: tr('Name')),
        ),
        actions: [
          cancelButton(context),
          MainButton(tr('Keep'), () => name.text.trim().isEmpty ? null : Navigator.pop(context, name.text.trim())),
        ],
      ),
    );
  }

  Future<void> _open() async {
    if (!await _leave()) return;
    if (!mounted) return;
    if (hasFiles) {
      final f = await openFile(acceptedTypeGroups: _files);
      if (f != null) await openAt(f.path);
      return;
    }
    final all = await _kept();
    if (!mounted) return;
    if (all.isEmpty) return say(context, tr('No diagram is kept yet.'));
    final name = await showDialog<String>(
      context: context,
      builder: (context) => SimpleDialog(
        title: Text(tr('Open a diagram')),
        children: [
          for (final n in all.keys) SimpleDialogOption(onPressed: () => Navigator.pop(context, n), child: Text(n)),
        ],
      ),
    );
    if (name != null && mounted) _take(all[name] as String, name);
  }

  Future<void> openAt(String path) async {
    try {
      final text = await File(path).readAsString();
      if (mounted) _take(text, path);
    } on FileSystemException catch (e) {
      if (mounted) say(context, e.osError?.message ?? e.message);
    }
  }

  void _take(String text, String path) {
    try {
      final p = Plan.read(text);
      if (p.kind != plan.kind) {
        return say(context, tr('It is for {0}: open it beside a connection to one.', [_kinds[p.kind] ?? p.kind]));
      }
      setState(() {
        plan = p;
        _path = path;
        _saved = p.write();
        _past.clear();
        _future.clear();
        _choose(null);
        _draw();
        _fit = true;
      });
    } on FormatException catch (e) {
      fail(context, e.message);
    }
  }

  /// Whether the plan may go: it is saved, or not wanted.
  Future<bool> _leave() async {
    if (_spot != null && !_write()) return false;
    if (!edited) return true;
    final yes = await showDialog<bool>(
      context: context,
      builder: (context) => AlertDialog(
        scrollable: true,
        title: Text(tr('Save the diagram?')),
        content: Text(tr('It was changed and not saved yet.')),
        actions: [
          cancelButton(context),
          OtherButton(tr('Don’t save'), () => Navigator.pop(context, false), loses: true),
          MainButton(tr('Save'), () => Navigator.pop(context, true)),
        ],
      ),
    );
    if (yes == null || !mounted) return false;
    return !yes || await save();
  }

  // --------------------------------------------------------------- the page

  void _remove() {
    if (_spot != null) return;
    if (line case final n?) {
      final r = _relationOf(n);
      if (r != null) change(() => r.$1.relations.remove(r.$2));
      setState(() => line = null);
      _changes.value++;
      return;
    }
    final t = chosen;
    if (t == null) return;
    if (field case final f?) return change(() => plan.dropColumn(t, f));
    change(() => plan.drop(t));
    setState(() => _choose(null));
  }

  Widget _card(List<Widget> children) => Card(
    elevation: 4,
    child: Padding(
      padding: const EdgeInsets.fromLTRB(16, 8, 8, 8),
      child: Wrap(spacing: 8, crossAxisAlignment: WrapCrossAlignment.center, children: children),
    ),
  );

  bool _roomy(Size s) => s.width >= 700 && s.height >= 400;

  // ------------------------------------------------ a relation's properties

  /// Which of a relation's fields go with it; null: none of it is to be.
  Future<List<String>?> _without(PlanTable t, Json k) async {
    final spare = plan.spare(t, k);
    if (spare.every((c) => t.column(c)!['was'] == null)) return spare;
    final fields = [for (final c in spare) '${t.name}.$c'].join(', ');
    return showDialog<List<String>>(
      context: context,
      builder: (context) => AlertDialog(
        title: Text(tr('Drop {0} too?', [fields])),
        content: Text(
          tr('It is not needed any more, but rows may hold values in it. They are lost once you apply the diagram.'),
        ),
        actions: [
          cancelButton(context),
          OtherButton(tr('Drop'), () => Navigator.pop(context, spare), loses: true),
          MainButton(tr('Keep'), () => Navigator.pop(context, <String>[])),
        ],
      ),
    );
  }

  Future<void> turn(PlanTable t, Json k) async {
    if (t.key.isEmpty) return say(context, tr('{0} has no key to refer to.', [t.name]));
    final without = await _without(t, k);
    if (without == null || !mounted) return;
    late Json now;
    change(() => now = plan.turn(t, k, without));
    var n = 0;
    while (_relationOf(n) != null && !identical(_relationOf(n)!.$2, now)) {
      n++;
    }
    setState(() => _choose(null, relation: n));
    _changes.value++;
  }

  Future<void> between(PlanTable t, Json k) async {
    if (t.key.isEmpty || plan.target(t, k)!.key.isEmpty) {
      return say(context, tr('Both tables need a key first.'));
    }
    final without = await _without(t, k);
    if (without == null || !mounted) return;
    PlanTable? made;
    final cascade = (_rules['on_delete'] as List).contains('cascade');
    change(() => made = plan.between(t, k, without, cascade: cascade));
    setState(() => _choose(plan.tables.indexOf(made!)));
    _changes.value++;
    if (k['was'] != null) {
      say(context, tr('{0} is made empty: which rows belong together now is not copied to it.', [made!.name]));
    }
  }

  /// Of the chosen relation; each change is on the paper at once.
  Widget _properties() {
    final r = line == null ? null : _relationOf(line!);
    if (r == null) return const SizedBox.shrink();
    final (t, k) = r;
    final own = (k['columns'] as List).cast<String>(), other = plan.target(t, k)!, to = other.name;
    final one = t.once(own), keyed = own.every(t.key.contains), itself = other == t;
    final quiet = TextStyle(fontSize: 12, color: Theme.of(context).colorScheme.onSurfaceVariant);
    Widget choice(String label, String value, Map<String, String> all, void Function(String) set) =>
        DropdownButtonFormField<String>(
          key: ValueKey((label, value, line)),
          initialValue: value,
          isExpanded: true,
          decoration: InputDecoration(labelText: label),
          items: [
            for (final e in all.entries)
              DropdownMenuItem(
                value: e.key,
                child: Text(e.value, overflow: TextOverflow.ellipsis),
              ),
          ],
          onChanged: (v) => v == null || v == value ? null : set(v),
        );
    return Column(
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.start,
      spacing: 14,
      children: [
        Text(
          '${t.name}.${own.join(', ')} → $to.${(k['to_columns'] as List).join(', ')}',
          style: const TextStyle(fontWeight: FontWeight.w600),
        ),
        _RelationName(
          key: ObjectKey(k),
          name: k['name'] as String,
          typing: (on) => mounted ? setState(() => _naming = on) : null,
          said: (s) => change(() => k['name'] = s),
        ),
        Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          spacing: 6,
          children: [
            choice(
              tr('Kind of relation'),
              one ? 'one' : 'many',
              {'one': tr('One to one'), 'many': tr('Many to one'), 'both': tr('Many to many')},
              (v) {
                if (v == 'both') {
                  between(t, k).ignore();
                } else if (v == 'many' && setEquals({...t.key}, {...own})) {
                  say(context, tr('It is the key of {0}, so it is there once.', [t.name]));
                } else {
                  change(() => plan.setOne(t, k, v == 'one'));
                }
                // The field shows again what is so.
                setState(() {});
                _changes.value++;
              },
            ),
            Text(
              one
                  ? tr('At most one row of {0} refers to a row of {1}.', [t.name, to])
                  : tr('Any number of rows of {0} can refer to the same row of {1}.', [t.name, to]),
              style: quiet,
            ),
          ],
        ),
        SwitchListTile(
          contentPadding: EdgeInsets.zero,
          dense: true,
          title: Text(tr('Required')),
          subtitle: Text(tr('No row of {0} without it', [t.name])),
          value: plan.needed(t, k),
          onChanged: keyed ? null : (on) => change(() => plan.setNeeded(t, k, on)),
        ),
        for (final (label, rule) in [
          (tr('When that row is deleted'), 'on_delete'),
          (tr('When its key changes'), 'on_update'),
        ])
          if ((_rules[rule] as List).isNotEmpty)
            choice(label, (_rules[rule] as List).contains(k[rule]) ? k[rule] as String : 'no action', {
              for (final a in (_rules[rule] as List).cast<String>())
                if (a != 'set null' || !keyed) a: ruleText(a),
            }, (a) => change(() => plan.setRule(t, k, rule, a))),
        if (_rules['late'] == true) ...[
          choice(tr('When it is checked'), k['late'] as String? ?? '', lateTexts(), (a) => change(() => setLate(k, a))),
          SwitchListTile(
            contentPadding: EdgeInsets.zero,
            dense: true,
            title: Text(tr('Existing rows too')),
            subtitle: Text(tr('Off: only new and changed rows are checked')),
            value: k['unchecked'] != true,
            onChanged: (on) => change(() => setUnchecked(k, !on)),
          ),
        ],
        Wrap(
          spacing: 8,
          children: [
            if (!itself)
              TextButton.icon(
                onPressed: () => turn(t, k).ignore(),
                icon: const Icon(Icons.swap_horiz, size: 18),
                label: Text(tr('Turn it round')),
              ),
            TextButton(onPressed: () => open(t), child: Text(tr('The table…'))),
            TextButton(onPressed: _remove, child: Text(tr('Take it out'))),
          ],
        ),
      ],
    );
  }

  /// The same, where there is no room beside the paper.
  void properties() => showModalBottomSheet<void>(
    context: context,
    isScrollControlled: true,
    showDragHandle: true,
    useSafeArea: true,
    builder: (context) => ListenableBuilder(
      listenable: _changes,
      builder: (context, _) {
        // Taken out, or a table now.
        if (line == null || _relationOf(line!) == null) {
          WidgetsBinding.instance.addPostFrameCallback((_) {
            if (context.mounted && (ModalRoute.of(context)?.isCurrent ?? false)) Navigator.pop(context);
          });
        }
        return SingleChildScrollView(
          padding: EdgeInsets.fromLTRB(16, 0, 16, 16 + MediaQuery.viewInsetsOf(context).bottom),
          child: _properties(),
        );
      },
    ),
  ).ignore();

  Widget? _about() {
    final outline = TextStyle(fontSize: 13, color: Theme.of(context).colorScheme.outline);
    const bold = TextStyle(fontWeight: FontWeight.w600);
    if (_next case final next?) {
      return _card([
        Text(switch (next) {
          _Next.refer => tr('Tap the table {0} refers to', [chosen?.name]),
          _Next.join => tr('Tap the table to join {0} with', [chosen?.name]),
          _Next.field => tr('Tap the field {0}.{1} refers to', [chosen?.name, field]),
        }),
        TextButton(onPressed: () => setState(() => _next = null), child: Text(tr('Cancel'))),
      ]);
    }
    if (line case final n?) {
      final r = n < drawing!.relations.length ? _relationOf(n) : null;
      if (r == null) return null;
      final (t, k) = r;
      return _card([
        Text(
          '${t.name}.${(k['columns'] as List).join(', ')} → ${k['to']}.${(k['to_columns'] as List).join(', ')}',
          style: bold,
        ),
        TextButton(onPressed: properties, child: Text(tr('Properties…'))),
        TextButton(onPressed: _remove, child: Text(tr('Take it out'))),
      ]);
    }
    final t = chosen;
    if (t == null) return null;
    if (field case final f?) {
      final c = t.column(f);
      if (c == null) return null;
      final keyed = t.key.contains(f), fixed = _rules['alter_key'] != true && t.design['was'] != null;
      return _card([
        Text('${t.name}.$f', style: bold),
        Text('${c['type_name']}', style: outline),
        if (types.wrong('${c['type_name']}') case final why?)
          Text(why, style: TextStyle(color: Theme.of(context).colorScheme.error)),
        TextButton(onPressed: () => _type((table: t, column: f, head: false)), child: Text(tr('Rename, retype'))),
        FilterChip(
          label: Text(tr('Key')),
          selected: keyed,
          onSelected: fixed
              ? null
              : (on) => change(() {
                  on ? t.key.add(f) : t.key.remove(f);
                  if (on) c['nullable'] = false;
                }),
        ),
        FilterChip(
          label: Text(tr('May be NULL')),
          selected: c['nullable'] == true,
          onSelected: keyed ? null : (on) => change(() => c['nullable'] = on),
        ),
        TextButton(onPressed: () => setState(() => _next = _Next.field), child: Text(tr('Refers to…'))),
        TextButton(onPressed: _remove, child: Text(tr('Take it out'))),
      ]);
    }
    return _card([
      Text(t.name, style: bold),
      Text(tr('{0} fields', [t.columns.length]), style: outline),
      if (t.isView) ...[
        TextButton(onPressed: () => query(t), child: Text(tr('Its query…'))),
        if (plan.several) _mover(t),
        TextButton(onPressed: _remove, child: Text(tr('Take it out'))),
      ] else ...[
        TextButton(onPressed: () => _type((table: t, column: null, head: false)), child: Text(tr('Add field'))),
        TextButton(onPressed: () => _type((table: t, column: null, head: true)), child: Text(tr('Rename'))),
        TextButton(onPressed: () => setState(() => _next = _Next.refer), child: Text(tr('Refers to…'))),
        TextButton(onPressed: () => setState(() => _next = _Next.join), child: Text(tr('Many to many…'))),
        if (_views.isNotEmpty)
          TextButton(
            onPressed: () => addView(of: [t]),
            child: Text(tr('View of it…')),
          ),
        if (plan.several) _mover(t),
        TextButton(onPressed: () => open(t), child: Text(tr('Everything…'))),
        TextButton(onPressed: _remove, child: Text(tr('Take it out'))),
      ],
    ]);
  }

  /// Its schema, and the others it can go to.
  Widget _mover(PlanTable t) => PopupMenuButton<String>(
    tooltip: tr('Schema'),
    onSelected: (s) => move(t, s),
    itemBuilder: (_) => [for (final s in plan.schemas) PopupMenuItem(value: s, enabled: s != t.schema, child: Text(s))],
    child: Padding(
      padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 10),
      child: Row(
        mainAxisSize: MainAxisSize.min,
        children: [
          Flexible(child: Text(tr('Schema: {0}', [t.schema]), overflow: TextOverflow.ellipsis)),
          const Icon(Icons.arrow_drop_down, size: 18),
        ],
      ),
    ),
  );

  @override
  Widget build(BuildContext context) {
    final t = Theme.of(context);
    final narrow = MediaQuery.sizeOf(context).width < 700;
    _lit(t.brightness);
    final name = _path == null ? tr('New diagram') : fileName(_path!).replaceAll(RegExp(r'(\.diagram)?\.json$'), '');
    final about = _about();
    final empty = plan.tables.isEmpty;
    Map<ShortcutActivator, VoidCallback> both(LogicalKeyboardKey k, VoidCallback f, {bool shift = false}) => {
      SingleActivator(k, meta: true, shift: shift): f,
      SingleActivator(k, control: true, shift: shift): f,
    };
    return PopScope(
      canPop: false,
      onPopInvokedWithResult: (gone, _) async {
        if (gone || !await _leave() || !context.mounted) return;
        Navigator.pop(context);
      },
      child: Scaffold(
        appBar: AppBar(
          title: Text('${edited ? '• ' : ''}$name', overflow: TextOverflow.ellipsis),
          actions: [
            if (!narrow) ...[
              IconButton(
                tooltip: tr('Take back'),
                icon: const Icon(Icons.undo),
                onPressed: _past.isEmpty ? null : undo,
              ),
              IconButton(
                tooltip: tr('Do again'),
                icon: const Icon(Icons.redo),
                onPressed: _future.isEmpty ? null : redo,
              ),
            ],
            IconButton(tooltip: tr('Add a table'), icon: const Icon(Icons.add_box_outlined), onPressed: addTable),
            narrow
                ? IconButton(
                    tooltip: tr('Apply to the database…'),
                    icon: const Icon(Icons.play_arrow),
                    onPressed: empty ? null : apply,
                  )
                : Padding(
                    padding: const EdgeInsets.symmetric(horizontal: 8),
                    child: MainButton(tr('Apply…'), empty ? null : apply),
                  ),
            PopupMenuButton<VoidCallback>(
              tooltip: tr('More'),
              onSelected: (f) => f(),
              itemBuilder: (_) => [
                if (narrow) ...[
                  PopupMenuItem(enabled: _past.isNotEmpty, value: undo, child: Text(tr('Take back'))),
                  PopupMenuItem(enabled: _future.isNotEmpty, value: redo, child: Text(tr('Do again'))),
                  const PopupMenuDivider(),
                ],
                PopupMenuItem(value: take, child: Text(tr('Tables from the database…'))),
                if (_views.isNotEmpty) PopupMenuItem(value: () => addView().ignore(), child: Text(tr('Add a view…'))),
                if (_rules['plan_schemas'] == true && widget.w.schemas.isNotEmpty)
                  PopupMenuItem(value: () => chooseSchemas().ignore(), child: Text(tr('Schemas…'))),
                PopupMenuItem(enabled: !empty, value: () => _place(all: true), child: Text(tr('Arrange again'))),
                const PopupMenuDivider(),
                PopupMenuItem(value: _open, child: Text(tr('Open…'))),
                PopupMenuItem(value: save, child: Text(tr('Save'))),
                PopupMenuItem(value: () => save(as: true), child: Text(tr('Save as…'))),
                if (hasFiles && !empty) ...[
                  const PopupMenuDivider(),
                  PopupMenuItem(value: () => _picture(widget.app, name, 'svg'), child: Text(tr('Picture as SVG…'))),
                  PopupMenuItem(value: () => _picture(widget.app, name, 'png'), child: Text(tr('Picture as PNG…'))),
                ],
              ],
            ),
          ],
        ),
        body: CallbackShortcuts(
          bindings: _spot != null || _naming
              ? const {}
              : {
                  ...both(LogicalKeyboardKey.keyZ, undo),
                  ...both(LogicalKeyboardKey.keyZ, redo, shift: true),
                  ...both(LogicalKeyboardKey.keyS, save),
                  const SingleActivator(LogicalKeyboardKey.delete): _remove,
                  const SingleActivator(LogicalKeyboardKey.backspace): _remove,
                  const SingleActivator(LogicalKeyboardKey.escape): () => setState(() {
                    _next = null;
                    _choose(null);
                  }),
                },
          child: Focus(
            focusNode: _keys,
            autofocus: true,
            child: LayoutBuilder(
              builder: (context, box) {
                _seen(box.biggest);
                final pulled = _pulled;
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
                              painter: _Painter(
                                drawing!,
                                DiagramColors(t.colorScheme),
                                _origin,
                                _scale,
                                _chosen,
                                field: field,
                                line: line,
                                pulled: pulled == null
                                    ? null
                                    : (plan.tables.indexOf(pulled.table), pulled.column, _world(_at)),
                              ),
                            ),
                          ),
                        ),
                      ),
                    ),
                    if (empty)
                      Center(
                        child: SingleChildScrollView(
                          padding: const EdgeInsets.all(24),
                          child: Column(
                            mainAxisSize: MainAxisSize.min,
                            children: [
                              Text(
                                tr('Draw the tables here; the database stays as it is until you apply them.'),
                                textAlign: TextAlign.center,
                              ),
                              const SizedBox(height: 16),
                              Wrap(
                                spacing: 8,
                                runSpacing: 8,
                                alignment: WrapAlignment.center,
                                children: [
                                  MainButton(tr('Add a table'), addTable),
                                  OutlinedButton(onPressed: take, child: Text(tr('Tables from the database…'))),
                                  OutlinedButton(onPressed: _open, child: Text(tr('Open…'))),
                                ],
                              ),
                            ],
                          ),
                        ),
                      )
                    else
                      Positioned(right: 12, top: 12, child: _zooms()),
                    if (_spot case final s?)
                      _editor(s)
                    else if (line != null && _roomy(box.biggest) && _relationOf(line!) != null)
                      Positioned(
                        right: 12,
                        top: 64,
                        width: 320,
                        child: ConstrainedBox(
                          constraints: BoxConstraints(maxHeight: box.maxHeight - 76),
                          child: Card(
                            elevation: 4,
                            child: SingleChildScrollView(padding: const EdgeInsets.all(16), child: _properties()),
                          ),
                        ),
                      )
                    else if (about != null)
                      Positioned(
                        left: 12,
                        right: 12,
                        // Not over what was tapped, or a second tap would miss it.
                        top: _where.dy > box.maxHeight / 2 ? 64 : null,
                        bottom: _where.dy > box.maxHeight / 2 ? null : 12,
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
            ),
          ),
        ),
      ),
    );
  }
}

/// Taken when it is entered or left.
class _RelationName extends StatefulWidget {
  const _RelationName({required this.name, required this.typing, required this.said, super.key});
  final String name;
  final ValueChanged<bool> typing;
  final ValueChanged<String> said;

  @override
  State<_RelationName> createState() => _RelationNameState();
}

class _RelationNameState extends State<_RelationName> {
  late final _text = TextEditingController(text: widget.name);

  void _take() {
    final now = _text.text.trim();
    if (now != widget.name) widget.said(now);
  }

  @override
  void dispose() {
    _text.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => Focus(
    skipTraversal: true,
    onFocusChange: (on) {
      widget.typing(on);
      if (!on) _take();
    },
    child: TextField(
      controller: _text,
      onSubmitted: (_) => _take(),
      decoration: InputDecoration(labelText: tr('Name'), hintText: tr('Made up if empty')),
    ),
  );
}

/// Which tables of the database are to be on the diagram.
class _Choose extends StatefulWidget {
  const _Choose(this.names, {this.views = const {}});
  final List<String> names;
  final Set<String> views;

  @override
  State<_Choose> createState() => _ChooseState();
}

class _ChooseState extends State<_Choose> {
  late final Set<String> _on = {...widget.names};

  @override
  Widget build(BuildContext context) => AlertDialog(
    title: Text(tr('Tables from the database')),
    content: SizedBox(
      width: 380,
      child: ListView(
        shrinkWrap: true,
        children: [
          CheckboxListTile(
            dense: true,
            controlAffinity: ListTileControlAffinity.leading,
            tristate: true,
            value: _on.isEmpty
                ? false
                : _on.length == widget.names.length
                ? true
                : null,
            onChanged: (_) =>
                setState(() => _on.length == widget.names.length ? _on.clear() : _on.addAll(widget.names)),
            title: Text(tr('All of them')),
          ),
          for (final n in widget.names)
            CheckboxListTile(
              dense: true,
              controlAffinity: ListTileControlAffinity.leading,
              value: _on.contains(n),
              onChanged: (on) => setState(() => on! ? _on.add(n) : _on.remove(n)),
              title: Text(n),
              secondary: widget.views.contains(n) ? const Icon(Icons.visibility_outlined, size: 18) : null,
            ),
        ],
      ),
    ),
    actions: [cancelButton(context), MainButton(tr('Add'), _on.isEmpty ? null : () => Navigator.pop(context, _on))],
  );
}

/// What a database has of a plan's schemas; of the one in use without any.
Future<List<PlanTable>> readDrawing(Workspace w, List<String> schemas) async {
  final all = await Core.slow({'op': 'drawing', 'conn': w.conn, 'schema': w.schema, 'schemas': schemas}) as Json;
  return [
    for (final part in const ['tables', 'views'])
      for (final t in (all[part] as List).cast<Json>()) PlanTable(t, Offset.zero),
  ];
}

/// The schemas a plan is about: the database's, and new ones.
class _Schemas extends StatefulWidget {
  const _Schemas({required this.there, required this.on, required this.used, required this.make});
  final List<String> there, on;
  final Set<String> used;
  final bool make;

  @override
  State<_Schemas> createState() => _SchemasState();
}

class _SchemasState extends State<_Schemas> {
  late final List<String> _all = {...widget.there, ...widget.on}.toList();
  late final Set<String> _on = {...widget.on};
  final _name = TextEditingController();

  @override
  void dispose() {
    _name.dispose();
    super.dispose();
  }

  void _add() {
    final n = _name.text.trim();
    if (n.isEmpty) return;
    setState(() {
      if (!_all.contains(n)) _all.add(n);
      _on.add(n);
      _name.clear();
    });
  }

  @override
  Widget build(BuildContext context) => AlertDialog(
    title: Text(tr('Schemas of the diagram')),
    content: SizedBox(
      width: 380,
      child: ListView(
        shrinkWrap: true,
        children: [
          for (final s in _all)
            CheckboxListTile(
              dense: true,
              controlAffinity: ListTileControlAffinity.leading,
              value: _on.contains(s),
              title: Text(s),
              subtitle: widget.used.contains(s)
                  ? Text(tr('has tables on the diagram'))
                  : widget.there.contains(s)
                  ? null
                  : Text(tr('is made with the diagram')),
              onChanged: widget.used.contains(s) && _on.contains(s)
                  ? null
                  : (on) => setState(() => on! ? _on.add(s) : _on.remove(s)),
            ),
          if (widget.make)
            Padding(
              padding: const EdgeInsets.only(top: 12),
              child: TextField(
                controller: _name,
                autocorrect: false,
                decoration: InputDecoration(
                  labelText: tr('A new schema'),
                  suffixIcon: IconButton(tooltip: tr('Add'), icon: const Icon(Icons.add), onPressed: _add),
                ),
                onSubmitted: (_) => _add(),
              ),
            ),
        ],
      ),
    ),
    actions: [
      cancelButton(context),
      MainButton(tr('Done'), () {
        _add();
        if (_on.isNotEmpty) {
          Navigator.pop(context, [
            for (final s in _all)
              if (_on.contains(s)) s,
          ]);
        }
      }),
    ],
  );
}

/// A view: its name, what it shows, and the query, which is written by
/// what is chosen until somebody writes it.
class _ViewForm extends StatefulWidget {
  const _ViewForm(this.page, this.v);
  final DesignerPageState page;
  final PlanTable v;

  static Future<Json?> ask(BuildContext context, DesignerPageState page, PlanTable v) =>
      showDialog<Json>(context: context, builder: (_) => _ViewForm(page, v));

  @override
  State<_ViewForm> createState() => _ViewFormState();
}

class _ViewFormState extends State<_ViewForm> {
  DesignerPageState get page => widget.page;
  Plan get plan => page.plan;
  late final _name = TextEditingController(text: widget.v.name);
  late final _sql = SqlController(page.widget.w.conn, text: widget.v.sql);
  late bool _kept = widget.v.kept;
  String? _wrong;

  /// As the query is now.
  List<(String, String)> _reads = const [];
  List<String> _shows = const [];
  List<PlanTable>? _made;

  @override
  void initState() {
    super.initState();
    _look();
    _sql.addListener(_look);
  }

  @override
  void dispose() {
    _name.dispose();
    _sql.dispose();
    super.dispose();
  }

  String? _seen;
  void _look() {
    if (_seen == _sql.text) return;
    _seen = _sql.text;
    try {
      // Beside the others, as a view may read from a view.
      final others = [
        for (final o in plan.views)
          if (o != widget.v) {...o.design}..remove('columns'),
      ];
      final all = Core.ask(
        page._core('drawing_shapes', {
          'plan': {
            ...plan.drawing,
            'views': [
              ...others,
              {...widget.v.design, 'sql': _sql.text, 'head': ''}..remove('columns'),
            ],
          },
        }),
      ) as List;
      final s = all.last as Json;
      _reads = [for (final r in (s['reads'] as List).cast<List<dynamic>>()) (r[0] as String, r[1] as String)];
      _shows = [for (final c in (s['columns'] as List).cast<List<dynamic>>()) c[0] as String];
    } on CoreError {
      _reads = const [];
      _shows = const [];
    }
    _made = page._made(widget.v, _sql.text, _reads);
    if (mounted) setState(() {});
  }

  void _choose(PlanTable t, bool on) {
    final of = [..._made!];
    on ? of.add(t) : of.remove(t);
    _sql.text = page._joined(of);
  }

  void _done() {
    final name = _name.text.trim();
    final taken = plan.of(name, widget.v.schema);
    final why = name.isEmpty
        ? tr('It needs a name.')
        : taken != null && taken != widget.v
        ? tr('There is a {0} already.', [name])
        : _sql.text.trim().isEmpty
        ? tr('It needs a query: choose what it reads from, or write one.')
        : null;
    if (why != null) return setState(() => _wrong = why);
    Navigator.pop(context, <String, dynamic>{'name': name, 'sql': _sql.text.trim(), 'materialized': _kept});
  }

  @override
  Widget build(BuildContext context) {
    final quiet = TextStyle(fontSize: 12, color: Theme.of(context).colorScheme.onSurfaceVariant);
    final both = page._views.length > 1;
    return AlertDialog(
      scrollable: true,
      title: Text(tr('View')),
      content: SizedBox(
        width: 560,
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          mainAxisSize: MainAxisSize.min,
          spacing: 14,
          children: [
            TextField(
              controller: _name,
              autofocus: true,
              autocorrect: false,
              decoration: InputDecoration(labelText: tr('Name')),
            ),
            Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              spacing: 6,
              children: [
                Text(tr('Reads from')),
                Wrap(
                  spacing: 6,
                  runSpacing: 6,
                  children: [
                    for (final t in plan.tables)
                      if (t != widget.v)
                        FilterChip(
                          label: Text(t.path),
                          selected: _reads.contains((t.schema, t.name)),
                          onSelected: _made == null ? null : (on) => _choose(t, on),
                        ),
                  ],
                ),
                if (_made == null)
                  Text(tr('The query was written by hand: what it reads from is changed there.'), style: quiet),
              ],
            ),
            TextField(
              controller: _sql,
              minLines: 4,
              maxLines: 12,
              autocorrect: false,
              enableSuggestions: false,
              style: const TextStyle(fontFamily: codeFont, fontFamilyFallback: codeFonts, fontSize: 13),
              decoration: InputDecoration(labelText: tr('Query'), hintText: 'SELECT …', alignLabelWithHint: true),
            ),
            if (_shows.isNotEmpty) Text(tr('Shows: {0}', [_shows.join(', ')]), style: quiet),
            if (both || _kept)
              SwitchListTile(
                contentPadding: EdgeInsets.zero,
                dense: true,
                title: Text(tr('Keeps its rows (materialized)')),
                subtitle: Text(tr('Quick to read, and as old as its last refresh.')),
                value: _kept,
                onChanged: both ? (on) => setState(() => _kept = on) : null,
              ),
            if (_wrong case final w?) Wrong(w),
          ],
        ),
      ),
      actions: [cancelButton(context), MainButton(tr('Done'), _done)],
    );
  }
}
