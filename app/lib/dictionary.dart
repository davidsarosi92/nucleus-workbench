// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

/// What the tables and columns mean, and which are about people: for the
/// people who use the database, and for the agents.
library;

import 'dart:async';

import 'package:material_ui/material_ui.dart';

import 'agents.dart';
import 'core.dart';
import 'model.dart';
import 'ui.dart';
import 'words.dart';

class DictionaryPage extends StatefulWidget {
  const DictionaryPage(this.w, {super.key, this.table});
  final Workspace w;

  /// Shown first, open.
  final DbTable? table;

  static Future<void> show(BuildContext context, Workspace w, {DbTable? table}) =>
      Navigator.of(context).push(MaterialPageRoute<void>(builder: (_) => DictionaryPage(w, table: table)));

  @override
  State<DictionaryPage> createState() => _DictionaryPageState();
}

class _DictionaryPageState extends State<DictionaryPage> {
  late final _search = TextEditingController(text: widget.table?.name ?? '');
  late final _open = <String>{?widget.table?.sql};
  Workspace get w => widget.w;

  @override
  void dispose() {
    _search.dispose();
    super.dispose();
  }

  Future<void> _note(DbTable t, String column, {String? text, bool? private, bool byName = false}) async {
    final had = w.notes.where((n) => n.of(t, column, w.schema)).firstOrNull;
    try {
      await w.note(
        Note(
          schema: had?.schema ?? (t.schema.isEmpty ? w.schema : t.schema),
          table: t.name,
          column: column,
          text: text ?? had?.text ?? '',
          private: byName ? null : private ?? had?.private,
        ),
      );
    } on CoreError catch (e) {
      if (mounted) fail(context, e.message);
    }
  }

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: w,
    builder: (context, _) {
      final c = Theme.of(context).colorScheme, wide = MediaQuery.sizeOf(context).width >= 700;
      final words = _search.text.toLowerCase().split(' ').where((x) => x.isNotEmpty).toList();
      bool has(DbTable t) {
        final all = [
          t.sql,
          w.noteOf(t) ?? '',
          for (final x in t.columns) '${x.name} ${w.noteOf(t, x.name) ?? ''}',
        ].join(' ').toLowerCase();
        return words.every(all.contains);
      }

      final found = w.tables.where(has).toList();
      Widget table(DbTable t) {
        final open = _open.contains(t.sql), private = w.private[t.sql] ?? const <String>{};
        return Column(
          key: ValueKey(t.sql),
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            InkWell(
              onTap: () => setState(() => open ? _open.remove(t.sql) : _open.add(t.sql)),
              child: Padding(
                padding: const EdgeInsets.symmetric(vertical: 10),
                child: Row(
                  children: [
                    Icon(open ? Icons.expand_more : Icons.chevron_right, size: 20, color: c.outline),
                    const SizedBox(width: 6),
                    Expanded(
                      child: Text(
                        t.sql,
                        style: Theme.of(context).textTheme.titleSmall,
                        overflow: TextOverflow.ellipsis,
                      ),
                    ),
                    if (private.isNotEmpty) ...[
                      Icon(Icons.visibility_off_outlined, size: 16, color: c.outline),
                      const SizedBox(width: 4),
                      Text('${private.length}', style: TextStyle(fontSize: 12, color: c.outline)),
                    ],
                  ],
                ),
              ),
            ),
            Padding(
              padding: const EdgeInsets.only(left: 26, bottom: 8),
              child: _Meaning(
                w.noteOf(t) ?? '',
                tr('What {0} is', [t.name]),
                (s) => _note(t, '', text: s),
                key: ValueKey('${t.sql} note'),
              ),
            ),
            if (open)
              for (final x in t.columns)
                Padding(
                  padding: const EdgeInsets.only(left: 26, bottom: 8),
                  child: _column(t, x, private.contains(x.name), wide),
                ),
            const Divider(height: 1),
          ],
        );
      }

      return Scaffold(
        appBar: AppBar(title: Text(tr('What the data means'))),
        body: SafeArea(
          child: Align(
            alignment: Alignment.topCenter,
            child: ConstrainedBox(
              constraints: const BoxConstraints(maxWidth: 900),
              child: ListView.builder(
                padding: const EdgeInsets.fromLTRB(20, 12, 20, 32),
                itemCount: found.isEmpty ? 2 : found.length + 1,
                itemBuilder: (context, i) => i > 0
                    ? found.isEmpty
                          ? Padding(padding: const EdgeInsets.only(top: 40), child: Nothing(tr('No table is found.')))
                          : table(found[i - 1])
                    : Column(
                        crossAxisAlignment: CrossAxisAlignment.stretch,
                        children: [
                          Hint(
                            hasAgents
                                ? tr(
                                    'AI agents are told what you write here, and do not get to see the columns about people: they are recognised by their names, and you have the last word. It is kept on this computer, not in the database.',
                                  )
                                : tr(
                                    'What you write here is kept on this device, not in the database. Columns about people are recognised by their names, and you have the last word.',
                                  ),
                          ),
                          Padding(
                            padding: const EdgeInsets.symmetric(vertical: 12),
                            child: TextField(
                              controller: _search,
                              decoration: InputDecoration(
                                labelText: tr('Search'),
                                prefixIcon: const Icon(Icons.search, size: 20),
                                isDense: true,
                              ),
                              onChanged: (_) => setState(() {}),
                            ),
                          ),
                        ],
                      ),
              ),
            ),
          ),
        ),
      );
    },
  );

  Widget _column(DbTable t, ({String name, String type, bool key}) x, bool private, bool wide) {
    final c = Theme.of(context).colorScheme;
    final said = w.notes.where((n) => n.of(t, x.name, w.schema)).firstOrNull?.private;
    final name = Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Text(x.name, overflow: TextOverflow.ellipsis),
        Text(
          x.type,
          overflow: TextOverflow.ellipsis,
          style: TextStyle(fontSize: 11, color: c.outline),
        ),
      ],
    );
    final chip = Tooltip(
      message: said == null
          ? tr('As its name says. A click sets it.')
          : tr('You said so. A long press leaves it to its name again.'),
      child: GestureDetector(
        onLongPress: said == null ? null : () => _note(t, x.name, byName: true),
        child: FilterChip(
          label: Text(tr('About people')),
          visualDensity: VisualDensity.compact,
          selected: private,
          onSelected: (v) => _note(t, x.name, private: v),
        ),
      ),
    );
    final text = _Meaning(
      w.noteOf(t, x.name) ?? '',
      tr('What {0} is', [x.name]),
      (s) => _note(t, x.name, text: s),
      key: ValueKey('${t.sql} ${x.name} note'),
    );
    return wide
        ? Row(
            children: [
              SizedBox(width: 180, child: name),
              const SizedBox(width: 12),
              Expanded(child: text),
              const SizedBox(width: 12),
              chip,
            ],
          )
        : Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              Row(
                children: [
                  Expanded(child: name),
                  chip,
                ],
              ),
              const SizedBox(height: 4),
              text,
            ],
          );
  }
}

/// A text that is kept as the field is left.
class _Meaning extends StatefulWidget {
  const _Meaning(this.text, this.hint, this.onKept, {super.key});
  final String text;
  final String hint;
  final Future<void> Function(String) onKept;

  @override
  State<_Meaning> createState() => _MeaningState();
}

class _MeaningState extends State<_Meaning> {
  late final _field = TextEditingController(text: widget.text);
  late final _focus = FocusNode()..addListener(_left);
  late String _kept = widget.text;

  void _left() {
    if (_focus.hasFocus) return;
    _keep();
  }

  void _keep() {
    final now = _field.text.trim();
    if (now == _kept) return;
    _kept = now;
    unawaited(widget.onKept(now));
  }

  @override
  void didUpdateWidget(_Meaning old) {
    super.didUpdateWidget(old);
    if (widget.text != _kept && !_focus.hasFocus) _field.text = _kept = widget.text;
  }

  @override
  void dispose() {
    // The page may be left with the cursor still in it.
    _keep();
    _focus.dispose();
    _field.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => TextField(
    controller: _field,
    focusNode: _focus,
    maxLines: null,
    textInputAction: TextInputAction.done,
    style: const TextStyle(fontSize: 13),
    decoration: InputDecoration(hintText: widget.hint, isDense: true),
    onSubmitted: (_) => _keep(),
  );
}
