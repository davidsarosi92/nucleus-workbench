// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import 'core.dart';

const _keywords = {
  'select', 'from', 'where', 'group', 'by', 'order', 'having', 'limit', 'offset', 'join', 'left', //
  'right', 'inner', 'full', 'cross', 'on', 'and', 'or', 'not', 'in', 'exists', 'between', 'like', 'ilike',
  'is', 'null', 'as', 'distinct', 'union', 'all', 'case', 'when', 'then', 'else', 'end', 'asc', 'desc',
  'insert', 'into', 'values', 'update', 'set', 'delete', 'returning', 'create', 'table', 'alter', 'drop',
  'with', 'explain', 'begin', 'commit', 'rollback', 'primary', 'key', 'references', 'index', 'true', 'false',
};

/// Past this a text is shown plain: colouring it on every key would be felt.
const _colourLimit = 60000;

class SqlController extends TextEditingController {
  SqlController(this.conn, {super.text});

  /// Whose SQL it is.
  final int conn;

  String? _of;
  List<int> _tokens = const [];

  @override
  TextSpan buildTextSpan({required BuildContext context, TextStyle? style, required bool withComposing}) {
    if (text.length > _colourLimit) return TextSpan(text: text, style: style);
    if (_of != text) {
      _of = text;
      _tokens = Core.tokens(conn, text);
    }
    final dark = Theme.of(context).brightness == Brightness.dark;
    Color pick(int light, int night) => Color(dark ? night : light);
    final spans = <TextSpan>[];
    var at = 0;
    for (var i = 0; i < _tokens.length; i += 3) {
      final from = _tokens[i + 1], to = _tokens[i + 2];
      final word = text.substring(from, to);
      final color = switch (_tokens[i]) {
        0 when _keywords.contains(word.toLowerCase()) => pick(0xFF0550AE, 0xFF79C0FF),
        2 => pick(0xFF0A6E31, 0xFF7EE787),
        3 => pick(0xFF9A4B00, 0xFFFFA657),
        4 => pick(0xFF6E7781, 0xFF8B949E),
        5 => pick(0xFF8250DF, 0xFFD2A8FF),
        _ => null,
      };
      if (color == null) continue;
      if (from > at) spans.add(TextSpan(text: text.substring(at, from)));
      spans.add(
        TextSpan(
          text: word,
          style: TextStyle(color: color),
        ),
      );
      at = to;
    }
    if (at < text.length) spans.add(TextSpan(text: text.substring(at)));
    return TextSpan(style: style, children: spans);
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
  const SqlEditor({super.key, required this.controller, required this.conn, required this.onRun, this.touch = false});

  final SqlController controller;
  final int? conn;
  final VoidCallback onRun;
  final bool touch;

  @override
  State<SqlEditor> createState() => _SqlEditorState();
}

class _SqlEditorState extends State<SqlEditor> {
  late final _focus = FocusNode(onKeyEvent: _key);
  final _list = ScrollController();
  List<CompletionItem> _items = const [];
  int _from = 0;
  int _at = 0;
  String _last = '';

  @override
  void initState() {
    super.initState();
    _last = widget.controller.text;
    widget.controller.addListener(_changed);
  }

  @override
  void dispose() {
    widget.controller.removeListener(_changed);
    _focus.dispose();
    _list.dispose();
    super.dispose();
  }

  void _changed() {
    final typed = widget.controller.text != _last;
    _last = widget.controller.text;
    if (typed) {
      _suggest(asked: widget.touch);
    } else if (_items.isNotEmpty && !widget.touch) {
      setState(() => _items = const []); // the caret went elsewhere
    }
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

  Widget _suggestions(ColorScheme c) => Material(
    color: c.surfaceContainerHigh,
    child: SizedBox(
      height: (_items.length * 28.0).clamp(28.0, 168.0),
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
    return Column(
      children: [
        Expanded(
          child: TextField(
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
              fontFamily: 'Menlo',
              fontFamilyFallback: const ['monospace', 'Consolas'],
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
        if (widget.touch) _chips(c) else if (_items.isNotEmpty) _suggestions(c),
      ],
    );
  }
}
