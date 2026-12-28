// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

/// Functions, procedures and triggers on a page of their own: what each is
/// given and gives back, when a trigger runs and whether it is on, with a
/// form to call one and another to make a trigger.
library;

import 'dart:async';

import 'package:material_ui/material_ui.dart';

import 'core.dart';
import 'design.dart';
import 'model.dart';
import 'objects.dart';
import 'stepping.dart';
import 'words.dart';
import 'ui.dart';

/// What this database can do with them; null: they are not known here.
Json? routinesOf(Workspace? w) => w?.design?['routines'] as Json?;

/// A function, procedure or trigger as the core tells it.
class Routine {
  Routine(this.json);
  final Json json;

  String get word => json['word'] as String;
  String get name => json['name'] as String;
  String get table => json['table'] as String;
  String get returns => json['returns'] as String;
  String get comment => json['comment'] as String;
  bool get callable => json['callable'] == true;
  bool get broken => json['broken'] == true;
  bool? get on => json['on'] as bool?;
  String get reach => json['reach'] as String? ?? '';
  Json? get fires => json['fires'] as Json?;
  List<Json> get args => (json['args'] as List).cast<Json>();

  /// Its name without the types, which stand beside it in their own words.
  String get plain => args.isEmpty && !name.endsWith('()') ? name : name.split('(').first;

  /// `(x integer, y text)`.
  String get taken => !callable && fires != null
      ? ''
      : '(${args.map((a) => [if (a['mode'] != 'in') a['mode'], if (a['name'] != '') a['name'], a['type_name']].join(' ')).join(', ')})';

  /// `before insert or update, on orders`.
  String get when {
    final f = fires!;
    final events = (f['events'] as List).join(' / ');
    return [
      if (word == 'EVENT TRIGGER') ...[
        f['moment'],
        if (events.isNotEmpty) events,
      ] else ...[
        '${f['moment']} $events',
        if (f['each_row'] == true) tr('for each row') else tr('once a statement'),
        if (f['when'] != '') tr('only if {0}', [f['when']]),
      ],
      if (f['calls'] != '') tr('calls {0}', [f['calls']]),
    ].join(' · ');
  }

  bool matches(String words) =>
      '$name $table $returns $comment ${fires?['calls'] ?? ''}'.toLowerCase().contains(words.trim().toLowerCase());
}

class RoutinesPage extends StatefulWidget {
  const RoutinesPage(this.app, this.w, {super.key});
  final AppState app;
  final Workspace w;

  static Future<void> show(BuildContext context, AppState app, Workspace w) =>
      Navigator.of(context).push(MaterialPageRoute<void>(builder: (_) => RoutinesPage(app, w)));

  @override
  State<RoutinesPage> createState() => RoutinesPageState();
}

class RoutinesPageState extends State<RoutinesPage> {
  Workspace get w => widget.w;
  final _words = TextEditingController();
  List<Routine>? all;
  String? error;

  /// The kind in view; null: every one.
  String? kind;

  static const _labels = {
    'FUNCTION': 'Functions',
    'PROCEDURE': 'Procedures',
    'TRIGGER': 'Triggers',
    'EVENT TRIGGER': 'Event triggers',
  };

  @override
  void initState() {
    super.initState();
    unawaited(read());
  }

  @override
  void dispose() {
    _words.dispose();
    super.dispose();
  }

  Future<void> read() async {
    try {
      final r = await Core.slow({'op': 'routines', 'conn': w.conn, 'schema': w.schema}) as List;
      if (!mounted) return;
      setState(() {
        all = [for (final x in r.cast<Json>()) Routine(x)];
        error = null;
      });
    } on CoreError catch (e) {
      if (mounted) setState(() => error = e.message);
    }
  }

  void _leave() => Navigator.of(context).pop();

  /// Its SQL is opened behind this page, which makes room for it.
  Future<void> open(Routine r) async {
    final before = widget.app.active;
    await openObject(context, widget.app, w, r.json);
    if (mounted && widget.app.active != before) _leave();
  }

  Future<void> call(Routine r) async {
    final sql = await showDialog<String>(context: context, builder: (_) => CallForm(w, r));
    if (sql == null || !mounted) return;
    widget.app.page(w, sql).runWhenReady();
    _leave();
  }

  /// Whether its steps can be recorded: of a trigger, those of its function.
  bool _steps(Routine r) {
    final calls = '${r.fires?['calls'] ?? ''}'.split('(').first;
    final own = calls.isEmpty ? r : all?.where((x) => x.word == 'FUNCTION' && x.plain == calls).firstOrNull;
    return own?.json['language'] == 'plpgsql' && own!.returns != 'event_trigger';
  }

  Future<void> stepThrough(Routine r) async {
    var sql = '';
    if (r.callable) {
      final given = await showDialog<String>(
        context: context,
        builder: (_) => CallForm(w, r, go: tr('Step through')),
      );
      if (given == null || !mounted) return;
      sql = given;
    }
    await SteppingPage.show(context, widget.app, w, r.json, sql);
  }

  Future<void> turn(Routine r, bool on) async {
    final request = {'object': r.json, 'on': on};
    try {
      final sql = Core.ask({'op': 'routine_switched', 'conn': w.conn, ...request}) as String;
      if (!on) {
        final yes = await showDialog<bool>(
          context: context,
          builder: (context) => AlertDialog(
            scrollable: true,
            title: Text(tr('Switch {0} off?', [r.name])),
            content: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              mainAxisSize: MainAxisSize.min,
              children: [
                Text(
                  r.callable
                      ? tr('Until it is switched on again, whatever calls it fails, for anybody.')
                      : tr(
                          'Until it is switched on again it does not run, for anybody. What changes meanwhile is not made up for.',
                        ),
                ),
                const SizedBox(height: 12),
                SqlView(w.conn, sql),
              ],
            ),
            actions: [cancelButton(context), MainButton(tr('Switch off'), () => Navigator.pop(context, true))],
          ),
        );
        if (yes != true || !mounted) return;
      }
      await applyDesign(
        context,
        widget.app,
        w,
        {'op': 'routine_switch', ...request},
        sql: sql,
        done: on ? tr('{0} is on.', [r.name]) : tr('{0} is off.', [r.name]),
      );
    } on CoreError catch (e) {
      if (mounted) fail(context, e.message);
    }
    if (mounted) await read();
  }

  Future<void> drop(Routine r) async {
    await dropObject(context, widget.app, w, r.json);
    if (mounted) await read();
  }

  /// A trigger by choices; [of]: that one, changed.
  Future<void> trigger([Routine? of]) async {
    final sql = await showDialog<String>(
      context: context,
      builder: (_) => TriggerForm(
        w,
        of: of,
        functions: [
          for (final r in all ?? const <Routine>[])
            if (r.word == 'FUNCTION' && r.returns == 'trigger') r.plain,
        ],
      ),
    );
    if (sql == null || !mounted) return;
    widget.app.page(w, sql);
    _leave();
  }

  void _new(Json sort) {
    widget.app.page(w, sort['template'] as String);
    _leave();
  }

  @override
  Widget build(BuildContext context) {
    final can = routinesOf(w);
    final kinds = [
      for (final s in objectSorts(w))
        if (_labels.containsKey(s['word'])) s,
    ];
    final shown = [
      for (final r in all ?? const <Routine>[])
        if ((kind == null || r.word == kind) && r.matches(_words.text)) r,
    ];
    return Scaffold(
      appBar: AppBar(
        title: Text(tr('Functions and triggers'), overflow: TextOverflow.ellipsis),
        actions: [
          IconButton(tooltip: tr('Read it again'), icon: const Icon(Icons.refresh), onPressed: read),
          PopupMenuButton<VoidCallback>(
            tooltip: tr('New'),
            icon: const Icon(Icons.add),
            enabled: !w.readOnly,
            onSelected: (f) => f(),
            itemBuilder: (_) => [
              for (final s in kinds)
                PopupMenuItem(
                  value: s['word'] == 'TRIGGER' && can != null ? () => trigger().ignore() : () => _new(s),
                  child: Text(tr('New {0}…', [tr((s['word'] as String).toLowerCase())])),
                ),
            ],
          ),
        ],
      ),
      body: SafeArea(
        child: Column(
          children: [
            Padding(
              padding: const EdgeInsets.fromLTRB(16, 12, 16, 4),
              child: TextField(
                controller: _words,
                autocorrect: false,
                onChanged: (_) => setState(() {}),
                decoration: InputDecoration(
                  hintText: tr('Find by name, table or type'),
                  prefixIcon: const Icon(Icons.search, size: 18),
                ),
              ),
            ),
            Padding(
              padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 4),
              child: Align(
                alignment: Alignment.centerLeft,
                child: Wrap(
                  spacing: 6,
                  runSpacing: 6,
                  children: [
                    for (final (word, label) in [
                      (null, tr('All')),
                      for (final s in kinds) (s['word'] as String, tr(s['label'] as String)),
                    ])
                      ChoiceChip(
                        label: Text(label),
                        selected: kind == word,
                        onSelected: (_) => setState(() => kind = word),
                      ),
                  ],
                ),
              ),
            ),
            Expanded(
              child: error != null
                  ? SingleChildScrollView(padding: const EdgeInsets.all(16), child: Wrong(error!))
                  : all == null
                  ? const Nothing.yet()
                  : shown.isEmpty
                  ? Nothing(
                      all!.isEmpty
                          ? tr('There are no functions or triggers here yet.')
                          : tr('None of them is like that.'),
                    )
                  : ListView.separated(
                      padding: const EdgeInsets.only(bottom: 16),
                      itemCount: shown.length,
                      separatorBuilder: (_, _) => const Divider(height: 1),
                      itemBuilder: (context, i) => _line(context, shown[i]),
                    ),
            ),
          ],
        ),
      ),
    );
  }

  Widget _line(BuildContext context, Routine r) {
    final c = Theme.of(context).colorScheme;
    final quiet = TextStyle(fontSize: 12.5, color: c.onSurfaceVariant);
    final off = r.on == false;
    return ListTile(
      key: ValueKey('${r.word} ${r.json['id']}'),
      leading: Tooltip(
        message: tr(r.word.toLowerCase()),
        child: Icon(objectIcon(r.word), color: off ? c.outline : c.primary),
      ),
      title: Text.rich(
        TextSpan(
          text: r.plain,
          children: [
            TextSpan(text: r.taken, style: quiet),
            if (r.table.isNotEmpty) TextSpan(text: tr('  on {0}', [r.table]), style: quiet),
          ],
        ),
        maxLines: 2,
        overflow: TextOverflow.ellipsis,
        style: TextStyle(color: off ? c.outline : null),
      ),
      subtitle: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Text(
            [
              if (off) tr('off'),
              if (r.fires != null) r.when,
              if (r.word == 'FUNCTION' && r.returns.isNotEmpty) tr('gives {0}', [r.returns]),
              if (r.json['language'] != '') r.json['language'],
              if (r.json['definer'] == true) tr('with its owner’s rights'),
              if (r.reach == 'database') tr('reads this database only'),
              if (r.reach == 'server') tr('reads this server only'),
            ].join(' · '),
            style: quiet,
            maxLines: 3,
            overflow: TextOverflow.ellipsis,
          ),
          if (r.comment.isNotEmpty) Text(r.comment, style: quiet, maxLines: 2, overflow: TextOverflow.ellipsis),
          if (r.broken)
            Text(tr('It does not work as it is: open it to see why'), style: quiet.copyWith(color: c.error)),
        ],
      ),
      onTap: () => open(r).ignore(),
      trailing: Row(
        mainAxisSize: MainAxisSize.min,
        children: [
          if (r.on case final on?)
            Tooltip(
              message: on ? tr('It is on') : tr('It is off'),
              child: Switch(value: on, onChanged: w.readOnly ? null : (v) => turn(r, v).ignore()),
            ),
          if (r.callable)
            IconButton(tooltip: tr('Run it…'), icon: const Icon(Icons.play_arrow), onPressed: () => call(r).ignore()),
          PopupMenuButton<VoidCallback>(
            tooltip: tr('More'),
            icon: const Icon(Icons.more_vert),
            onSelected: (f) => f(),
            itemBuilder: (_) => [
              if (r.callable) PopupMenuItem(value: () => call(r).ignore(), child: Text(tr('Run it…'))),
              if (_steps(r))
                PopupMenuItem(
                  enabled: !w.readOnly,
                  value: () => stepThrough(r).ignore(),
                  child: Text(tr('Step through…')),
                ),
              PopupMenuItem(value: () => open(r).ignore(), child: Text(tr('Open its SQL'))),
              // Where it has a body of its own, that is in its SQL.
              if (r.word == 'TRIGGER' && routinesOf(w)?['calls'] == true && r.fires?['constraint'] != true)
                PopupMenuItem(enabled: !w.readOnly, value: () => trigger(r).ignore(), child: Text(tr('When it runs…'))),
              PopupMenuItem(enabled: !w.readOnly, value: () => drop(r).ignore(), child: Text(tr('Drop…'))),
            ],
          ),
        ],
      ),
    );
  }
}

/// A value for each argument, and the SQL that comes of them.
class CallForm extends StatefulWidget {
  const CallForm(this.w, this.r, {this.go, super.key});
  final Workspace w;
  final Routine r;

  /// The button that goes on, if not `Run`.
  final String? go;

  @override
  State<CallForm> createState() => _CallFormState();
}

enum _As { value, nothing, left }

class _CallFormState extends State<CallForm> {
  List<Json> get _args => widget.r.args;
  late final _texts = [for (final _ in _args) TextEditingController()];

  /// What may be left out is, until something is typed.
  late final _as = [for (final a in _args) a['optional'] == true ? _As.left : _As.value];
  String _sql = '';
  String? _wrong;

  @override
  void initState() {
    super.initState();
    _write();
  }

  @override
  void dispose() {
    for (final t in _texts) {
      t.dispose();
    }
    super.dispose();
  }

  void _write() {
    try {
      _sql = Core.ask({
        'op': 'routine_call',
        'conn': widget.w.conn,
        'routine': widget.r.json,
        'args': [
          for (final (i, how) in _as.indexed)
            {'left': how == _As.left, 'value': how == _As.value ? _texts[i].text : null},
        ],
      }) as String;
      _wrong = null;
    } on CoreError catch (e) {
      _wrong = e.message;
    }
  }

  void _set(int i, _As how) => setState(() {
    _as[i] = how;
    if (how != _As.value) _texts[i].clear();
    _write();
  });

  Widget _field(int i) {
    final a = _args[i], name = a['name'] as String;
    return TextField(
      controller: _texts[i],
      autofocus: i == 0,
      autocorrect: false,
      onChanged: (_) => setState(() {
        _as[i] = _As.value;
        _write();
      }),
      decoration: InputDecoration(
        labelText: '${name.isEmpty ? '${i + 1}.' : name}  ${a['type_name']}',
        floatingLabelBehavior: FloatingLabelBehavior.always,
        hintText: switch (_as[i]) {
          _As.value => null,
          _As.nothing => 'NULL',
          _As.left => tr('its default'),
        },
        suffixIcon: PopupMenuButton<_As>(
          tooltip: tr('NULL or default'),
          icon: const Icon(Icons.arrow_drop_down),
          onSelected: (how) => _set(i, how),
          itemBuilder: (_) => [
            PopupMenuItem(value: _As.value, child: Text(tr('A value'))),
            const PopupMenuItem(value: _As.nothing, child: Text('NULL')),
            if (a['optional'] == true) PopupMenuItem(value: _As.left, child: Text(tr('Its default'))),
          ],
        ),
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final given = [
      for (final (i, a) in _args.indexed)
        if (a['mode'] != 'out') i,
    ];
    return AlertDialog(
      scrollable: true,
      title: Text(tr('Run {0}', [widget.r.plain])),
      content: SizedBox(
        width: 480,
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          mainAxisSize: MainAxisSize.min,
          spacing: 14,
          children: [
            if (widget.r.comment.isNotEmpty) Text(widget.r.comment),
            if (given.isEmpty) Text(tr('It is given nothing.')),
            for (final i in given) _field(i),
            if (_wrong case final why?) Wrong(why) else SqlView(widget.w.conn, _sql.trimRight()),
          ],
        ),
      ),
      actions: [
        cancelButton(context),
        MainButton(widget.go ?? tr('Run'), _wrong != null ? null : () => Navigator.pop(context, _sql)),
      ],
    );
  }
}

/// When a trigger runs, by choices; the SQL is opened to be looked at.
class TriggerForm extends StatefulWidget {
  const TriggerForm(this.w, {super.key, this.of, this.can, required this.functions});
  final Workspace w;
  final Routine? of;

  /// What the database can do with them, if it is not to be asked.
  final Json? can;

  /// Those a trigger can call.
  final List<String> functions;

  @override
  State<TriggerForm> createState() => _TriggerFormState();
}

class _TriggerFormState extends State<TriggerForm> {
  late final Json _can = widget.can ?? routinesOf(widget.w)!;
  late final _tables = [
    for (final t in widget.w.tables)
      if (t.schema.isEmpty || t.schema == widget.w.schema) t.name,
  ];
  late final Json? _was = widget.of?.fires;
  late final _name = TextEditingController(text: widget.of?.name ?? '');
  late final _when = TextEditingController(text: _was?['when'] as String? ?? '');
  late String? _table = widget.of?.table;
  late String _moment = _was?['moment'] as String? ?? (_can['moments'] as List).first as String;
  late final Set<String> _events = {...(_was?['events'] as List? ?? const []).cast<String>()};
  late bool _row = _was?['each_row'] as bool? ?? _can['row'] == true;
  late String? _calls = _was?['calls'] as String? ?? widget.functions.firstOrNull;
  String? _wrong;

  @override
  void dispose() {
    _name.dispose();
    _when.dispose();
    super.dispose();
  }

  void _event(String e, bool on) => setState(() {
    if (_can['many'] != true) _events.clear();
    // `update of a, b` is an update too.
    _events.removeWhere((x) => x.split(' ').first == e);
    if (on) _events.add(e);
  });

  void _done() {
    try {
      final sql = Core.ask({
        'op': 'trigger_text',
        'conn': widget.w.conn,
        'trigger': {
          'name': _name.text,
          'table': _table ?? '',
          'again': widget.of != null,
          'fires': {
            'moment': _moment,
            'events': [
              for (final e in (_can['events'] as List).cast<String>()) ..._events.where((x) => x.split(' ').first == e),
            ],
            'each_row': _row,
            'when': _when.text,
            'calls': _calls ?? '',
            // What the form does not ask stays as it was.
            for (final k in const ['given', 'tables', 'constraint']) k: ?_was?[k],
          },
        },
      }) as String;
      Navigator.pop(context, sql);
    } on CoreError catch (e) {
      setState(() => _wrong = e.message);
    }
  }

  @override
  Widget build(BuildContext context) {
    final again = widget.of != null;
    return AlertDialog(
      scrollable: true,
      title: Text(again ? tr('When {0} runs', [widget.of!.name]) : tr('New trigger')),
      content: SizedBox(
        width: 480,
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          mainAxisSize: MainAxisSize.min,
          spacing: 14,
          children: [
            if (!again) ...[
              TextField(
                controller: _name,
                autofocus: true,
                autocorrect: false,
                decoration: InputDecoration(labelText: tr('Name')),
              ),
              DropdownButtonFormField<String>(
                initialValue: _table,
                isExpanded: true,
                decoration: InputDecoration(labelText: tr('Table')),
                items: [
                  for (final t in _tables)
                    DropdownMenuItem(
                      value: t,
                      child: Text(t, overflow: TextOverflow.ellipsis),
                    ),
                ],
                onChanged: (t) => setState(() => _table = t),
              ),
            ],
            Wrap(
              spacing: 6,
              runSpacing: 6,
              children: [
                for (final m in (_can['moments'] as List).cast<String>())
                  ChoiceChip(label: Text(m), selected: _moment == m, onSelected: (_) => setState(() => _moment = m)),
              ],
            ),
            Wrap(
              spacing: 6,
              runSpacing: 6,
              children: [
                for (final e in (_can['events'] as List).cast<String>())
                  FilterChip(
                    label: Text(_events.where((x) => x.split(' ').first == e).firstOrNull ?? e),
                    selected: _events.any((x) => x.split(' ').first == e),
                    onSelected: (on) => _event(e, on),
                  ),
              ],
            ),
            if (_can['row'] == true && _can['statement'] == true)
              SwitchListTile(
                contentPadding: EdgeInsets.zero,
                dense: true,
                title: Text(tr('For each row')),
                subtitle: Text(tr('Else once a statement, however many rows it changes.')),
                value: _row,
                onChanged: (v) => setState(() => _row = v),
              ),
            if (_can['when'] == true)
              TextField(
                controller: _when,
                autocorrect: false,
                style: const TextStyle(fontFamily: codeFont, fontFamilyFallback: codeFonts, fontSize: 13),
                decoration: InputDecoration(labelText: tr('Only if (may be empty)'), hintText: 'NEW.… > 0'),
              ),
            if (_can['calls'] == true)
              if (widget.functions.isEmpty && !again)
                Hint(tr('It calls a function that returns trigger, and there is none yet: make that first.'))
              else
                DropdownButtonFormField<String>(
                  initialValue: _calls,
                  isExpanded: true,
                  decoration: InputDecoration(labelText: tr('Function it calls')),
                  items: [
                    for (final f in {...widget.functions, ?_calls})
                      DropdownMenuItem(
                        value: f,
                        child: Text(f, overflow: TextOverflow.ellipsis),
                      ),
                  ],
                  onChanged: (f) => setState(() => _calls = f),
                )
            else
              Hint(tr('What it does is written in the SQL that opens.')),
            if (_wrong case final why?) Wrong(why),
          ],
        ),
      ),
      actions: [cancelButton(context), MainButton(tr('Open as SQL'), _done)],
    );
  }
}
