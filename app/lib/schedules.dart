// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

/// What the database runs by itself, by the clock: each with when it runs,
/// how it went and a switch, and a form to make or change one.
library;

import 'dart:async';

import 'package:material_ui/material_ui.dart';

import 'core.dart';
import 'design.dart';
import 'editor.dart';
import 'model.dart';
import 'ui.dart';
import 'words.dart';

/// What this database can do with them; null: they are not known here.
Json? schedulesOf(Workspace? w) => w?.design?['schedules'] as Json?;

String _every(int n, String unit) => n == 1
    ? switch (unit) {
        'second' => tr('every second'),
        'minute' => tr('every minute'),
        'hour' => tr('every hour'),
        'day' => tr('every day'),
        'week' => tr('every week'),
        'month' => tr('every month'),
        'quarter' => tr('every quarter'),
        'year' => tr('every year'),
        _ => unit,
      }
    : switch (unit) {
        'second' => tr('every {0} seconds', [n]),
        'minute' => tr('every {0} minutes', [n]),
        'hour' => tr('every {0} hours', [n]),
        'day' => tr('every {0} days', [n]),
        'week' => tr('every {0} weeks', [n]),
        'month' => tr('every {0} months', [n]),
        'quarter' => tr('every {0} quarters', [n]),
        'year' => tr('every {0} years', [n]),
        _ => '$n $unit',
      };

/// The next moments of a cron line by the clock of its zone; throws why not.
List<String> cronNext(String line, String zone, int most) {
  final now = _utc(zone) ? DateTime.now().toUtc() : DateTime.now();
  return (Core.ask({'op': 'cron_next', 'line': line, 'now': now.toIso8601String(), 'most': most}) as List).cast();
}

bool _utc(String zone) => const ['GMT', 'UTC', 'ETC/UTC'].contains(zone.toUpperCase());

/// A schedule as the core tells it.
class Schedule {
  Schedule(this.json);
  final Json json;

  String get name => json['name'] as String;
  String get sql => json['sql'] as String;
  bool get on => json['on'] == true;
  Json get when => json['when'] as Json;
  String get zone => json['zone'] as String;
  Json? get finer => json['finer'] as Json?;

  String get says => switch (when['how']) {
    'cron' => when['line'] as String,
    'once' => tr('once, at {0}', [when['at']]),
    'span' => tr('every {0}', [when['text']]),
    _ => _every(when['count'] as int, when['unit'] as String),
  };

  String get next {
    final told = json['next'] as String;
    if (told.isNotEmpty || !on || when['how'] != 'cron' || !_utc(zone)) return told;
    try {
      return cronNext(when['line'] as String, zone, 1).first;
    } on CoreError {
      return '';
    }
  }
}

class SchedulesPage extends StatefulWidget {
  const SchedulesPage(this.app, this.w, {super.key});
  final AppState app;
  final Workspace w;

  static Future<void> show(BuildContext context, AppState app, Workspace w) =>
      Navigator.of(context).push(MaterialPageRoute<void>(builder: (_) => SchedulesPage(app, w)));

  @override
  State<SchedulesPage> createState() => SchedulesPageState();
}

class SchedulesPageState extends State<SchedulesPage> {
  Workspace get w => widget.w;
  List<Schedule>? all;
  String? trouble;
  String? error;
  String _zone = '';

  @override
  void initState() {
    super.initState();
    unawaited(read());
  }

  Future<void> read() async {
    try {
      final r = await Core.slow({'op': 'schedules', 'conn': w.conn, 'schema': w.schema}) as Json;
      if (!mounted) return;
      setState(() {
        all = [for (final x in (r['schedules'] as List).cast<Json>()) Schedule(x)];
        trouble = r['trouble'] as String?;
        _zone = r['zone'] as String;
        error = null;
      });
    } on CoreError catch (e) {
      if (mounted) setState(() => error = e.message);
    }
  }

  /// These instead of the database's, for a test.
  @visibleForTesting
  void show(List<Schedule> these, {String? trouble}) => setState(() {
    all = these;
    error = null;
    this.trouble = trouble;
  });

  /// [request] says what to do; it is asked for first, with its SQL.
  Future<void> _do(Json request, {required String done, String? ask, String? why, String? yes}) async {
    try {
      final sql = (Core.ask({'op': 'schedule_text', 'conn': w.conn, ...request}) as List).join(';\n');
      if (ask != null) {
        final sure = await showDialog<bool>(
          context: context,
          builder: (context) => AlertDialog(
            scrollable: true,
            title: Text(ask),
            content: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              mainAxisSize: MainAxisSize.min,
              spacing: 12,
              children: [Text(why!), SqlView(w.conn, sql)],
            ),
            actions: [cancelButton(context), MainButton(yes!, () => Navigator.pop(context, true))],
          ),
        );
        if (sure != true || !mounted) return;
      }
      await applyDesign(context, widget.app, w, {'op': 'schedule_apply', ...request}, sql: sql, done: done);
    } on CoreError catch (e) {
      if (mounted) fail(context, e.message);
    }
    if (mounted) await read();
  }

  Future<void> turn(Schedule s, bool on) => _do(
    {'what': 'switch', 'schedule': s.json, 'on': on},
    done: on ? tr('{0} is on.', [s.name]) : tr('{0} is off.', [s.name]),
    ask: on ? null : tr('Switch {0} off?', [s.name]),
    why: tr('It does not run until it is switched on again. What it misses meanwhile is not made up for.'),
    yes: tr('Switch off'),
  );

  Future<void> start(Schedule s) => _do({
    'what': 'run',
    'schedule': s.json,
  }, done: tr('{0} is to run now: how it goes is in “What was run”.', [s.name]));

  Future<void> drop(Schedule s) => _do(
    {'what': 'drop', 'schedule': s.json},
    done: tr('{0} is dropped.', [s.name]),
    ask: tr('Drop {0}?', [s.name]),
    why: tr('It does not run any more. This cannot be undone.'),
    yes: tr('Drop'),
  );

  /// A new one, or [of] changed.
  Future<void> edit([Schedule? of]) async {
    final wanted = await showDialog<Json>(
      context: context,
      builder: (_) => ScheduleForm(w, of: of, zone: _zone),
    );
    if (wanted == null || !mounted) return;
    await _do({'what': 'make', 'wanted': wanted}, done: tr('{0} is kept.', [wanted['name']]));
  }

  Future<void> history([Schedule? of]) => showDialog<void>(context: context, builder: (_) => _History(w, of));

  void _open(Schedule s) {
    widget.app.page(w, '${s.sql}\n');
    Navigator.of(context).pop();
  }

  @override
  Widget build(BuildContext context) {
    final can = schedulesOf(w);
    final missing = trouble == 'missing', elsewhere = trouble == 'branch';
    return Scaffold(
      appBar: AppBar(
        title: Text(tr('Schedules'), overflow: TextOverflow.ellipsis),
        actions: [
          if (can?['history'] == true && !missing)
            IconButton(
              tooltip: tr('What was run'),
              icon: const Icon(Icons.history),
              onPressed: () => history().ignore(),
            ),
          IconButton(tooltip: tr('Read it again'), icon: const Icon(Icons.refresh), onPressed: read),
          IconButton(
            tooltip: tr('New schedule…'),
            icon: const Icon(Icons.add),
            onPressed: w.readOnly || all == null || missing || elsewhere ? null : () => edit().ignore(),
          ),
        ],
      ),
      body: SafeArea(
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            if (trouble == 'asleep')
              Padding(
                padding: const EdgeInsets.fromLTRB(16, 12, 16, 4),
                child: Hint(
                  tr(
                    'The server’s scheduler is switched off, so none of these runs. Whoever runs the server can switch it on: SET GLOBAL event_scheduler = ON',
                  ),
                ),
              ),
            Expanded(
              child: error != null
                  ? SingleChildScrollView(padding: const EdgeInsets.all(16), child: Wrong(error!))
                  : all == null
                  ? const Nothing.yet()
                  : missing
                  ? Nothing(
                      tr(
                        'PostgreSQL runs nothing by the clock itself: its pg_cron extension does, and that is not in this database.',
                      ),
                    )
                  : elsewhere
                  ? Nothing(
                      tr(
                        'Schedules are kept on the main branch, for the other branches too. Open a page of the main branch to see them.',
                      ),
                    )
                  : all!.isEmpty
                  ? Nothing(tr('Nothing runs by the clock here yet.'))
                  : ListView.separated(
                      padding: const EdgeInsets.only(bottom: 16),
                      itemCount: all!.length,
                      separatorBuilder: (_, _) => const Divider(height: 1),
                      itemBuilder: (context, i) => _line(context, all![i], can),
                    ),
            ),
          ],
        ),
      ),
    );
  }

  Widget _line(BuildContext context, Schedule s, Json? can) {
    final c = Theme.of(context).colorScheme;
    final quiet = TextStyle(fontSize: 12.5, color: c.onSurfaceVariant);
    final result = s.json['result'] as String, state = s.json['state'] as String;
    final next = s.next, last = s.json['last'] as String, comment = s.json['comment'] as String;
    final branch = s.finer?['branch'] as String? ?? '', limit = s.finer?['limit'] as String? ?? '';
    final running = s.json['running'] as String? ?? '';
    return ListTile(
      key: ValueKey(s.json['id']),
      leading: Icon(Icons.schedule, color: s.on ? c.primary : c.outline),
      title: Text(
        s.name,
        maxLines: 2,
        overflow: TextOverflow.ellipsis,
        style: TextStyle(color: s.on ? null : c.outline),
      ),
      subtitle: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Text(
            [
              if (!s.on) tr('off'),
              if (state.isNotEmpty) state,
              s.says,
              if (next.isNotEmpty) tr('next at {0}', [next]),
              if (s.zone.isNotEmpty) s.zone,
              if (branch.isNotEmpty) tr('on the branch {0}', [branch]),
              if (limit.isNotEmpty) tr('at most {0}', [limit]),
            ].join(' · '),
            style: quiet,
          ),
          if (running.isNotEmpty) Text(tr('runs now, since {0}', [running]), style: quiet.copyWith(color: c.primary)),
          if (last.isNotEmpty)
            Text(
              [
                tr('last at {0}', [last]),
                if (result.isNotEmpty) result,
              ].join(' · '),
              style: quiet.copyWith(color: const ['failed', 'unknown'].contains(result) ? c.error : null),
            ),
          if (comment.isNotEmpty) Text(comment, style: quiet, maxLines: 2, overflow: TextOverflow.ellipsis),
          Text(
            s.sql.replaceAll(RegExp(r'\s+'), ' '),
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
            style: quiet.copyWith(fontFamily: codeFont, fontFamilyFallback: codeFonts),
          ),
        ],
      ),
      onTap: w.readOnly ? null : () => edit(s).ignore(),
      trailing: Row(
        mainAxisSize: MainAxisSize.min,
        children: [
          Tooltip(
            message: s.on ? tr('It is on') : tr('It is off'),
            child: Switch(value: s.on, onChanged: w.readOnly ? null : (v) => turn(s, v).ignore()),
          ),
          PopupMenuButton<VoidCallback>(
            tooltip: tr('More'),
            icon: const Icon(Icons.more_vert),
            onSelected: (f) => f(),
            itemBuilder: (_) => [
              PopupMenuItem(enabled: !w.readOnly, value: () => edit(s).ignore(), child: Text(tr('Change…'))),
              PopupMenuItem(value: () => _open(s), child: Text(tr('Open its statement'))),
              if (can?['run'] == true)
                PopupMenuItem(enabled: !w.readOnly, value: () => start(s).ignore(), child: Text(tr('Run it now'))),
              if (can?['history'] == true)
                PopupMenuItem(value: () => history(s).ignore(), child: Text(tr('What was run'))),
              PopupMenuItem(enabled: !w.readOnly, value: () => drop(s).ignore(), child: Text(tr('Drop…'))),
            ],
          ),
        ],
      ),
    );
  }
}

class _History extends StatefulWidget {
  const _History(this.w, this.of);
  final Workspace w;
  final Schedule? of;

  @override
  State<_History> createState() => _HistoryState();
}

class _HistoryState extends State<_History> {
  List<Json>? _all;
  String? _error;

  @override
  void initState() {
    super.initState();
    unawaited(_read());
  }

  Future<void> _read() async {
    try {
      final r = await Core.slow({
        'op': 'schedule_history',
        'conn': widget.w.conn,
        'schema': widget.w.schema,
        'id': widget.of?.json['id'],
      }) as List;
      if (mounted) setState(() => _all = r.cast());
    } on CoreError catch (e) {
      if (mounted) setState(() => _error = e.message);
    }
  }

  @override
  Widget build(BuildContext context) {
    final c = Theme.of(context).colorScheme;
    return AlertDialog(
      title: Text(widget.of == null ? tr('What was run') : tr('What {0} did', [widget.of!.name])),
      content: SizedBox(
        width: 560,
        height: 420,
        child: _error != null
            ? SingleChildScrollView(child: Wrong(_error!))
            : _all == null
            ? const Nothing.yet()
            : _all!.isEmpty
            ? Nothing(tr('Nothing was run yet.'))
            : ListView.builder(
                itemCount: _all!.length,
                itemBuilder: (_, i) {
                  final r = _all![i], failed = r['failed'] == true;
                  final message = (r['message'] as String).trim();
                  return ListTile(
                    contentPadding: EdgeInsets.zero,
                    dense: true,
                    leading: Icon(
                      failed ? Icons.error_outline : Icons.check,
                      size: 18,
                      color: failed ? c.error : c.primary,
                    ),
                    title: Text([if (widget.of == null) r['name'], r['started'], r['result']].join(' · ')),
                    subtitle: message.isEmpty
                        ? null
                        : SelectableText(message, style: TextStyle(color: failed ? c.error : null)),
                  );
                },
              ),
      ),
      actions: [closeButton(context)],
    );
  }
}

/// When it runs and what; gives back what is wanted.
class ScheduleForm extends StatefulWidget {
  const ScheduleForm(this.w, {super.key, this.of, this.can, this.zone = ''});
  final Workspace w;
  final Schedule? of;

  /// What the database can do with them, if it is not to be asked.
  final Json? can;
  final String zone;

  @override
  State<ScheduleForm> createState() => _ScheduleFormState();
}

class _ScheduleFormState extends State<ScheduleForm> {
  late final Json _can = widget.can ?? schedulesOf(widget.w)!;
  late final Json? _was = widget.of?.when;
  late final _units = (_can['units'] as List).cast<String>();
  late String _how = _was?['how'] as String? ?? (_can['cron'] == true ? 'cron' : 'every');
  late String _unit = _was?['unit'] as String? ?? _units.first;
  late final _name = TextEditingController(text: widget.of?.name ?? '');
  late final _line = TextEditingController(text: _was?['line'] as String? ?? '0 3 * * *');
  late final _count = TextEditingController(text: '${_was?['count'] ?? (_unit == 'second' ? 30 : 1)}');
  late final _from = TextEditingController(text: _was?['from'] as String? ?? '');
  late final _at = TextEditingController(text: _was?['at'] as String? ?? '');
  late final _span = TextEditingController(text: _was?['text'] as String? ?? '');
  late final _zone = TextEditingController(text: widget.of?.zone ?? widget.zone);
  late final _branch = TextEditingController(text: widget.of?.finer?['branch'] as String? ?? '');
  late final _limit = TextEditingController(text: widget.of?.finer?['limit'] as String? ?? '');
  late bool _skip = widget.of?.finer?['skip'] == true;
  late final _comment = TextEditingController(text: widget.of?.json['comment'] as String? ?? '');
  late final _sql = SqlController(widget.w.conn)..text = widget.of?.sql ?? '';
  late bool _on = widget.of?.on ?? true;
  String? _wrong;

  /// Common ones, as lines.
  static final _lines = {
    '*/15 * * * *': () => tr('Every quarter of an hour'),
    '0 * * * *': () => tr('Every hour'),
    '0 3 * * *': () => tr('Every day at 3:00'),
    '0 8 * * 1-5': () => tr('Working days at 8:00'),
    '0 3 * * 0': () => tr('Sundays at 3:00'),
    '0 3 1 * *': () => tr('The first of every month at 3:00'),
  };

  @override
  void dispose() {
    for (final c in [_name, _line, _count, _from, _at, _span, _zone, _branch, _limit, _comment, _sql]) {
      c.dispose();
    }
    super.dispose();
  }

  void _done() {
    final wanted = <String, dynamic>{
      'name': _name.text.trim(),
      'when': switch (_how) {
        'cron' => {'how': 'cron', 'line': _line.text},
        'once' => {'how': 'once', 'at': _at.text.trim()},
        'span' => {'how': 'span', 'text': _span.text.trim()},
        _ => {'how': 'every', 'count': int.tryParse(_count.text.trim()) ?? 0, 'unit': _unit, 'from': _from.text.trim()},
      },
      'sql': _sql.text,
      'on': _on,
      'comment': _comment.text.trim(),
      'zone': _zone.text.trim(),
      'finer': {'branch': _branch.text.trim(), 'skip': _skip, 'limit': _limit.text.trim()},
      'was': widget.of?.json,
    };
    try {
      // What is wrong with it is told here, where it can be put right.
      Core.ask({'op': 'schedule_text', 'conn': widget.w.conn, 'what': 'make', 'wanted': wanted});
      Navigator.pop(context, wanted);
    } on CoreError catch (e) {
      setState(() => _wrong = e.message);
    }
  }

  Widget _moment(TextEditingController text, String label) => TextField(
    controller: text,
    autocorrect: false,
    decoration: InputDecoration(
      labelText: label,
      hintText: '2027-01-31 03:00:00',
      suffixIcon: IconButton(
        tooltip: tr('Choose the day'),
        icon: const Icon(Icons.calendar_today_outlined, size: 18),
        onPressed: () async {
          final d = await showDatePicker(
            context: context,
            firstDate: DateTime(2000),
            lastDate: DateTime(2037, 12, 31),
            initialDate: DateTime.tryParse(text.text) ?? DateTime.now(),
          );
          if (d == null) return;
          final time = text.text.length > 11 ? text.text.substring(11) : '03:00:00';
          text.text = '${d.toIso8601String().substring(0, 10)} $time';
        },
      ),
    ),
  );

  Widget _next(BuildContext context) {
    final zone = _zone.text.trim();
    try {
      final all = cronNext(_line.text, zone, 5);
      return Text(
        '${zone.isEmpty ? tr('Next:') : tr('Next, by {0} time:', [zone])}\n${all.join('\n')}',
        style: TextStyle(fontSize: 12.5, color: Theme.of(context).colorScheme.onSurfaceVariant),
      );
    } on CoreError catch (e) {
      return Wrong(e.message);
    }
  }

  @override
  Widget build(BuildContext context) => AlertDialog(
    scrollable: true,
    title: Text(widget.of == null ? tr('New schedule') : tr('Change {0}', [widget.of!.name])),
    content: SizedBox(
      width: 520,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        mainAxisSize: MainAxisSize.min,
        spacing: 14,
        children: [
          TextField(
            controller: _name,
            autofocus: widget.of == null,
            autocorrect: false,
            decoration: InputDecoration(labelText: tr('Name')),
          ),
          Wrap(
            spacing: 6,
            runSpacing: 6,
            children: [
              for (final (how, label) in [
                if (_can['cron'] == true) ('cron', tr('By a cron line')),
                ('every', tr('Every so often')),
                if (_can['once'] == true) ('once', tr('Once')),
                if (_was?['how'] == 'span') ('span', tr('As it is')),
              ])
                ChoiceChip(label: Text(label), selected: _how == how, onSelected: (_) => setState(() => _how = how)),
            ],
          ),
          if (_how == 'cron') ...[
            TextField(
              controller: _line,
              autocorrect: false,
              onChanged: (_) => setState(() {}),
              style: const TextStyle(fontFamily: codeFont, fontFamilyFallback: codeFonts, fontSize: 14),
              decoration: InputDecoration(
                labelText: tr('Minute, hour, day, month, day of the week'),
                suffixIcon: PopupMenuButton<String>(
                  tooltip: tr('Common ones'),
                  icon: const Icon(Icons.arrow_drop_down),
                  onSelected: (l) => setState(() => _line.text = l),
                  itemBuilder: (_) => [
                    for (final e in _lines.entries) PopupMenuItem(value: e.key, child: Text(e.value())),
                  ],
                ),
              ),
            ),
            if (_can['zone'] == true)
              TextField(
                controller: _zone,
                autocorrect: false,
                onChanged: (_) => setState(() {}),
                decoration: InputDecoration(labelText: tr('By the clock of'), hintText: 'Europe/Budapest'),
              ),
            _next(context),
          ] else if (_how == 'every') ...[
            Row(
              spacing: 12,
              children: [
                SizedBox(
                  width: 90,
                  child: TextField(
                    controller: _count,
                    keyboardType: TextInputType.number,
                    decoration: InputDecoration(labelText: tr('Every')),
                  ),
                ),
                Expanded(
                  child: DropdownButtonFormField<String>(
                    initialValue: _unit,
                    isExpanded: true,
                    items: [
                      for (final u in {..._units, _unit})
                        DropdownMenuItem(
                          value: u,
                          child: Text(switch (u) {
                            'second' => tr('seconds'),
                            'minute' => tr('minutes'),
                            'hour' => tr('hours'),
                            'day' => tr('days'),
                            'week' => tr('weeks'),
                            'month' => tr('months'),
                            'quarter' => tr('quarters'),
                            'year' => tr('years'),
                            _ => u,
                          }),
                        ),
                    ],
                    onChanged: (u) => setState(() => _unit = u!),
                  ),
                ),
              ],
            ),
            if (_can['from'] == true) _moment(_from, tr('Counted from (empty: from now)')),
          ] else if (_how == 'span')
            TextField(
              controller: _span,
              autocorrect: false,
              decoration: InputDecoration(labelText: tr('Every'), hintText: '1 day 02:00:00'),
            )
          else
            _moment(_at, tr('When')),
          TextField(
            controller: _sql,
            autocorrect: false,
            minLines: 3,
            maxLines: 10,
            style: const TextStyle(fontFamily: codeFont, fontFamilyFallback: codeFonts, fontSize: 13),
            decoration: InputDecoration(labelText: tr('Statement to run')),
          ),
          if (_can['comment'] == true)
            TextField(
              controller: _comment,
              decoration: InputDecoration(labelText: tr('What it is for')),
            ),
          if (_can['finer'] == true) ...[
            TextField(
              controller: _limit,
              autocorrect: false,
              decoration: InputDecoration(labelText: tr('Stopped after (empty: never)'), hintText: '10 min'),
            ),
            if (widget.w.branches.length > 1 || _branch.text.isNotEmpty)
              DropdownButtonFormField<String>(
                initialValue: _branch.text,
                isExpanded: true,
                decoration: InputDecoration(labelText: tr('Branch it runs on')),
                items: [
                  for (final b in {'', ...widget.w.branches.where((b) => b != 'main'), _branch.text})
                    DropdownMenuItem(
                      value: b,
                      child: Text(b.isEmpty ? 'main' : b, overflow: TextOverflow.ellipsis),
                    ),
                ],
                onChanged: (b) => _branch.text = b!,
              ),
            SwitchListTile(
              contentPadding: EdgeInsets.zero,
              dense: true,
              title: Text(tr('Make up for a time that was missed')),
              subtitle: Text(tr('Once, when the server is up again.')),
              value: !_skip,
              onChanged: (v) => setState(() => _skip = !v),
            ),
          ],
          SwitchListTile(
            contentPadding: EdgeInsets.zero,
            dense: true,
            title: Text(tr('Switched on')),
            value: _on,
            onChanged: (v) => setState(() => _on = v),
          ),
          if (_wrong case final why?) Wrong(why),
        ],
      ),
    ),
    actions: [cancelButton(context), MainButton(tr('Save'), _done)],
  );
}
