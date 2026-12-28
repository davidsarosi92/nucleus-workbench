// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

/// A notebook: words, statements that read, and what they give, as rows or
/// as a chart, one under the other. It is a Markdown file, without the rows:
/// git can keep it, and it reads well wherever Markdown does.
library;

import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:file_selector/file_selector.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import 'assistant.dart';
import 'chart.dart';
import 'core.dart';
import 'editor.dart';
import 'model.dart';
import 'report.dart';
import 'result_chart.dart';
import 'status_bar.dart';
import 'timed.dart';
import 'ui.dart';
import 'words.dart';

const _files = [
  XTypeGroup(label: 'Markdown', extensions: ['md']),
];

/// Rows that are shown under a statement; a chart is made of all it read.
const _shown = 100;

/// What a statement gave.
class CellAnswer {
  CellAnswer(this._w, Map<String, dynamic> j)
    : columns = [for (final c in j['columns'] as List) ResultColumn((c as Map).cast())],
      rows = [for (final r in j['rows'] as List) (r as List).cast<String?>()],
      more = j['more'] == true,
      hidden = {...(j['hidden'] as List).cast<int>()};

  final Workspace _w;
  final List<ResultColumn> columns;
  final List<List<String?>> rows;

  /// There were more rows than were read.
  final bool more;

  /// The columns that are about people: not shown while such are hidden.
  final Set<int> hidden;

  String? at(int row, int column) {
    final v = rows[row][column];
    return v != null && _w.hides && hidden.contains(column) ? Core.veil : v;
  }

  String get told => more ? tr('the first {0} rows', [count(rows.length)]) : tr('{0} rows', [count(rows.length)]);
}

class Cell {
  Cell(int? conn, {required this.sql, String text = '', this.plan})
    : text = sql ? SqlController(conn, text: text) : TextEditingController(text: text);

  final bool sql;
  final TextEditingController text;

  /// How it is drawn; null: as rows.
  ChartPlan? plan;
  CellAnswer? answer;
  String? error;
  bool busy = false;

  /// Which run of it is the last: an older one's answer is not shown.
  int turn = 0;

  /// Its words are being written.
  bool open = false;

  void dispose() => text.dispose();
}

final _begins = RegExp(r'^(`{3,})sql\b(.*)$');

/// The cells of a file: its sql blocks, and the words between them.
List<Cell> cellsOf(String file, int? conn) {
  final out = <Cell>[], words = <String>[];
  String? other;
  void said() {
    final t = words.join('\n').trim();
    if (t.isNotEmpty) out.add(Cell(conn, sql: false, text: t));
    words.clear();
  }

  final lines = const LineSplitter().convert(file);
  for (var i = 0; i < lines.length; i++) {
    final m = other == null ? _begins.firstMatch(lines[i]) : null;
    if (m == null) {
      // Blocks of other languages are words, whatever is in them.
      final fence = RegExp(r'^(`{3,})(.*)$').firstMatch(lines[i]);
      if (other == null) {
        other = fence?[1];
      } else if (fence != null && fence[2]!.trim().isEmpty && fence[1]!.length >= other.length) {
        other = null;
      }
      words.add(lines[i]);
      continue;
    }
    said();
    final body = <String>[];
    for (i++; i < lines.length && lines[i].trimRight() != m[1]; i++) {
      body.add(lines[i]);
    }
    ChartPlan? plan;
    if (m[2]!.indexOf('chart=') case final at when at >= 0) {
      try {
        plan = ChartPlan.of(jsonDecode(m[2]!.substring(at + 6)) as Map<String, dynamic>);
      } on Object {
        // Written by hand, and not right: its rows are shown.
      }
    }
    out.add(Cell(conn, sql: true, text: body.join('\n'), plan: plan));
  }
  said();
  return out;
}

String notebookText(List<Cell> cells) =>
    '${[for (final c in cells)
      if (!c.sql) c.text.text.trim() else () {
          var fence = '```';
          while (c.text.text.contains(fence)) {
            fence += '`';
          }
          return '${fence}sql${c.plan == null ? '' : ' chart=${jsonEncode(c.plan!.json)}'}\n${c.text.text.trimRight()}\n$fence';
        }()].where((t) => t.isNotEmpty).join('\n\n')}\n';

/// The little Markdown that is drawn: headings, lists, blocks, and in a line
/// bold, italic and code. What it does not know is shown as it is written.
enum Mark { heading, item, code, line }

typedef MarkLine = ({Mark mark, int level, String text});

List<MarkLine> markLines(String text) {
  final out = <MarkLine>[], now = <String>[];
  void done() {
    if (now.isNotEmpty) out.add((mark: Mark.line, level: 0, text: now.join(' ')));
    now.clear();
  }

  List<String>? code;
  for (final l in const LineSplitter().convert(text)) {
    if (l.startsWith('```')) {
      done();
      if (code == null) {
        code = [];
      } else {
        out.add((mark: Mark.code, level: 0, text: code.join('\n')));
        code = null;
      }
    } else if (code != null) {
      code.add(l);
    } else if (RegExp(r'^(#{1,4}) +(.*)$').firstMatch(l) case final m?) {
      done();
      out.add((mark: Mark.heading, level: m[1]!.length, text: m[2]!));
    } else if (RegExp(r'^\s*[-*] +(.*)$').firstMatch(l) case final m?) {
      done();
      out.add((mark: Mark.item, level: 0, text: m[1]!));
    } else if (l.trim().isEmpty) {
      done();
    } else {
      now.add(l.trim());
    }
  }
  if (code != null) out.add((mark: Mark.code, level: 0, text: code.join('\n')));
  done();
  return out;
}

final _inline = RegExp(r'\*\*(.+?)\*\*|\*(.+?)\*|`(.+?)`');

/// The pieces of a line: `b`, `i`, `c`, or nothing special.
Iterable<(String, String)> markPieces(String line) sync* {
  var at = 0;
  for (final m in _inline.allMatches(line)) {
    if (m.start > at) yield ('', line.substring(at, m.start));
    yield m[1] != null ? ('b', m[1]!) : (m[2] != null ? ('i', m[2]!) : ('c', m[3]!));
    at = m.end;
  }
  if (at < line.length) yield ('', line.substring(at));
}

class _Words extends StatelessWidget {
  const _Words(this.text);
  final String text;

  @override
  Widget build(BuildContext context) {
    final t = Theme.of(context).textTheme;
    const code = TextStyle(fontFamily: codeFont, fontFamilyFallback: codeFonts, fontSize: 13);
    Widget line(String s, [TextStyle? style]) => Text.rich(
      TextSpan(
        style: style,
        children: [
          for (final (k, p) in markPieces(s))
            TextSpan(
              text: p,
              style: switch (k) {
                'b' => const TextStyle(fontWeight: FontWeight.w700),
                'i' => const TextStyle(fontStyle: FontStyle.italic),
                'c' => code,
                _ => null,
              },
            ),
        ],
      ),
    );
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        for (final l in markLines(text))
          Padding(
            padding: EdgeInsets.only(top: l.mark == Mark.heading ? 10 : 3, bottom: 3),
            child: switch (l.mark) {
              Mark.heading => line(l.text, [t.headlineSmall, t.titleLarge, t.titleMedium, t.titleSmall][l.level - 1]),
              Mark.item => Row(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  const Text('  •  '),
                  Expanded(child: line(l.text)),
                ],
              ),
              Mark.code => Text(l.text, style: code),
              Mark.line => line(l.text),
            },
          ),
      ],
    );
  }
}

/// The first rows of an answer.
class AnswerRows extends StatelessWidget {
  const AnswerRows(this.a, {this.most = _shown, this.height = 320, super.key});
  final CellAnswer a;
  final int most;
  final double height;

  @override
  Widget build(BuildContext context) {
    final n = a.rows.length.clamp(0, most);
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        ConstrainedBox(
          constraints: BoxConstraints(maxHeight: height),
          child: SingleChildScrollView(
            child: SingleChildScrollView(
              scrollDirection: Axis.horizontal,
              child: DataTable(
                headingRowHeight: 32,
                dataRowMinHeight: 26,
                dataRowMaxHeight: 26,
                columnSpacing: 24,
                horizontalMargin: 12,
                columns: [for (final x in a.columns) DataColumn(label: Text(x.name), numeric: x.numeric)],
                rows: [
                  for (var r = 0; r < n; r++)
                    DataRow(
                      cells: [
                        for (var i = 0; i < a.columns.length; i++)
                          DataCell(
                            ConstrainedBox(
                              constraints: const BoxConstraints(maxWidth: 320),
                              child: switch (a.at(r, i)) {
                                null => Text('NULL', style: TextStyle(color: Theme.of(context).hintColor)),
                                final v => Text(v, maxLines: 1, overflow: TextOverflow.ellipsis),
                              },
                            ),
                          ),
                      ],
                    ),
                ],
              ),
            ),
          ),
        ),
        Hint(n < a.rows.length ? tr('Shown: {0} of {1}', [count(n), a.told]) : a.told),
      ],
    );
  }
}

/// The notebook as a page of its own, what the statements gave with it: for
/// someone without the database.
String notebookHtml(String title, List<Cell> cells) {
  const e = HtmlEscape();
  final b = StringBuffer(
    '<!DOCTYPE html>\n<html><head><meta charset="utf-8">'
    '<meta name="viewport" content="width=device-width, initial-scale=1"><title>${e.convert(title)}</title>\n<style>\n'
    'body{font:16px/1.5 system-ui,sans-serif;max-width:900px;margin:2rem auto;padding:0 1rem;color:#1f2328}\n'
    'pre{background:#f6f8fa;padding:.8rem;border-radius:6px;overflow-x:auto;font-size:13px}\n'
    '.rows{overflow-x:auto}table{border-collapse:collapse;font-size:14px}\n'
    'td,th{border:1px solid #d1d9e0;padding:.25rem .6rem;text-align:left}.n{text-align:right}\n'
    'small,.null{color:#59636e}svg{max-width:100%;height:auto}\n</style></head><body>\n',
  );
  String line(String s) => [
    for (final (k, p) in markPieces(s))
      switch (k) {
        'b' => '<strong>${e.convert(p)}</strong>',
        'i' => '<em>${e.convert(p)}</em>',
        'c' => '<code>${e.convert(p)}</code>',
        _ => e.convert(p),
      },
  ].join();
  for (final c in cells) {
    if (!c.sql) {
      for (final l in markLines(c.text.text)) {
        b.writeln(switch (l.mark) {
          Mark.heading => '<h${l.level}>${line(l.text)}</h${l.level}>',
          Mark.item => '<ul><li>${line(l.text)}</li></ul>',
          Mark.code => '<pre>${e.convert(l.text)}</pre>',
          Mark.line => '<p>${line(l.text)}</p>',
        });
      }
      continue;
    }
    b.writeln('<pre>${e.convert(c.text.text.trim())}</pre>');
    final a = c.answer;
    if (a == null) continue;
    final spec = c.plan != null && c.plan!.fits(a.columns)
        ? chartOf(c.plan!, a.columns, a.rows.length, a.at).spec
        : null;
    if (spec != null) {
      b.writeln(chartSvg(spec, const Size(900, 420)));
      continue;
    }
    String cls(int i) => a.columns[i].numeric ? ' class="n"' : '';
    b.writeln('<div class="rows"><table><tr>');
    for (final (i, x) in a.columns.indexed) {
      b.write('<th${cls(i)}>${e.convert(x.name)}</th>');
    }
    b.writeln('</tr>');
    for (var r = 0; r < a.rows.length && r < _shown; r++) {
      b.write('<tr>');
      for (var i = 0; i < a.columns.length; i++) {
        b.write(switch (a.at(r, i)) {
          null => '<td class="null">NULL</td>',
          final v => '<td${cls(i)}>${e.convert(v)}</td>',
        });
      }
      b.writeln('</tr>');
    }
    b.writeln('</table></div>');
    if (a.rows.length > _shown || a.more) {
      b.writeln(
        '<small>${e.convert(tr('Shown: {0} of {1}', [count(_shown.clamp(0, a.rows.length)), a.told]))}</small>',
      );
    }
  }
  b.writeln('</body></html>');
  return b.toString();
}

class NotebookPage extends StatefulWidget {
  const NotebookPage(this.app, this.w, {this.path, super.key});
  final AppState app;
  final Workspace w;
  final String? path;

  static Future<void> show(BuildContext context, AppState app, Workspace w, {String? path}) =>
      Navigator.of(context).push(MaterialPageRoute<void>(builder: (_) => NotebookPage(app, w, path: path)));

  /// Asks which, and opens it.
  static Future<void> open(BuildContext context, AppState app, Workspace w) async {
    final f = await openFile(acceptedTypeGroups: _files);
    if (f != null && context.mounted) await show(context, app, w, path: f.path);
  }

  @override
  State<NotebookPage> createState() => NotebookPageState();
}

class NotebookPageState extends State<NotebookPage> {
  List<Cell> cells = [];
  String? path;
  String _saved = '';

  /// A session of its own: long work in the page's does not hold it up.
  Future<int>? _conn;
  bool _all = false, _gone = false;

  Workspace get w => widget.w;
  bool get edited => notebookText(cells) != _saved;
  String get title => path == null ? tr('New notebook') : fileName(path!);

  @override
  void initState() {
    super.initState();
    widget.app.guards.add(_leave);
    cells = [
      Cell(w.conn, sql: false, text: '# ${tr('New notebook')}\n\n${tr('What is this about?')}'),
      Cell(w.conn, sql: true, text: w.chosen()?.trim() ?? ''),
    ];
    _saved = notebookText(cells);
    path = widget.path;
    if (path != null) {
      cells = [];
      unawaited(_read(path!));
    }
  }

  @override
  void dispose() {
    _gone = true;
    widget.app.guards.remove(_leave);
    _conn?.then(Core.disconnect).ignore();
    for (final c in cells) {
      c.dispose();
    }
    super.dispose();
  }

  Future<void> _read(String from) async {
    try {
      final r = await Core.slow({'op': 'open_sql', 'path': from}) as Map<String, dynamic>;
      if (!mounted) return;
      setState(() {
        cells = cellsOf(r['text'] as String, w.conn);
        _saved = notebookText(cells);
      });
    } on CoreError catch (e) {
      if (mounted) fail(context, e.message);
    }
  }

  Future<int> _session() => _conn ??= () async {
    final c = await Core.slow({'op': 'beside', 'conn': w.conn, 'temp': Directory.systemTemp.path}) as int;
    if (w.schemas.isNotEmpty) Core.chooseSchema(c, w.schema);
    return c;
  }();

  Future<void> run(Cell c) async {
    final sql = c.text.text.trim();
    if (sql.isEmpty || c.busy) return;
    final turn = ++c.turn;
    setState(() {
      c.busy = true;
      c.error = null;
    });
    CellAnswer? answer;
    String? error;
    try {
      final s = await _session();
      answer = CellAnswer(
        w,
        await Core.slow({'op': 'cell', 'conn': s, 'sql': sql, 'target': w.target, 'hide': true})
            as Map<String, dynamic>,
      );
    } on CoreError catch (e) {
      error = e.message;
      // It may be the session that is lost: the next time has another.
      final old = _conn;
      _conn = null;
      old?.then(Core.disconnect).ignore();
    }
    if (_gone || turn != c.turn) return;
    setState(() {
      c.busy = false;
      c.answer = answer;
      c.error = error;
      if (answer != null && c.plan != null && !c.plan!.fits(answer.columns)) c.plan = ChartPlan.guess(answer.columns);
    });
  }

  /// One after the other, to the first that fails.
  Future<void> runAll() async {
    setState(() => _all = true);
    for (final c in [...cells]) {
      if (_gone || !_all) break;
      if (c.sql && cells.contains(c)) await run(c);
      if (c.error != null) break;
    }
    if (!_gone) setState(() => _all = false);
  }

  void _add(int at, {required bool sql}) => setState(() {
    cells.insert(at, Cell(w.conn, sql: sql)..open = !sql);
  });

  /// Has the AI write a statement for a question: it is put under the last
  /// with the question over it, run, and drawn if there is something to draw.
  Future<void> ask() => askAi(context, widget.app, w, use: (tr('Put it in the notebook'), put));

  Future<void> put(String question, String sql) async {
    final c = Cell(w.conn, sql: true, text: sql);
    setState(() {
      if (cells.lastOrNull case final l? when l.sql && l.text.text.trim().isEmpty) cells.removeLast();
      if (question.isNotEmpty) cells.add(Cell(w.conn, sql: false, text: '## $question'));
      cells.add(c);
    });
    await run(c);
    final a = c.answer;
    if (_gone || a == null || a.rows.length < 2 || a.rows.length > 60) return;
    setState(() => c.plan = ChartPlan.guess(a.columns));
  }

  /// Why [c] failed, or how it is changed: what comes of it takes its place.
  Future<void> _askOf(Cell c) => askAi(
    context,
    widget.app,
    w,
    failed: c.error == null ? null : (sql: c.text.text.trim(), error: c.error!),
    at: c.text.text,
    use: (
      tr('Put it in its place'),
      (_, sql) {
        c.text.text = sql;
        unawaited(run(c));
      },
    ),
  );

  void _move(int from, int to) => setState(() => cells.insert(to, cells.removeAt(from)));

  void _remove(Cell c) {
    final at = cells.indexOf(c);
    c.turn++;
    c.busy = false;
    setState(() => cells.remove(c));
    say(
      context,
      tr('Removed.'),
      action: SnackBarAction(
        label: tr('Undo'),
        onPressed: () {
          if (!_gone) setState(() => cells.insert(at.clamp(0, cells.length), c));
        },
      ),
    );
  }

  Future<bool> save({bool as = false}) async {
    var to = as ? null : path;
    if (to == null) {
      final place = await getSaveLocation(
        suggestedName: path == null ? 'notebook.md' : title,
        acceptedTypeGroups: _files,
      );
      if (place == null) return false;
      to = place.path;
    }
    return saveAt(to);
  }

  Future<bool> saveAt(String to) async {
    final text = notebookText(cells);
    try {
      await File(to).writeAsString(text, flush: true);
      if (!mounted) return true;
      setState(() {
        path = to;
        _saved = text;
      });
      return true;
    } on FileSystemException catch (e) {
      if (mounted) fail(context, tr('Not saved: {0}', [e.osError?.message ?? e.message]));
      return false;
    }
  }

  Future<void> _export() async {
    final name = _name;
    final place = await getSaveLocation(
      initialDirectory: widget.app.export.folder,
      suggestedName: '$name.html',
      acceptedTypeGroups: [
        const XTypeGroup(label: 'HTML', extensions: ['html']),
      ],
    );
    if (place == null) return;
    try {
      await File(place.path).writeAsString(notebookHtml(name, cells), flush: true);
      if (mounted) say(context, tr('Saved: {0}', [place.path]));
    } on FileSystemException catch (e) {
      if (mounted) fail(context, tr('Not saved: {0}', [e.osError?.message ?? e.message]));
    }
  }

  String get _name => title.replaceFirst(RegExp(r'\.md$'), '');

  Future<void> _report() =>
      askReport(context, widget.app, w, _name, (statements) => notebookParts(cells, statements: statements));

  /// Of its file, as it is then.
  Future<void> _regularly() async {
    if ((edited || path == null) && !await save() || !mounted) return;
    await TimedForm.ask(context, widget.app, w, report: path, name: _name);
  }

  Future<bool> _leave() async {
    if (!edited) return true;
    final yes = await showDialog<bool>(
      context: context,
      builder: (context) => AlertDialog(
        scrollable: true,
        title: Text(tr('Save the notebook?')),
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

  // -------------------------------------------------------------- the page

  Widget _drawn(Cell c, CellAnswer a) {
    final made = chartOf(c.plan!, a.columns, a.rows.length, a.at);
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        ChartChoices(plan: c.plan!, columns: a.columns, change: (f) => setState(() => f(c.plan!))),
        const SizedBox(height: 8),
        if (made.spec case final s?)
          ColoredBox(
            color: ChartInk.of(Theme.of(context).brightness).surface,
            child: SizedBox(height: 320, child: Chart(s)),
          ),
        for (final n in made.notes) Hint(n),
        if (a.more) Hint(tr('Made of {0}.', [a.told])),
      ],
    );
  }

  Widget _cell(int i, bool touch) {
    final c = cells[i];
    final scheme = Theme.of(context).colorScheme;
    final menu = PopupMenuButton<VoidCallback>(
      tooltip: tr('More'),
      icon: const Icon(Icons.more_horiz, size: 18),
      onSelected: (f) => f(),
      itemBuilder: (_) => [
        if (c.sql && widget.app.assistant.on && c.text.text.trim().isNotEmpty)
          PopupMenuItem(value: () => _askOf(c), child: Text(c.error == null ? tr('Ask AI…') : tr('Ask AI why'))),
        PopupMenuItem(value: () => _add(i + 1, sql: true), child: Text(tr('A statement under it'))),
        PopupMenuItem(value: () => _add(i + 1, sql: false), child: Text(tr('Words under it'))),
        PopupMenuItem(enabled: i > 0, value: () => _move(i, i - 1), child: Text(tr('Move up'))),
        PopupMenuItem(enabled: i < cells.length - 1, value: () => _move(i, i + 1), child: Text(tr('Move down'))),
        PopupMenuItem(value: () => _remove(c), child: Text(tr('Remove'))),
      ],
    );
    if (!c.sql) {
      return Row(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Expanded(
            child: c.open
                ? CallbackShortcuts(
                    bindings: {const SingleActivator(LogicalKeyboardKey.escape): () => setState(() => c.open = false)},
                    child: TextField(
                      controller: c.text,
                      autofocus: true,
                      minLines: 2,
                      maxLines: null,
                      decoration: InputDecoration(hintText: tr('Words, in Markdown: # heading, - list, **bold**')),
                      onChanged: (_) => setState(() {}),
                      onTapOutside: (_) => setState(() => c.open = false),
                    ),
                  )
                : InkWell(
                    onTap: () => setState(() => c.open = true),
                    child: c.text.text.trim().isEmpty ? Hint(tr('Nothing is written here yet.')) : _Words(c.text.text),
                  ),
          ),
          menu,
        ],
      );
    }
    final a = c.answer;
    final lines = '\n'.allMatches(c.text.text).length + 1;
    return DecoratedBox(
      decoration: BoxDecoration(
        border: Border.all(color: scheme.outlineVariant),
        borderRadius: BorderRadius.circular(8),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Row(
            children: [
              const SizedBox(width: 4),
              IconButton(
                tooltip: tr('Run'),
                visualDensity: VisualDensity.compact,
                icon: const Icon(Icons.play_arrow, size: 20),
                onPressed: c.busy ? null : () => run(c),
              ),
              Expanded(child: c.busy ? const LinearProgressIndicator() : const SizedBox()),
              if (a != null)
                IconButton(
                  tooltip: c.plan != null ? tr('Show it as rows') : tr('Show it as a chart'),
                  visualDensity: VisualDensity.compact,
                  isSelected: c.plan != null,
                  icon: const Icon(Icons.bar_chart, size: 18),
                  onPressed: () {
                    final p = c.plan == null ? ChartPlan.guess(a.columns) : null;
                    if (c.plan == null && p == null) {
                      return say(context, tr('There is no number in it to be drawn.'));
                    }
                    setState(() => c.plan = p);
                  },
                ),
              menu,
            ],
          ),
          SizedBox(
            // For fingers the letters are larger, and a row of signs is below.
            height: touch ? (lines * 26.0 + 84).clamp(136.0, 360.0) : (lines * 21.0 + 40).clamp(82.0, 360.0),
            child: SqlEditor(controller: c.text as SqlController, conn: w.conn, onRun: () => run(c), touch: touch),
          ),
          if (c.error != null || a != null)
            Padding(
              padding: const EdgeInsets.fromLTRB(12, 8, 12, 10),
              child: c.error != null ? Wrong(c.error!) : (c.plan != null ? _drawn(c, a!) : AnswerRows(a!)),
            ),
        ],
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final touch = small(context);
    return PopScope(
      canPop: false,
      onPopInvokedWithResult: (gone, _) async {
        if (gone || !await _leave() || !context.mounted) return;
        Navigator.of(context).pop();
      },
      child: Scaffold(
        appBar: AppBar(
          title: Text('$title${edited ? ' •' : ''} · ${w.title}', overflow: TextOverflow.ellipsis),
          actions: [
            PopupMenuButton<VoidCallback>(
              tooltip: tr('More'),
              onSelected: (f) => f(),
              itemBuilder: (_) => [
                PopupMenuItem(value: () => save(as: true), child: Text(tr('Save as…'))),
                PopupMenuItem(value: _export, child: Text(tr('Save as a page, with its results…'))),
                PopupMenuItem(value: _report, child: Text(tr('Save as PDF, with its results…'))),
                PopupMenuItem(value: _regularly, child: Text(tr('Make a report regularly…'))),
              ],
            ),
          ],
        ),
        bottomNavigationBar: PageBar(
          children: [
            if (_all)
              OtherButton(tr('Stop after this one'), () => setState(() => _all = false))
            else
              OtherButton(tr('Run all'), runAll),
            MainButton(tr('Save'), edited || path == null ? save : null),
          ],
        ),
        body: SafeArea(
          child: Align(
            alignment: Alignment.topCenter,
            child: ConstrainedBox(
              constraints: const BoxConstraints(maxWidth: 940),
              child: ListView(
                padding: EdgeInsets.all(touch ? 10 : 20),
                children: [
                  for (var i = 0; i < cells.length; i++)
                    Padding(
                      key: ObjectKey(cells[i]),
                      padding: const EdgeInsets.only(bottom: 14),
                      child: _cell(i, touch),
                    ),
                  Wrap(
                    spacing: 8,
                    runSpacing: 8,
                    children: [
                      OtherButton(tr('Add a statement'), () => _add(cells.length, sql: true)),
                      OtherButton(tr('Add words'), () => _add(cells.length, sql: false)),
                      if (widget.app.assistant.on) OtherButton(tr('Ask AI…'), ask),
                    ],
                  ),
                  const SizedBox(height: 12),
                  Hint(
                    tr(
                      'Only statements that read run here, so all of it can be run again at any time. The file holds the words and the statements, not the rows.',
                    ),
                  ),
                ],
              ),
            ),
          ),
        ),
      ),
    );
  }
}
