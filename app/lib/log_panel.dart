// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

import 'package:material_ui/material_ui.dart';

import 'costs.dart';
import 'model.dart';
import 'status_bar.dart';
import 'words.dart';
import 'ui.dart';

/// What ran, where, how long it took and how it ended; a tap puts a
/// statement back into the editor.
class LogPanel extends StatefulWidget {
  const LogPanel(this.app, {super.key, required this.touch, required this.onUse});
  final AppState app;
  final bool touch;
  final void Function(String sql) onUse;

  @override
  State<LogPanel> createState() => _LogPanelState();
}

class _LogPanelState extends State<LogPanel> {
  final _search = TextEditingController();
  bool _errors = false;
  bool _here = false;

  @override
  void dispose() {
    _search.dispose();
    super.dispose();
  }

  static String _time(DateTime t) {
    String two(int n) => '$n'.padLeft(2, '0');
    final now = DateTime.now();
    final day = t.year == now.year && t.month == now.month && t.day == now.day
        ? ''
        : '${t.year}-${two(t.month)}-${two(t.day)} ';
    return '$day${two(t.hour)}:${two(t.minute)}:${two(t.second)}';
  }

  @override
  Widget build(BuildContext context) {
    final c = Theme.of(context).colorScheme;
    final title = widget.app.active?.title;
    final entries = [
      for (final e in widget.app.log)
        if ((!_errors || e.outcome == 'failed' || e.outcome == 'lost') &&
            (!_here || e.connection == title) &&
            (_search.text.isEmpty || e.matches(_search.text)))
          e,
    ];
    return Column(
      children: [
        Padding(
          padding: const EdgeInsets.fromLTRB(8, 6, 8, 6),
          child: Row(
            children: [
              Expanded(
                child: TextField(
                  controller: _search,
                  onChanged: (_) => setState(() {}),
                  style: const TextStyle(fontSize: 13),
                  decoration: InputDecoration(
                    hintText: tr('Search the log'),
                    prefixIcon: Icon(Icons.search, size: 16),
                    prefixIconConstraints: BoxConstraints(minWidth: 32),
                  ),
                ),
              ),
              const SizedBox(width: 8),
              FilterChip(label: Text(tr('Errors')), selected: _errors, onSelected: (v) => setState(() => _errors = v)),
              const SizedBox(width: 6),
              if (!widget.touch)
                FilterChip(
                  label: Text(tr('This connection')),
                  selected: _here,
                  onSelected: (v) => setState(() => _here = v),
                ),
              IconButton(
                tooltip: tr('What the statements cost'),
                icon: const Icon(Icons.query_stats, size: 18),
                onPressed: widget.app.active == null
                    ? null
                    : () => CostsPage.show(context, widget.app, widget.app.active!),
              ),
              IconButton(
                tooltip: tr('Clear the log'),
                icon: const Icon(Icons.delete_outline, size: 18),
                onPressed: widget.app.log.isEmpty ? null : widget.app.clearLog,
              ),
            ],
          ),
        ),
        Expanded(
          child: ListView.builder(
            itemCount: entries.length,
            itemBuilder: (_, i) {
              final e = entries[i];
              final bad = e.outcome == 'failed' || e.outcome == 'lost';
              final (icon, color) = switch (e.outcome) {
                'done' => (Icons.check, const Color(0xFF2DA44E)),
                'cancelled' => (Icons.stop_circle_outlined, c.outline),
                'connected' => (Icons.link, c.primary),
                'lost' => (Icons.link_off, c.error),
                _ => (Icons.error_outline, c.error),
              };
              final facts = [
                _time(e.at),
                e.connection,
                if (e.sql.isNotEmpty) duration(e.ms),
                if (e.outcome == 'done') tr('{0} rows', [count(e.rows)]),
              ].join(' · ');
              final sql = e.sql.replaceAll(RegExp(r'\s+'), ' ').trim();
              return InkWell(
                onTap: e.sql.isEmpty ? null : () => widget.onUse(e.sql),
                child: Padding(
                  padding: EdgeInsets.symmetric(horizontal: 12, vertical: widget.touch ? 10 : 5),
                  child: Row(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Icon(icon, size: 15, color: color),
                      const SizedBox(width: 8),
                      Expanded(
                        child: Column(
                          crossAxisAlignment: CrossAxisAlignment.start,
                          children: [
                            if (sql.isNotEmpty)
                              Text(
                                sql,
                                maxLines: widget.touch ? 2 : 1,
                                overflow: TextOverflow.ellipsis,
                                style: const TextStyle(
                                  fontFamily: codeFont,
                                  fontFamilyFallback: codeFonts,
                                  fontSize: 12.5,
                                ),
                              ),
                            if (e.message.isNotEmpty)
                              Text(
                                e.message,
                                maxLines: 2,
                                overflow: TextOverflow.ellipsis,
                                style: TextStyle(fontSize: 12.5, color: bad ? c.error : null),
                              ),
                            Text(facts, style: TextStyle(fontSize: 11, color: c.outline)),
                          ],
                        ),
                      ),
                    ],
                  ),
                ),
              );
            },
          ),
        ),
      ],
    );
  }
}
