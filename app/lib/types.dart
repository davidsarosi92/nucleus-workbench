// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

/// The types a column can have: chosen from what the database tells, and
/// told of when it has no such type.
library;

import 'package:material_ui/material_ui.dart';

import 'core.dart';
import 'model.dart';
import 'words.dart';

typedef TypeOption = ({String name, String? own});

class KnownTypes extends ChangeNotifier {
  KnownTypes(this._usual);

  /// Offered first, with a length where one is usual.
  final List<String> _usual;

  /// As the core tells them; empty until the database has: then nothing is
  /// said to be wrong.
  List<Map<String, dynamic>> _all = [];
  final _judged = <String, bool>{};
  bool _gone = false;

  Future<void> load(Workspace w) async {
    try {
      final all = await Core.slow({'op': 'types', 'conn': w.conn, 'schema': w.schema}) as List;
      if (_gone) return;
      _all = all.cast();
      _judged.clear();
      notifyListeners();
    } on CoreError {
      // The usual ones are offered all the same.
    }
  }

  bool knows(String typed) =>
      _all.isEmpty ||
      (_judged[typed] ??= (Core.ask({
        'op': 'no_types',
        'types': _all,
        'typed': [typed],
      }) as List).isEmpty);

  /// Why [typed] cannot be, or null.
  String? wrong(String typed) => typed.trim().isEmpty
      ? tr('A type is needed.')
      : knows(typed)
      ? null
      : tr('The database has no type {0}.', [typed.trim()]);

  /// Those [typed] may be the beginning or a part of; all if it is one.
  List<TypeOption> like(String typed) {
    final word = typed.trim().toLowerCase();
    final own = [
      for (final t in _all.where((t) => t['own'] != null)) (name: t['name'] as String, own: t['own'] as String?),
    ];
    String bare(String t) => t.split('(').first.toLowerCase();
    final said = _usual.map(bare).toSet();
    final rest = [
      for (final t in _all)
        if (t['own'] == null && !said.contains((t['name'] as String).toLowerCase()))
          (name: t['name'] as String, own: null),
    ];
    final all = [for (final t in _usual) (name: t, own: null), ...own, ...rest];
    if (word.isEmpty || all.any((t) => t.name.toLowerCase() == word)) return all;
    // By another name of it, too: int4.
    final also = {
      for (final t in _all)
        if ((t['also'] as List).any((a) => (a as String).toLowerCase().startsWith(word))) t['name'],
    };
    bool begins(TypeOption t) => t.name.toLowerCase().startsWith(word);
    final some = all.where((t) => t.name.toLowerCase().contains(word) || also.contains(bare(t.name))).toList();
    return [...some.where(begins), ...some.where((t) => !begins(t))];
  }

  @override
  void dispose() {
    _gone = true;
    super.dispose();
  }
}

/// The types offered under the field one is typed into.
class TypeList extends StatefulWidget {
  const TypeList(this.options, {required this.onChosen, this.picked = -1, super.key});
  final List<TypeOption> options;
  final void Function(String) onChosen;

  /// The one the arrow keys are at.
  final int picked;

  static const line = 40.0;
  static double heightOf(int n) => n.clamp(0, 5) * line;

  @override
  State<TypeList> createState() => _TypeListState();
}

class _TypeListState extends State<TypeList> {
  final _scroll = ScrollController();

  @override
  void didUpdateWidget(TypeList old) {
    super.didUpdateWidget(old);
    if (widget.picked < 0 || widget.picked == old.picked || !_scroll.hasClients) return;
    final at = widget.picked * TypeList.line, seen = _scroll.position;
    if (at < seen.pixels) _scroll.jumpTo(at);
    if (at + TypeList.line > seen.pixels + seen.viewportDimension) {
      _scroll.jumpTo(at + TypeList.line - seen.viewportDimension);
    }
  }

  @override
  void dispose() {
    _scroll.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final c = Theme.of(context).colorScheme;
    // A press here leaves the keyboard with the field.
    return TextFieldTapRegion(
      child: SizedBox(
        height: TypeList.heightOf(widget.options.length),
        child: Scrollbar(
          controller: _scroll,
          thumbVisibility: widget.options.length > 5,
          child: ListView.builder(
            controller: _scroll,
            padding: EdgeInsets.zero,
            itemExtent: TypeList.line,
            itemCount: widget.options.length,
            itemBuilder: (context, i) {
              final (:name, :own) = widget.options[i];
              return InkWell(
                canRequestFocus: false,
                onTap: () => widget.onChosen(name),
                child: Container(
                  color: i == widget.picked ? c.secondaryContainer : null,
                  padding: const EdgeInsets.symmetric(horizontal: 12),
                  alignment: Alignment.centerLeft,
                  child: Text.rich(
                    TextSpan(
                      text: name,
                      children: [
                        if (own != null)
                          TextSpan(
                            text: '   $own',
                            style: TextStyle(color: c.onSurfaceVariant, fontSize: 12),
                          ),
                      ],
                    ),
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: const TextStyle(fontSize: 14),
                  ),
                ),
              );
            },
          ),
        ),
      ),
    );
  }
}
