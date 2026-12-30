// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

/// A notebook or a dashboard with what its statements gave, as PDF: words,
/// tables that go on from page to page, and charts as drawings. It is put
/// together where no page waits for it.
library;

import 'dart:io';
import 'dart:isolate';
import 'dart:math';
import 'dart:typed_data';
import 'dart:ui' show Color, Offset, Rect, Size;

import 'package:file_selector/file_selector.dart';
import 'package:material_ui/material_ui.dart' as ui;
import 'package:pdf/pdf.dart';
import 'package:pdf/widgets.dart';

import 'assets.dart';
import 'chart.dart';
import 'core.dart';
import 'dashboard.dart';
import 'model.dart';
import 'notebook.dart';
import 'result_chart.dart';
import 'status_bar.dart' show count;
import 'ui.dart' show cancelButton, MainButton, fail, say, plainName;
import 'words.dart';

/// Rows of one table; more are told of.
const reportRows = 1000;

/// Longer values are cut: a table's row has to fit a page.
const _longest = 300;

/// How wide a chart is laid out, for letters of a size that suits the page.
const _chart = Size(700, 320);

sealed class Part {
  const Part();
}

/// Markdown.
class WordsPart extends Part {
  const WordsPart(this.text);
  final String text;
}

class SqlPart extends Part {
  const SqlPart(this.text);
  final String text;
}

class TitlePart extends Part {
  const TitlePart(this.text);
  final String text;
}

class NotePart extends Part {
  const NotePart(this.text, {this.wrong = false});
  final String text;
  final bool wrong;
}

class FigurePart extends Part {
  const FigurePart(this.text);
  final String text;
}

class RowsPart extends Part {
  const RowsPart(this.columns, this.rows);

  /// Each with whether it is of numbers.
  final List<(String, bool)> columns;
  final List<List<String?>> rows;
}

class ChartPart extends Part {
  const ChartPart(this.strokes, this.size);
  final List<Stroke> strokes;
  final Size size;
}

/// How a report looks, on top of what it says. As it is here: as ever.
class ReportLook {
  const ReportLook({this.logo, this.header = '', this.accent});

  /// PNG or JPEG: at the top of every page.
  final Uint8List? logo;

  /// Words at the top of every page, as whose report it is.
  final String header;

  /// Of titles and headings, and of the line under the top. On white paper:
  /// a dark one.
  final Color? accent;
}

class Report {
  const Report({
    required this.title,
    required this.under,
    required this.parts,
    this.letter = false,
    this.look = const ReportLook(),
  });
  final String title;

  /// What it is of, and when: on every page.
  final String under;
  final List<Part> parts;

  /// Letter's paper instead of A4.
  final bool letter;
  final ReportLook look;
}

/// How an answer is told: as a chart, as one figure, or as rows.
List<Part> answerParts(CellAnswer a, ChartPlan? plan, {bool figure = false}) {
  final made = plan != null && plan.fits(a.columns) ? chartOf(plan, a.columns, a.rows.length, a.at) : null;
  if (made?.spec case final spec?) {
    // A few bars need no more room than they take.
    final size = spec.kind == ChartKind.bars
        ? Size(_chart.width, (spec.labels.length * spec.series.length * 34.0 + 60).clamp(110, _chart.height))
        : _chart;
    return [
      ChartPart(chartStrokes(spec, size), size),
      for (final n in made!.notes) NotePart(n),
      if (a.more) NotePart(tr('Made of {0}.', [a.told])),
    ];
  }
  if (figure && a.rows.length == 1 && a.columns.length == 1) return [FigurePart(a.at(0, 0) ?? 'NULL')];
  final n = min(a.rows.length, reportRows);
  String? cell(int r, int c) {
    final v = a.at(r, c);
    return v == null || v.length <= _longest ? v : '${v.substring(0, _longest)}…';
  }

  return [
    if (a.columns.isNotEmpty)
      RowsPart(
        [for (final c in a.columns) (c.name, c.numeric)],
        [
          for (var r = 0; r < n; r++) [for (var c = 0; c < a.columns.length; c++) cell(r, c)],
        ],
      ),
    NotePart(n < a.rows.length ? tr('Shown: {0} of {1}', [count(n), a.told]) : a.told),
  ];
}

List<Part> notebookParts(List<Cell> cells, {required bool statements}) => [
  for (final c in cells)
    if (!c.sql)
      WordsPart(c.text.text)
    else ...[
      if (statements && c.text.text.trim().isNotEmpty) SqlPart(c.text.text.trim()),
      if (c.answer case final a?) ...answerParts(a, c.plan),
      if (c.error case final e?) NotePart(e, wrong: true),
    ],
];

List<Part> boardParts(Board b, {required bool statements}) => [
  for (final t in b.tiles) ...[
    TitlePart(t.title),
    if (statements) SqlPart(t.sql.trim()),
    if (t.answer case final a?) ...answerParts(a, (t.drawn ?? false) ? t.plan : null, figure: true),
    if (t.error case final e?) NotePart(e, wrong: true),
  ],
];

Future<Report> reportOf(AppState app, Workspace w, String title, List<Part> parts, {bool letter = false}) async {
  final n = DateTime.now().toIso8601String();
  return Report(
    title: title,
    under: '${w.title} · ${n.substring(0, 10)} ${n.substring(11, 16)}',
    parts: parts,
    letter: letter,
    look: await _lookOf(app, w.title),
  );
}

/// The last extension that has one says it.
Future<ReportLook> _lookOf(AppState app, String connection) async {
  for (final x in app.extensions.reversed) {
    try {
      if (await x.reportLook(app, connection) case final look?) return look;
    } on Object catch (e) {
      throw CoreError(tr('The look of the report could not be had: {0}', [e is CoreError ? e.message : e]));
    }
  }
  return const ReportLook();
}

Future<Uint8List> reportPdf(Report r) async {
  final fonts = [
    for (final f in const ['NotoSans-Regular', 'NotoSans-SemiBold', 'NotoSans-Italic', 'NotoSansMono-Regular'])
      await ours.load('assets/fonts/$f.ttf'),
  ];
  try {
    return await _apart(r, fonts, tr('{0} of {1}', const ['{0}', '{1}']));
  } on _NoPicture {
    throw CoreError(tr('The logo is not a picture that can be read: it has to be PNG or JPEG.'));
  }
}

class _NoPicture implements Exception {}

/// Apart from what called it: nothing of a page is to go along.
Future<Uint8List> _apart(Report r, List<ByteData> fonts, String page) => Isolate.run(() => _make(r, fonts, page));

final _ink = PdfColor.fromInt(0xFF1F2328), _quiet = PdfColor.fromInt(0xFF59636E);
final _line = PdfColor.fromInt(0xFFD1D9E0), _back = PdfColor.fromInt(0xFFF6F8FA), _bad = PdfColor.fromInt(0xFFB3261E);

/// The room a column wants, by its longest value.
double _wants(RowsPart t, int c) {
  var n = t.columns[c].$1.length;
  for (final r in t.rows) {
    n = max(n, r[c]?.length ?? 4);
  }
  return n.clamp(3, 34) * 4.6 + 10;
}

Future<Uint8List> _make(Report r, List<ByteData> fonts, String page) {
  final [regular, bold, italic, mono] = [for (final f in fonts) Font.ttf(f)];
  final ImageProvider? logo;
  try {
    logo = r.look.logo == null ? null : MemoryImage(r.look.logo!);
  } on Object {
    throw _NoPicture();
  }
  final accent = r.look.accent == null ? null : PdfColor.fromInt(r.look.accent!.toARGB32() | 0xFF000000);
  final heading = accent ?? _ink;
  final paper = r.letter ? PdfPageFormat.letter : PdfPageFormat.a4;
  const margin = 42.0;
  // Lying, if a table fits on such a page that does not on one that stands.
  final lies = r.parts.whereType<RowsPart>().any((t) {
    final w = Iterable<int>.generate(t.columns.length).fold(0.0, (w, c) => w + _wants(t, c)) + 2 * margin;
    return w > paper.width && w <= paper.height;
  });
  final format = lies ? paper.landscape : paper;
  final wide = format.width - 2 * margin;
  final code = TextStyle(font: mono, fontSize: 8.5, color: _ink);

  Widget line(String s, TextStyle style) => RichText(
    overflow: TextOverflow.span,
    text: TextSpan(
      style: style,
      children: [
        for (final (k, p) in markPieces(s))
          TextSpan(
            text: p,
            style: switch (k) {
              'b' => TextStyle(font: bold),
              'i' => TextStyle(font: italic),
              'c' => TextStyle(font: mono, fontSize: (style.fontSize ?? 10) * 0.9),
              _ => null,
            },
          ),
      ],
    ),
  );
  final doc = Document(title: r.title, producer: 'nucleus workbench');
  final body = TextStyle(font: regular, fontSize: 10, color: _ink, lineSpacing: 2.5);

  /// In pieces, so that long ones go on on the next page.
  Iterable<Widget> block(String text) sync* {
    final all = text.split('\n');
    for (var i = 0; i < all.length; i += 12) {
      yield Container(
        width: double.infinity,
        color: _back,
        padding: EdgeInsets.fromLTRB(8, i == 0 ? 6 : 0, 8, i + 12 >= all.length ? 6 : 0),
        child: Text(all.sublist(i, min(all.length, i + 12)).join('\n'), style: code),
      );
    }
    yield SizedBox(height: 8);
  }

  Iterable<Widget> words(String text) sync* {
    for (final l in markLines(text)) {
      switch (l.mark) {
        case Mark.heading:
          yield NewPage(freeSpace: 80);
          yield SizedBox(height: 8);
          yield line(l.text, TextStyle(font: bold, fontSize: [18.0, 14.0, 12.0, 10.5][l.level - 1], color: heading));
          yield SizedBox(height: 5);
        case Mark.item:
          yield Row(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              SizedBox(width: 14, child: Text('•', style: body)),
              Expanded(child: line(l.text, body)),
            ],
          );
          yield SizedBox(height: 3);
        case Mark.code:
          yield* block(l.text);
        case Mark.line:
          yield line(l.text, body);
          yield SizedBox(height: 7);
      }
    }
  }

  Iterable<Widget> table(RowsPart t) sync* {
    final wants = [for (var c = 0; c < t.columns.length; c++) min(_wants(t, c), wide)];
    // More columns than a page is wide: in several tables, each with the first.
    final parts = <List<int>>[];
    var now = <int>[], room = wide;
    for (var c = 0; c < wants.length; c++) {
      if (now.isNotEmpty && wants[c] > room && now.length > (parts.isEmpty ? 0 : 1)) {
        parts.add(now);
        now = wants[0] < wide / 3 ? [0] : [];
        room = wide - (now.isEmpty ? 0 : wants[0]);
      }
      now.add(c);
      room -= wants[c];
    }
    parts.add(now);
    final small = TextStyle(font: regular, fontSize: 8, color: _ink);
    final strong = TextStyle(font: bold, fontSize: 8, color: _ink);
    Widget cell(String? v, int c, TextStyle style) => Padding(
      padding: const EdgeInsets.symmetric(horizontal: 4, vertical: 2.5),
      child: Text(
        v ?? 'NULL',
        style: v == null ? style.copyWith(color: _quiet) : style,
        textAlign: t.columns[c].$2 ? TextAlign.right : TextAlign.left,
      ),
    );
    for (final columns in parts) {
      final sum = columns.fold(0.0, (w, c) => w + wants[c]);
      // Its heading is not left alone at a page's end.
      yield NewPage(freeSpace: 70);
      yield Table(
        // A narrow one is not drawn out over the page.
        tableWidth: sum < wide * 0.75 ? TableWidth.min : TableWidth.max,
        columnWidths: {
          for (final (i, c) in columns.indexed)
            i: sum < wide * 0.75 ? FixedColumnWidth(wants[c]) : FlexColumnWidth(wants[c]),
        },
        border: TableBorder(
          horizontalInside: BorderSide(color: _line, width: 0.5),
          bottom: BorderSide(color: _line, width: 0.5),
        ),
        children: [
          TableRow(
            repeat: true,
            decoration: BoxDecoration(color: _back),
            children: [for (final c in columns) cell(t.columns[c].$1, c, strong)],
          ),
          for (final row in t.rows) TableRow(children: [for (final c in columns) cell(row[c], c, small)]),
        ],
      );
      yield SizedBox(height: 6);
    }
  }

  Widget chart(ChartPart p) {
    final w = min(wide, 560.0), scale = w / p.size.width;
    return Container(
      width: w,
      height: p.size.height * scale,
      decoration: BoxDecoration(border: Border.all(color: _line, width: 0.5)),
      child: CustomPaint(
        size: PdfPoint(w, p.size.height * scale),
        painter: (canvas, size) {
          final pen = _PdfPen(canvas, Context(document: doc.document), regular, bold, scale, size.y);
          for (final s in p.strokes) {
            s(pen);
          }
        },
      ),
    );
  }

  doc.addPage(
    MultiPage(
      maxPages: 100000,
      pageTheme: PageTheme(
        pageFormat: format,
        margin: const EdgeInsets.all(margin),
        theme: ThemeData.withFont(base: regular, bold: bold, italic: italic, boldItalic: bold),
      ),
      header: logo == null && r.look.header.isEmpty
          ? null
          : (_) => Container(
              margin: const EdgeInsets.only(bottom: 14),
              padding: const EdgeInsets.only(bottom: 6),
              decoration: BoxDecoration(
                border: Border(
                  bottom: BorderSide(color: accent ?? _line, width: accent == null ? 0.5 : 1),
                ),
              ),
              child: Row(
                children: [
                  if (logo != null) ...[
                    ConstrainedBox(constraints: const BoxConstraints(maxHeight: 30, maxWidth: 160), child: Image(logo)),
                    SizedBox(width: 12),
                  ],
                  Expanded(
                    child: Text(
                      r.look.header,
                      maxLines: 2,
                      textAlign: logo == null ? TextAlign.left : TextAlign.right,
                      style: TextStyle(font: regular, fontSize: 9, color: _quiet),
                    ),
                  ),
                ],
              ),
            ),
      footer: (c) => Padding(
        padding: const EdgeInsets.only(top: 10),
        child: Row(
          children: [
            Expanded(
              child: Text(
                c.pageNumber == 1 ? r.under : '${r.title} · ${r.under}',
                maxLines: 1,
                style: TextStyle(font: regular, fontSize: 8, color: _quiet),
              ),
            ),
            SizedBox(width: 12),
            Text(
              page.replaceFirst('{0}', '${c.pageNumber}').replaceFirst('{1}', '${c.pagesCount}'),
              style: TextStyle(font: regular, fontSize: 8, color: _quiet),
            ),
          ],
        ),
      ),
      build: (_) => [
        // A notebook that begins with its own heading has its title.
        if (!(r.parts.firstOrNull is WordsPart && (r.parts.first as WordsPart).text.trimLeft().startsWith('# '))) ...[
          Text(
            r.title,
            style: TextStyle(font: bold, fontSize: 18, color: heading),
          ),
          SizedBox(height: 10),
        ],
        for (final p in r.parts)
          ...switch (p) {
            WordsPart(:final text) => words(text),
            SqlPart(:final text) => block(text),
            TitlePart(:final text) => [
              NewPage(freeSpace: 110),
              SizedBox(height: 8),
              Text(
                text,
                style: TextStyle(font: bold, fontSize: 12, color: heading),
              ),
              SizedBox(height: 5),
            ],
            NotePart(:final text, :final wrong) => [
              Text(
                text,
                style: TextStyle(font: regular, fontSize: 8, color: wrong ? _bad : _quiet),
              ),
              SizedBox(height: 10),
            ],
            FigurePart(:final text) => [
              Text(
                text,
                style: TextStyle(font: bold, fontSize: 26, color: _ink),
              ),
              SizedBox(height: 10),
            ],
            RowsPart() => p.rows.isEmpty && p.columns.isEmpty ? const <Widget>[] : table(p),
            ChartPart() => [chart(p), SizedBox(height: 8)],
          },
      ],
    ),
  );
  return doc.save();
}

/// A chart's strokes onto a page, whose height grows upwards.
class _PdfPen implements ChartPen {
  _PdfPen(this.g, this.context, this.regular, this.bold, this.k, this.high);
  final PdfGraphics g;
  final Context context;
  final Font regular, bold;
  final double k, high;

  double x(double v) => v * k;
  double y(double v) => high - v * k;
  static PdfColor _c(Color c) => PdfColor.fromInt(c.toARGB32() | 0xFF000000);

  @override
  void line(Offset a, Offset b, Color c, {double width = 1, bool dashed = false}) {
    g
      ..saveContext()
      ..setStrokeColor(_c(c))
      ..setLineWidth(width * k);
    if (dashed) g.setLineDashPattern([6 * k, 4 * k]);
    g
      ..drawLine(x(a.dx), y(a.dy), x(b.dx), y(b.dy))
      ..strokePath()
      ..restoreContext();
  }

  @override
  void trace(List<Offset> points, Color c) {
    if (points.isEmpty) return;
    g
      ..saveContext()
      ..setStrokeColor(_c(c))
      ..setLineWidth(2 * k)
      ..setLineJoin(PdfLineJoin.round)
      ..setLineCap(PdfLineCap.round)
      ..moveTo(x(points.first.dx), y(points.first.dy));
    for (final p in points.skip(1)) {
      g.lineTo(x(p.dx), y(p.dy));
    }
    g
      ..strokePath()
      ..restoreContext();
  }

  @override
  void bar(Rect r, Color c, {required bool lying, required bool negative}) {
    final e = min(4.0, min(r.width, r.height) / 2) * k;
    final (a, b, l, t) = (x(r.left), x(r.right), y(r.bottom), y(r.top));
    g
      ..setFillColor(_c(c))
      ..drawRRect(a, l, b - a, t - l, e, e)
      ..fillPath();
    // Round at its far end alone.
    lying ? g.drawRect(negative ? b - e : a, l, e, t - l) : g.drawRect(a, negative ? t - e : l, b - a, e);
    g.fillPath();
  }

  @override
  void dot(Offset at, double r, Color c, Color ring, {double opacity = 1}) {
    for (final (size, colour) in [(r + 2, ring), (r, Color.lerp(ring, c, opacity)!)]) {
      g
        ..setFillColor(_c(colour))
        ..drawEllipse(x(at.dx), y(at.dy), size * k, size * k)
        ..fillPath();
    }
  }

  @override
  void text(Offset at, String s, Color c, double size, {double align = 0, bool strong = false}) {
    final font = (strong ? bold : regular).getFont(context), points = size * k;
    final wide = font.stringMetrics(s).advanceWidth * points;
    g
      ..setFillColor(_c(c))
      ..drawString(font, points, s, x(at.dx) - wide * align, y(at.dy + size));
  }
}

// ---------------------------------------------------------------- the asking

/// Runs all of a notebook's or a dashboard's statements in a session of its
/// own, and writes what they gave to [path].
Future<void> writeReport(
  AppState app,
  Workspace w,
  String title,
  String path, {

  /// A notebook's file; null: the connection's dashboard.
  String? notebook,
  bool statements = false,
  bool letter = false,
  bool Function()? stopping,
}) async {
  final cells = <Cell>[];
  Board? board;
  if (notebook == null) {
    board = await Board.read(w);
    if (board.tiles.isEmpty) throw CoreError(tr('There is nothing on the dashboard.'));
  } else {
    final r = await Core.slow({'op': 'open_sql', 'path': notebook}) as Map<String, dynamic>;
    cells.addAll(cellsOf(r['text'] as String, w.conn));
  }
  final session = await Core.slow({'op': 'beside', 'conn': w.conn, 'temp': Directory.systemTemp.path}) as int;
  try {
    if (w.schemas.isNotEmpty) Core.chooseSchema(session, w.schema);
    Future<CellAnswer> ask(String sql) async {
      if (stopping?.call() ?? false) throw CoreError(tr('Stopped'));
      final r = await Core.slow({'op': 'cell', 'conn': session, 'sql': sql, 'target': w.target, 'hide': true});
      return CellAnswer(w, r as Map<String, dynamic>);
    }

    // With one that fails there is no report: nobody may look at it closely.
    for (final c in cells.where((c) => c.sql && c.text.text.trim().isNotEmpty)) {
      c.answer = await ask(c.text.text.trim());
    }
    for (final t in board?.tiles ?? const <BoardTile>[]) {
      t.take(await ask(t.sql));
    }
    final parts = board != null
        ? boardParts(board, statements: statements)
        : notebookParts(cells, statements: statements);
    await saveReport(await reportOf(app, w, title, parts, letter: letter), path);
  } finally {
    Core.disconnect(session);
    for (final c in cells) {
      c.dispose();
    }
  }
}

/// Whole, or as it was before.
Future<void> saveReport(Report r, String path) async {
  final bytes = await reportPdf(r), part = File('$path.part');
  await part.writeAsBytes(bytes, flush: true);
  await part.rename(path);
}

/// What a report is to have, asked before it is made.
class ReportForm extends ui.StatefulWidget {
  const ReportForm(this.title, {super.key});
  final String title;

  @override
  ui.State<ReportForm> createState() => _ReportFormState();
}

class _ReportFormState extends ui.State<ReportForm> {
  late final _title = ui.TextEditingController(text: widget.title);
  bool _statements = false, _letter = false;

  @override
  void dispose() {
    _title.dispose();
    super.dispose();
  }

  @override
  ui.Widget build(ui.BuildContext context) => ui.AlertDialog(
    scrollable: true,
    title: ui.Text(tr('Report as PDF')),
    content: ui.SizedBox(
      width: 420,
      child: ui.Column(
        mainAxisSize: ui.MainAxisSize.min,
        crossAxisAlignment: ui.CrossAxisAlignment.stretch,
        children: [
          ui.TextField(
            controller: _title,
            decoration: ui.InputDecoration(labelText: tr('Its title')),
            onChanged: (_) => setState(() {}),
          ),
          const ui.SizedBox(height: 8),
          ReportChoices(
            statements: _statements,
            letter: _letter,
            change: (s, l) => setState(() {
              _statements = s;
              _letter = l;
            }),
          ),
        ],
      ),
    ),
    actions: [
      cancelButton(context),
      MainButton(
        tr('Save…'),
        _title.text.trim().isEmpty
            ? null
            : () => ui.Navigator.pop(context, (title: _title.text.trim(), statements: _statements, letter: _letter)),
      ),
    ],
  );
}

class ReportChoices extends ui.StatelessWidget {
  const ReportChoices({required this.statements, required this.letter, required this.change, super.key});
  final bool statements, letter;
  final void Function(bool statements, bool letter) change;

  @override
  ui.Widget build(ui.BuildContext context) => ui.Column(
    crossAxisAlignment: ui.CrossAxisAlignment.stretch,
    children: [
      ui.CheckboxListTile(
        contentPadding: ui.EdgeInsets.zero,
        controlAffinity: ui.ListTileControlAffinity.leading,
        title: ui.Text(tr('With the statements')),
        value: statements,
        onChanged: (v) => change(v!, letter),
      ),
      ui.DropdownButtonFormField<bool>(
        initialValue: letter,
        isExpanded: true,
        decoration: ui.InputDecoration(labelText: tr('Paper')),
        items: const [
          ui.DropdownMenuItem(value: false, child: ui.Text('A4')),
          ui.DropdownMenuItem(value: true, child: ui.Text('Letter')),
        ],
        onChanged: (v) => change(statements, v!),
      ),
    ],
  );
}

/// Asks what it is to have and where it goes, and makes it of what is shown.
Future<void> askReport(
  ui.BuildContext context,
  AppState app,
  Workspace w,
  String title,
  List<Part> Function(bool statements) parts,
) async {
  final how = await ui.showDialog<({String title, bool statements, bool letter})>(
    context: context,
    builder: (_) => ReportForm(title),
  );
  if (how == null) return;
  final place = await getSaveLocation(
    initialDirectory: app.export.folder,
    suggestedName: '${plainName(how.title)}.pdf',
    acceptedTypeGroups: const [
      XTypeGroup(label: 'PDF', extensions: ['pdf']),
    ],
  );
  if (place == null) return;
  try {
    await saveReport(await reportOf(app, w, how.title, parts(how.statements), letter: how.letter), place.path);
    if (context.mounted) say(context, tr('Saved: {0}', [place.path]));
  } on FileSystemException catch (e) {
    if (context.mounted) fail(context, tr('Not saved: {0}', [e.osError?.message ?? e.message]));
  } on CoreError catch (e) {
    if (context.mounted) fail(context, tr('Not saved: {0}', [e.message]));
  }
}
