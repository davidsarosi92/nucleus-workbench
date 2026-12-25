// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

import 'dart:math' as math;

import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import 'core.dart';
import 'words.dart';
import 'ui.dart';

/// What a script's words are, as the core numbers them.
enum _Class {
  plain,
  keyword,
  change,
  logic,
  constant,
  type,
  function,
  table,
  column,
  text,
  number,
  comment,
  parameter,
  symbol,
  unpaired;

  /// By day and by night; each is read well on its ground.
  TextStyle? style(bool dark) {
    TextStyle of(int light, int night, {FontWeight? weight, FontStyle? slant}) =>
        TextStyle(color: Color(dark ? night : light), fontWeight: weight, fontStyle: slant);
    return switch (this) {
      plain => null,
      keyword => of(0xFF0550AE, 0xFF79C0FF, weight: FontWeight.w600),
      change => of(0xFFCF222E, 0xFFFF7B72, weight: FontWeight.w600),
      logic => of(0xFF0550AE, 0xFF79C0FF),
      constant || number => of(0xFFB23C00, 0xFFFFA657),
      type => of(0xFF5A6B00, 0xFFC3D36B),
      function => of(0xFF7A3FD1, 0xFFD2A8FF),
      table => of(0xFF00716A, 0xFF4FD6C4, weight: FontWeight.w600),
      column => of(0xFF7A5200, 0xFFE6C88C),
      text => of(0xFF0A6E31, 0xFF7EE787),
      comment => of(0xFF626C76, 0xFF8B949E, slant: FontStyle.italic),
      parameter => of(0xFFBF3989, 0xFFFF9BCE, weight: FontWeight.w600),
      symbol => of(0xFF57606A, 0xFFA9B4C0),
      unpaired => of(
        0xFFCF222E,
        0xFFFF7B72,
        weight: FontWeight.w600,
      ).copyWith(decoration: TextDecoration.underline, decorationStyle: TextDecorationStyle.wavy),
    };
  }
}

/// Past this a text is shown plain: colouring it on every key would be felt.
const _colourLimit = 60000;

/// [sql] with its texts and numbers left out: what it does, not to whom.
String withoutValues(int? conn, String sql) {
  final t = Core.tokens(conn, sql), out = StringBuffer();
  var at = 0;
  for (var i = 0; i < t.length; i += 3) {
    final c = _Class.values[t[i]];
    if (c != _Class.text && c != _Class.number && c != _Class.comment) continue;
    out
      ..write(sql.substring(at, t[i + 1]))
      ..write(switch (c) {
        _Class.text => "'…'",
        _Class.number => '0',
        _ => ' ',
      });
    at = t[i + 2];
  }
  return '$out${sql.substring(at)}';
}

class SqlController extends TextEditingController {
  SqlController(this.conn, {super.text});

  /// Whose SQL it is; null: of none that is open.
  final int? conn;

  String? _of;
  List<int> _tokens = const [];

  /// The tables are others: what is one is coloured anew.
  void learned() {
    _of = null;
    notifyListeners();
  }

  /// The bracket at the caret and the one it goes with, by where they are.
  (int, int)? _pair() {
    if (!selection.isValid || !selection.isCollapsed) return null;
    final caret = selection.extentOffset;
    int? at;
    // The one before the caret first, as it was typed last.
    for (var i = 0; i < _tokens.length && _tokens[i + 1] <= caret; i += 3) {
      if (_tokens[i] != _Class.symbol.index || !'()'.contains(text[_tokens[i + 1]])) continue;
      if (_tokens[i + 2] == caret || at == null && _tokens[i + 1] == caret) at = i;
    }
    if (at == null) return null;
    final step = text[_tokens[at + 1]] == '(' ? 3 : -3;
    var depth = 0;
    for (var i = at; i >= 0 && i < _tokens.length; i += step) {
      if (_tokens[i] != _Class.symbol.index) continue;
      final c = text[_tokens[i + 1]];
      if (c == '(') depth++;
      if (c == ')') depth--;
      if (depth == 0) return (_tokens[at + 1], _tokens[i + 1]);
    }
    return null;
  }

  @override
  TextSpan buildTextSpan({required BuildContext context, TextStyle? style, required bool withComposing}) {
    if (text.length > _colourLimit) return TextSpan(text: text, style: style);
    if (_of != text) {
      _of = text;
      _tokens = Core.tokens(conn, text);
    }
    final dark = Theme.of(context).brightness == Brightness.dark;
    Color pick(int light, int night) => Color(dark ? night : light);
    final styles = [for (final c in _Class.values) c.style(dark)];
    final pair = _pair();
    final spans = <TextSpan>[];
    final marks = found;
    var mark = 0;
    // What is found has a ground of its own, across the colours.
    void add(int from, int to, TextStyle? style) {
      while (from < to) {
        while (mark < marks.length && marks[mark].end <= from) {
          mark++;
        }
        final m = mark < marks.length ? marks[mark] : null;
        final inside = m != null && m.start <= from;
        final end = m == null ? to : (inside ? m.end : m.start).clamp(from, to);
        final ground = TextStyle(backgroundColor: pick(0x66FFD33D, 0x66BB8009));
        spans.add(TextSpan(text: text.substring(from, end), style: inside ? style?.merge(ground) ?? ground : style));
        from = end;
      }
    }

    var at = 0;
    for (var i = 0; i < _tokens.length; i += 3) {
      final from = _tokens[i + 1], to = _tokens[i + 2];
      var style = styles[_tokens[i]];
      if (style == null) continue;
      if (pair != null && (from == pair.$1 || from == pair.$2)) {
        style = style.copyWith(
          color: pick(0xFF0550AE, 0xFFFFFFFF),
          fontWeight: FontWeight.w700,
          backgroundColor: pick(0x330969DA, 0x66388BFD),
        );
      }
      add(at, from, null);
      add(from, to, style);
      at = to;
    }
    add(at, text.length, null);
    return TextSpan(style: style, children: spans);
  }

  /// Lays out what is selected, or all of it.
  void layOut() {
    final s = selection;
    if (s.isValid && !s.isCollapsed) {
      final now = Core.format(conn!, s.textInside(text));
      value = TextEditingValue(
        text: s.textBefore(text) + now + s.textAfter(text),
        selection: TextSelection(baseOffset: s.start, extentOffset: s.start + now.length),
      );
      return;
    }
    final now = Core.format(conn!, text);
    if (now == text) return;
    value = TextEditingValue(
      text: now,
      selection: TextSelection.collapsed(offset: (s.isValid ? s.extentOffset : 0).clamp(0, now.length)),
    );
  }

  /// What is looked for; null: nothing is, and there is no bar for it.
  String? needle;
  bool exact = false;
  (String, String, bool)? _foundOf;
  List<TextRange> _found = const [];

  List<TextRange> get found {
    final n = needle;
    if (n == null || n.isEmpty) return const [];
    if (_foundOf != (text, n, exact)) {
      _foundOf = (text, n, exact);
      _found = [
        for (final m in RegExp(RegExp.escape(n), caseSensitive: exact).allMatches(text))
          TextRange(start: m.start, end: m.end),
      ];
    }
    return _found;
  }

  /// Which of [found] is selected; -1: none.
  int get foundAt =>
      selection.isValid ? found.indexWhere((m) => m.start == selection.start && m.end == selection.end) : -1;

  /// Begins to look for what is selected.
  void open() {
    final s = selection.isValid ? selection.textInside(text) : '';
    needle = s.isNotEmpty && !s.contains('\n') ? s : needle ?? '';
    notifyListeners();
  }

  void look(String? s, {bool? exact}) {
    needle = s;
    this.exact = exact ?? this.exact;
    notifyListeners();
  }

  /// Selects the next one, or the one before; around at the ends.
  void step({bool back = false}) {
    final all = found;
    if (all.isEmpty) return;
    final s = selection.isValid ? selection : const TextSelection.collapsed(offset: 0);
    final m = back
        ? all.lastWhere((m) => m.end <= s.start, orElse: () => all.last)
        : all.firstWhere((m) => m.start >= s.end, orElse: () => all.first);
    selection = TextSelection(baseOffset: m.start, extentOffset: m.end);
  }

  /// Puts [by] in place of the one selected, and goes to the next.
  void replace(String by) {
    if (foundAt >= 0) {
      final s = selection;
      value = TextEditingValue(
        text: text.replaceRange(s.start, s.end, by),
        selection: TextSelection.collapsed(offset: s.start + by.length),
      );
    }
    step();
  }

  int replaceAll(String by) {
    final all = found;
    if (all.isEmpty) return 0;
    final out = StringBuffer();
    var at = 0;
    for (final m in all) {
      out
        ..write(text.substring(at, m.start))
        ..write(by);
      at = m.end;
    }
    out.write(text.substring(at));
    value = TextEditingValue(text: '$out', selection: const TextSelection.collapsed(offset: 0));
    return all.length;
  }

  /// Puts [insert] in place of what stands from [from] to the caret.
  void put(int from, String insert) {
    final caret = selection.isValid ? selection.extentOffset : text.length;
    value = TextEditingValue(
      text: text.replaceRange(from, caret, insert),
      selection: TextSelection.collapsed(offset: from + insert.length),
    );
  }
}

/// The SQL editor with its suggestions: a list under the text for a
/// keyboard, a row of chips above the soft keyboard for a thumb.
class SqlEditor extends StatefulWidget {
  const SqlEditor({
    super.key,
    required this.controller,
    required this.conn,
    required this.onRun,
    this.run,
    this.touch = false,
  });

  final SqlController controller;
  final int? conn;
  final VoidCallback onRun;

  /// The last thing run: another one puts the suggestions away.
  final int? run;
  final bool touch;

  @override
  State<SqlEditor> createState() => _SqlEditorState();
}

class _SqlEditorState extends State<SqlEditor> {
  late final _focus = FocusNode(onKeyEvent: _key);
  final _list = ScrollController();
  final _text = GlobalKey();
  List<CompletionItem> _items = const [];
  int _from = 0;
  int _at = 0;
  String _last = '';
  late String? _needle = widget.controller.needle;

  @override
  void initState() {
    super.initState();
    _last = widget.controller.text;
    widget.controller.addListener(_changed);
  }

  @override
  void didUpdateWidget(SqlEditor old) {
    super.didUpdateWidget(old);
    if (old.run != widget.run && !widget.touch) _items = const [];
  }

  @override
  void dispose() {
    widget.controller.removeListener(_changed);
    _focus.dispose();
    _list.dispose();
    super.dispose();
  }

  void _changed() {
    final c = widget.controller;
    if (c.needle != _needle) {
      setState(() => _needle = c.needle);
      if (_needle == null) _focus.requestFocus();
    }
    final typed = c.text != _last;
    _last = widget.controller.text;
    if (typed && _focus.hasFocus) {
      _suggest(asked: widget.touch);
    } else if (_items.isNotEmpty && !widget.touch) {
      setState(() => _items = const []); // the caret went elsewhere
    }
  }

  /// Brings the selection into sight.
  void _show() {
    void visit(Element e) {
      if (e is StatefulElement && e.state is EditableTextState) {
        (e.state as EditableTextState).bringIntoView(widget.controller.selection.extent);
      } else {
        e.visitChildren(visit);
      }
    }

    _text.currentContext?.visitChildElements(visit);
  }

  void _suggest({bool asked = false}) {
    final c = widget.controller, conn = widget.conn;
    var items = const <CompletionItem>[];
    if (conn != null && c.selection.isValid && c.selection.isCollapsed) {
      final caret = c.selection.extentOffset;
      final a = Core.complete(conn, c.text, caret);
      final before = c.text.substring(0, caret).trimRight();
      // Unasked only where it helps: a word begun, a dot, a place for a table.
      final place = RegExp(r'(\.|\b(from|join|on|update|into))$', caseSensitive: false).hasMatch(before);
      if (asked || a.from < caret || place) items = a.items;
      _from = a.from;
    }
    setState(() {
      _items = items;
      _at = 0;
    });
  }

  void _take(CompletionItem i) {
    widget.controller.put(_from, i.insert);
    if (!widget.touch) setState(() => _items = const []);
    _focus.requestFocus();
  }

  KeyEventResult _key(FocusNode _, KeyEvent e) {
    if (e is KeyUpEvent) return KeyEventResult.ignored;
    final k = e.logicalKey;
    final keys = HardwareKeyboard.instance;
    if (k == LogicalKeyboardKey.enter && (keys.isMetaPressed || keys.isControlPressed)) {
      widget.onRun();
      return KeyEventResult.handled;
    }
    if (k == LogicalKeyboardKey.space && keys.isControlPressed) {
      _suggest(asked: true);
      return KeyEventResult.handled;
    }
    if (k == LogicalKeyboardKey.keyF && (keys.isMetaPressed || keys.isControlPressed) && !keys.isShiftPressed) {
      widget.controller.open();
      return KeyEventResult.handled;
    }
    if (k == LogicalKeyboardKey.escape && _items.isEmpty && widget.controller.needle != null) {
      widget.controller.look(null);
      return KeyEventResult.handled;
    }
    if (_items.isEmpty || widget.touch) return KeyEventResult.ignored;
    if (k == LogicalKeyboardKey.escape) {
      setState(() => _items = const []);
    } else if (k == LogicalKeyboardKey.arrowDown || k == LogicalKeyboardKey.arrowUp) {
      setState(() => _at = (_at + (k == LogicalKeyboardKey.arrowDown ? 1 : -1)) % _items.length);
      if (_list.hasClients) {
        final top = _at * 28.0, p = _list.position;
        if (top < p.pixels) _list.jumpTo(top);
        if (top + 28 > p.pixels + p.viewportDimension) _list.jumpTo(top + 28 - p.viewportDimension);
      }
    } else if (k == LogicalKeyboardKey.tab || k == LogicalKeyboardKey.enter) {
      _take(_items[_at]);
    } else {
      return KeyEventResult.ignored;
    }
    return KeyEventResult.handled;
  }

  static IconData _icon(String kind) => switch (kind) {
    'join' => Icons.link,
    'column' => Icons.view_column_outlined,
    'table' => Icons.table_chart_outlined,
    _ => Icons.code,
  };

  Widget _suggestions(ColorScheme c, double most) => Material(
    color: c.surfaceContainerHigh,
    child: SizedBox(
      height: math.min(most, (_items.length * 28.0).clamp(28.0, 168.0)),
      child: ListView.builder(
        controller: _list,
        itemExtent: 28,
        itemCount: _items.length,
        itemBuilder: (_, i) => InkWell(
          onTap: () => _take(_items[i]),
          child: Container(
            color: i == _at ? c.primaryContainer : null,
            padding: const EdgeInsets.symmetric(horizontal: 12),
            child: Row(
              children: [
                Icon(_icon(_items[i].kind), size: 14, color: c.outline),
                const SizedBox(width: 8),
                Expanded(child: Text(_items[i].label, overflow: TextOverflow.ellipsis)),
                Text(_items[i].detail, style: TextStyle(color: c.outline, fontSize: 11)),
              ],
            ),
          ),
        ),
      ),
    ),
  );

  Widget _chips(ColorScheme c) => SizedBox(
    height: 48,
    child: ListView(
      scrollDirection: Axis.horizontal,
      padding: const EdgeInsets.symmetric(horizontal: 8),
      children: [
        for (final i in _items.take(12))
          Padding(
            padding: const EdgeInsets.only(right: 6),
            child: ActionChip(avatar: Icon(_icon(i.kind), size: 16), label: Text(i.label), onPressed: () => _take(i)),
          ),
        for (final s in const ['(', ')', "'", ',', '=', '*', ';'])
          TextButton(
            style: TextButton.styleFrom(minimumSize: const Size(44, 44)),
            onPressed: () {
              final sel = widget.controller.selection;
              widget.controller.put(sel.isValid ? sel.extentOffset : widget.controller.text.length, s);
            },
            child: Text(s, style: const TextStyle(fontSize: 18)),
          ),
      ],
    ),
  );

  @override
  Widget build(BuildContext context) {
    final c = Theme.of(context).colorScheme;
    // What stands around the text never takes its last place.
    return LayoutBuilder(
      builder: (_, box) => Column(
        children: [
          if (_needle != null)
            ConstrainedBox(
              constraints: BoxConstraints(maxHeight: math.max(0, box.maxHeight - (widget.touch ? 48 : 0)) * 0.65),
              child: SingleChildScrollView(
                child: FindBar(widget.controller, onStep: _show, touch: widget.touch),
              ),
            ),
          Expanded(
            child: TextField(
              key: _text,
              controller: widget.controller,
              focusNode: _focus,
              expands: true,
              maxLines: null,
              autocorrect: false,
              enableSuggestions: false,
              smartDashesType: SmartDashesType.disabled,
              smartQuotesType: SmartQuotesType.disabled,
              keyboardType: TextInputType.multiline,
              textAlignVertical: TextAlignVertical.top,
              style: TextStyle(
                fontFamily: codeFont,
                fontFamilyFallback: codeFonts,
                fontSize: widget.touch ? 16 : 13,
                height: 1.45,
              ),
              decoration: const InputDecoration(
                hintText: 'SELECT …',
                border: InputBorder.none,
                contentPadding: EdgeInsets.all(12),
              ),
            ),
          ),
          if (widget.touch) _chips(c) else if (_items.isNotEmpty) _suggestions(c, box.maxHeight * 0.3),
        ],
      ),
    );
  }
}

/// Finds and replaces in the editor's text.
class FindBar extends StatefulWidget {
  const FindBar(this.controller, {super.key, required this.onStep, this.touch = false});
  final SqlController controller;

  /// Another one was selected.
  final VoidCallback onStep;
  final bool touch;

  @override
  State<FindBar> createState() => _FindBarState();
}

class _FindBarState extends State<FindBar> {
  late final _what = TextEditingController(text: c.needle);
  final _by = TextEditingController();
  late final _focus = FocusNode();

  SqlController get c => widget.controller;

  @override
  void initState() {
    super.initState();
    c.addListener(_changed);
    _focus.requestFocus();
    _what.selection = TextSelection(baseOffset: 0, extentOffset: _what.text.length);
  }

  @override
  void dispose() {
    c.removeListener(_changed);
    _what.dispose();
    _by.dispose();
    _focus.dispose();
    super.dispose();
  }

  void _changed() {
    final n = c.needle;
    if (n != null && n != _what.text) {
      _what.value = TextEditingValue(
        text: n,
        selection: TextSelection(baseOffset: 0, extentOffset: n.length),
      );
      _focus.requestFocus();
    }
    setState(() {});
  }

  void _step({bool back = false}) {
    c.step(back: back);
    WidgetsBinding.instance.addPostFrameCallback((_) => widget.onStep());
  }

  Widget _field(TextEditingController e, String hint, {FocusNode? focus, ValueChanged<String>? typed}) => TextField(
    controller: e,
    focusNode: focus,
    autocorrect: false,
    enableSuggestions: false,
    textInputAction: TextInputAction.search,
    style: TextStyle(fontSize: widget.touch ? 16 : 13),
    decoration: InputDecoration(hintText: hint, contentPadding: const EdgeInsets.symmetric(horizontal: 8, vertical: 8)),
    onChanged: typed,
    // Submitting must not take the caret away.
    onEditingComplete: () {},
    onSubmitted: (_) => _step(back: HardwareKeyboard.instance.isShiftPressed),
  );

  @override
  Widget build(BuildContext context) {
    final all = c.found, at = c.foundAt;
    final outline = Theme.of(context).colorScheme.outline;
    final find = Row(
      children: [
        Expanded(
          child: _field(_what, tr('Find'), focus: _focus, typed: c.look),
        ),
        Padding(
          padding: const EdgeInsets.symmetric(horizontal: 6),
          child: Text(
            (c.needle ?? '').isEmpty
                ? ''
                : all.isEmpty
                ? tr('None')
                : at < 0
                ? '${all.length}'
                : tr('{0} of {1}', [at + 1, all.length]),
            style: TextStyle(fontSize: 12, color: outline),
          ),
        ),
        IconButton(
          tooltip: tr('Capital letters count'),
          isSelected: c.exact,
          icon: Text(tr('Aa'), style: TextStyle(fontSize: 13, color: outline)),
          selectedIcon: Text(tr('Aa'), style: TextStyle(fontSize: 13, fontWeight: FontWeight.bold)),
          onPressed: () => c.look(c.needle, exact: !c.exact),
        ),
        IconButton(
          tooltip: tr('The one before'),
          icon: const Icon(Icons.keyboard_arrow_up, size: 18),
          onPressed: all.isEmpty ? null : () => _step(back: true),
        ),
        IconButton(
          tooltip: tr('The next one'),
          icon: const Icon(Icons.keyboard_arrow_down, size: 18),
          onPressed: all.isEmpty ? null : _step,
        ),
        IconButton(tooltip: tr('Close'), icon: const Icon(Icons.close, size: 18), onPressed: () => c.look(null)),
      ],
    );
    final replace = Row(
      children: [
        Expanded(child: _field(_by, tr('Replace with'))),
        TextButton(
          onPressed: all.isEmpty
              ? null
              : () {
                  c.replace(_by.text);
                  WidgetsBinding.instance.addPostFrameCallback((_) => widget.onStep());
                },
          child: Text(tr('Replace')),
        ),
        TextButton(onPressed: all.isEmpty ? null : () => c.replaceAll(_by.text), child: Text(tr('All'))),
      ],
    );
    return CallbackShortcuts(
      bindings: {const SingleActivator(LogicalKeyboardKey.escape): () => c.look(null)},
      child: Padding(
        padding: const EdgeInsets.fromLTRB(8, 4, 4, 4),
        child: LayoutBuilder(
          builder: (_, box) => box.maxWidth > 760
              ? Row(
                  children: [
                    Expanded(flex: 3, child: find),
                    const SizedBox(width: 12),
                    Expanded(flex: 2, child: replace),
                  ],
                )
              : Column(mainAxisSize: MainAxisSize.min, children: [find, const SizedBox(height: 4), replace]),
        ),
      ),
    );
  }
}
