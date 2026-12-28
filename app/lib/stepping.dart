// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

/// A routine gone through step by step: its run is recorded and undone, then
/// looked at forwards and backwards, with what its variables held.
library;

import 'dart:async';
import 'dart:math';

import 'package:flutter/rendering.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import 'core.dart';
import 'design.dart';
import 'editor.dart';
import 'model.dart';
import 'status_bar.dart' show count, small;
import 'ui.dart';
import 'words.dart';

class SteppingPage extends StatefulWidget {
  const SteppingPage(this.app, this.w, this.object, this.sql, {super.key});
  final AppState app;
  final Workspace w;

  /// The routine or trigger, as the core knows it.
  final Json object;

  /// What makes it run; empty: the user says.
  final String sql;

  static Future<void> show(BuildContext context, AppState app, Workspace w, Json object, String sql) =>
      Navigator.of(context).push(MaterialPageRoute<void>(builder: (_) => SteppingPage(app, w, object, sql)));

  @override
  State<SteppingPage> createState() => SteppingPageState();
}

/// The statement that is next has a ground of its own.
class _Marked extends SqlController {
  _Marked(super.conn);
  TextRange mark = TextRange.empty;

  @override
  List<TextRange> get found => mark.isValid && mark.end <= text.length ? [mark] : const [];
}

class SteppingPageState extends State<SteppingPage> {
  late final sql = SqlController(widget.w.conn, text: widget.sql);
  late final _code = _Marked(widget.w.conn);
  final _scroll = ScrollController();
  final _text = GlobalKey();
  final _focus = FocusNode();
  Json? run;

  /// Empty lines before the body that are not shown.
  int _lead = 0;
  String? error;
  Job? _job;

  /// The step that is looked at.
  int at = 0;

  List<Json> get steps => (run?['steps'] as List? ?? const []).cast();
  Json? get step => at < steps.length ? steps[at] : null;

  @override
  void initState() {
    super.initState();
    if (widget.sql.isNotEmpty) unawaited(record());
  }

  @override
  void dispose() {
    if (_job case final j?) Core.stopJob(j.id);
    sql.dispose();
    _code.dispose();
    _scroll.dispose();
    _focus.dispose();
    super.dispose();
  }

  Future<void> record() async {
    final w = widget.w, job = Job(tr('Step through'));
    setState(() {
      _job = job;
      run = error = null;
    });
    try {
      final r = await Core.slow({
        'op': 'steps',
        'job': job.id,
        'conn': w.conn,
        'schema': w.schemas.isEmpty ? '' : w.schema,
        'ask': {'object': widget.object, 'sql': sql.text},
      }) as Json;
      if (!mounted) return;
      run = r;
      _goTo(0);
    } on CoreError catch (e) {
      if (!job.stopping) error = e.message;
    }
    _job = null;
    if (!mounted) return;
    setState(() {});
    WidgetsBinding.instance.addPostFrameCallback((_) => mounted ? _focus.requestFocus() : null);
  }

  // ---------------------------------------------------------------- moving

  void _goTo(int i) {
    if (steps.isEmpty) return;
    setState(() {
      at = i.clamp(0, steps.length - 1);
      final s = steps[at];
      final text = _routine(s)['text'] as String;
      _code.text = text.trimLeft();
      _lead = text.length - _code.text.length;
      _code.mark = TextRange(start: (s['from'] as int) - _lead, end: (s['to'] as int) - _lead);
    });
    WidgetsBinding.instance.addPostFrameCallback((_) => _reveal());
  }

  void _reveal() {
    final box = _text.currentContext?.findRenderObject();
    if (box is! RenderParagraph || !_scroll.hasClients || step == null) return;
    final p = _scroll.position;
    double y(int offset) => box.getOffsetForCaret(TextPosition(offset: offset), Rect.zero).dy;
    final top = y(_code.mark.start), bottom = y(_code.mark.end) + 40;
    if (top - 20 >= p.pixels && bottom <= p.pixels + p.viewportDimension) return;
    _scroll.jumpTo((top - p.viewportDimension / 3).clamp(0, p.maxScrollExtent));
  }

  int _depth(int i) => steps[i]['depth'] as int;

  /// The first step from [i] on, by [by], that is not deeper than [depth].
  int _notDeeper(int i, int by, int depth) {
    while (i >= 0 && i < steps.length && _depth(i) > depth) {
      i += by;
    }
    return i;
  }

  void into() => _goTo(at + 1);
  void back() => _goTo(at - 1);

  /// Over what this statement calls.
  void over() => _goTo(_notDeeper(at + 1, 1, _depth(at)));

  /// To where this call came from.
  void out() => _goTo(_notDeeper(at + 1, 1, _depth(at) - 1));

  /// To the next time that the statement at [offset] of this routine runs;
  /// after the last one, to the first.
  void _toStatement(int offset) {
    final routine = step?['routine'];
    bool on(Json s) => s['routine'] == routine && s['from'] as int <= offset && offset <= (s['to'] as int);
    for (var k = 1; k <= steps.length; k++) {
      final i = (at + k) % steps.length;
      if (on(steps[i])) return _goTo(i);
    }
    say(context, tr('This was not run.'));
  }

  // ----------------------------------------------------------------- shown

  Json _routine(Json s) => (run!['routines'] as List)[s['routine'] as int] as Json;

  /// What the variables held at the step before of the same call.
  Map<String, String?> get _before {
    for (var i = at - 1; i >= 0; i--) {
      if (steps[i]['call'] == step!['call']) return {for (final (n, v) in _variables(steps[i])) n: v};
    }
    return const {};
  }

  static List<(String, String?)> _variables(Json s) => [
    for (final v in s['variables'] as List) ((v as List)[0] as String, v[1] as String?),
  ];

  /// The calls that wait for this one, the outermost first.
  List<String> get _calls {
    final names = <String>[_routine(step!)['name'] as String];
    var depth = _depth(at);
    for (var i = at - 1; i >= 0 && depth > 0; i--) {
      if (_depth(i) < depth) {
        depth = _depth(i);
        names.insert(0, _routine(steps[i])['name'] as String);
      }
    }
    return names;
  }

  Widget _codeView(ThemeData t) => Container(
    color: t.colorScheme.surfaceContainerLow,
    child: Scrollbar(
      controller: _scroll,
      child: SingleChildScrollView(
        controller: _scroll,
        padding: const EdgeInsets.all(12),
        child: Align(
          alignment: Alignment.topLeft,
          child: MouseRegion(
            cursor: SystemMouseCursors.click,
            child: GestureDetector(
              onTapUp: (d) {
                final box = _text.currentContext!.findRenderObject()! as RenderParagraph;
                _toStatement(box.getPositionForOffset(box.globalToLocal(d.globalPosition)).offset + _lead);
              },
              child: Text.rich(
                key: _text,
                _code.buildTextSpan(
                  context: context,
                  style: const TextStyle(
                    fontFamily: codeFont,
                    fontFamilyFallback: codeFonts,
                    fontSize: 13,
                    height: 1.45,
                  ),
                  withComposing: false,
                ),
              ),
            ),
          ),
        ),
      ),
    ),
  );

  Widget _values(ThemeData t) {
    final c = t.colorScheme, before = _before, s = step!, last = at == steps.length - 1;
    const code = TextStyle(fontFamily: codeFont, fontFamilyFallback: codeFonts, fontSize: 12.5);
    final said = [...(s['said'] as List).cast<String>(), if (last) ...(run!['said'] as List).cast<String>()];
    final failed = run!['failed'] as Json?;
    final columns = (run!['columns'] as List).cast<String>(), rows = run!['rows'] as List;
    Widget title(String s) => Padding(
      padding: const EdgeInsets.only(top: 12, bottom: 4),
      child: Text(s, style: t.textTheme.titleSmall),
    );
    return ListView(
      padding: const EdgeInsets.fromLTRB(16, 4, 16, 16),
      children: [
        title(tr('Where it is')),
        Text(_calls.join('  ›  '), style: code),
        title(tr('Variables')),
        if ((s['variables'] as List).isEmpty) Hint(tr('It has none.')),
        for (final (name, value) in _variables(s))
          Builder(
            builder: (context) {
              final changed = before.containsKey(name) && before[name] != value;
              return Container(
                color: changed ? c.primaryContainer : null,
                padding: const EdgeInsets.symmetric(vertical: 3, horizontal: 4),
                child: Row(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Expanded(
                      flex: 2,
                      child: Text(name, style: code.copyWith(color: c.onSurfaceVariant)),
                    ),
                    const SizedBox(width: 8),
                    Expanded(
                      flex: 3,
                      child: Tooltip(
                        message: changed ? tr('It was {0}', [before[name] ?? 'NULL']) : '',
                        child: Text(
                          value ?? 'NULL',
                          maxLines: 8,
                          overflow: TextOverflow.ellipsis,
                          style: code.copyWith(
                            fontWeight: changed ? FontWeight.w600 : null,
                            fontStyle: value == null ? FontStyle.italic : null,
                            color: value == null ? c.outline : null,
                          ),
                        ),
                      ),
                    ),
                  ],
                ),
              );
            },
          ),
        if (said.isNotEmpty) ...[title(tr('It said')), for (final x in said) SelectableText(x, style: code)],
        if (last && failed != null) ...[
          title(tr('Here it failed')),
          SelectableText(failed['message'] as String, style: TextStyle(color: c.error)),
          if (failed['hint'] case final String h) Hint(h),
        ],
        if (last && failed == null && run!['more'] != true) ...[
          title(tr('What it gave back')),
          if (rows.isEmpty) Hint(tr('No rows')),
          for (final r in rows.take(20))
            Text(
              [for (final (i, v) in (r as List).indexed) '${columns[i]}: ${v ?? 'NULL'}'].join('  ·  '),
              style: code,
              maxLines: 3,
              overflow: TextOverflow.ellipsis,
            ),
          if (rows.length > 20) const Text('…'),
        ],
      ],
    );
  }

  Widget _moves() {
    final on = steps.isNotEmpty, first = at == 0, last = at >= steps.length - 1;
    Widget move(IconData icon, String name, VoidCallback? go) =>
        IconButton(tooltip: name, icon: Icon(icon, size: 20), onPressed: go);
    return Wrap(
      crossAxisAlignment: WrapCrossAlignment.center,
      children: [
        move(Icons.first_page, tr('To the beginning'), on && !first ? () => _goTo(0) : null),
        move(Icons.chevron_left, tr('A step back (←)'), on && !first ? back : null),
        move(Icons.chevron_right, tr('A step on (→)'), on && !last ? into : null),
        move(Icons.redo, tr('Over what it calls (↓)'), on && !last ? over : null),
        move(Icons.north_west, tr('Out, to what called it (↑)'), on && !last && _depth(at) > 0 ? out : null),
        move(Icons.last_page, tr('To the end'), on && !last ? () => _goTo(steps.length - 1) : null),
        const SizedBox(width: 8),
        if (on) Text(tr('Step {0} of {1}', [count(at + 1), count(steps.length)])),
      ],
    );
  }

  List<String> get _notes => [
    if (run?['more'] == true) tr('Only its first {0} steps are kept.', [count(steps.length)]),
    for (final s in (run?['skipped'] as List? ?? const [])) tr('{0} is not gone through: {1}', [(s as List)[0], s[1]]),
  ];

  Widget _ran(ThemeData t, BoxConstraints box) {
    if (steps.isEmpty) {
      final failed = run!['failed'] as Json?;
      return failed != null
          ? Wrong(failed['message'] as String)
          : Nothing(tr('It was not run by this statement, so there are no steps.'));
    }
    final beside = box.maxWidth >= 700;
    final notes = _notes;
    // Around the steps alone: in the statement the arrows are the caret's.
    return CallbackShortcuts(
      bindings: {
        const SingleActivator(LogicalKeyboardKey.arrowRight): into,
        const SingleActivator(LogicalKeyboardKey.arrowLeft): back,
        const SingleActivator(LogicalKeyboardKey.arrowDown): over,
        const SingleActivator(LogicalKeyboardKey.arrowUp): () => _depth(at) > 0 ? out() : null,
      },
      child: Focus(
        focusNode: _focus,
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Padding(
              padding: const EdgeInsets.symmetric(horizontal: 8),
              child: Row(
                children: [
                  Expanded(child: _moves()),
                  if (box.maxWidth >= 560 && steps.length > 1)
                    Expanded(
                      child: Slider(
                        value: at.toDouble(),
                        max: steps.length - 1,
                        label: '${at + 1}',
                        onChanged: (v) => _goTo(v.round()),
                      ),
                    ),
                ],
              ),
            ),
            for (final n in notes.take(3)) Padding(padding: const EdgeInsets.symmetric(horizontal: 16), child: Hint(n)),
            const Divider(height: 1),
            Expanded(
              child: Flex(
                direction: beside ? Axis.horizontal : Axis.vertical,
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  Expanded(flex: 3, child: _codeView(t)),
                  beside ? const VerticalDivider(width: 1) : const Divider(height: 1),
                  Expanded(flex: 2, child: _values(t)),
                ],
              ),
            ),
          ],
        ),
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final t = Theme.of(context), job = _job, w = widget.w;
    return Scaffold(
      appBar: AppBar(title: Text(tr('Step through {0}', [widget.object['name']]))),
      body: SafeArea(
        child: LayoutBuilder(
          builder: (context, box) {
            final low = box.maxHeight < 420;
            final ask = Padding(
              padding: const EdgeInsets.fromLTRB(16, 8, 16, 8),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  Row(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Expanded(
                        child: TextField(
                          controller: sql,
                          enabled: job == null,
                          autofocus: widget.sql.isEmpty,
                          autocorrect: false,
                          minLines: 1,
                          maxLines: low ? 1 : 4,
                          style: const TextStyle(fontFamily: codeFont, fontFamilyFallback: codeFonts, fontSize: 13),
                          decoration: InputDecoration(
                            labelText: tr('The statement that makes it run'),
                            hintText: widget.sql.isEmpty ? 'INSERT INTO …' : null,
                          ),
                          onChanged: (_) => setState(() {}),
                        ),
                      ),
                      const SizedBox(width: 12),
                      if (job == null)
                        MainButton(tr('Record'), sql.text.trim().isEmpty ? null : () => unawaited(record()))
                      else
                        OtherButton(tr('Stop'), () {
                          job.stopping = true;
                          Core.stopJob(job.id);
                        }),
                    ],
                  ),
                  if (run == null || !(low || small(context))) ...[
                    Hint(
                      tr(
                        'It is run at once and then undone: nothing it writes stays, but sequences go on, and what it locks is locked while it runs.',
                      ),
                    ),
                    if (w.mark == 'production') Hint(tr('This is a production database.'), strong: true),
                  ],
                ],
              ),
            );
            final what = job != null
                ? const Nothing.yet()
                : error != null
                ? SingleChildScrollView(child: Wrong(error!))
                : run != null
                ? _ran(t, box)
                : Nothing(tr('Its steps appear here.'));
            return Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                ask,
                // At a low window the parts are looked at by scrolling.
                Expanded(
                  child: low
                      ? SingleChildScrollView(
                          child: SizedBox(height: max(300, box.maxHeight - 90), child: what),
                        )
                      : what,
                ),
              ],
            );
          },
        ),
      ),
    );
  }
}
