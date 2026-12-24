// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

/// The results of a page: a tab for each, one in view or two at once, and
/// those kept for later pinned.
library;

import 'package:flutter/gestures.dart';
import 'package:material_ui/material_ui.dart';

import 'model.dart';
import 'status_bar.dart';
import 'words.dart';

/// A statement's beginning, on one line.
String brief(String sql, [int most = 32]) {
  final s = sql.replaceFirst(RegExp(r'^(\s|--[^\n]*\n)+'), '').replaceAll(RegExp(r'\s+'), ' ');
  return s.length > most ? '${s.substring(0, most - 1).trimRight()}…' : s;
}

class ResultsView extends StatefulWidget {
  const ResultsView(this.w, {super.key, required this.touch, required this.one});
  final Workspace w;
  final bool touch;

  /// A run's result, whatever it is: rows, a plan, an error.
  final Widget Function(int? run) one;

  @override
  State<ResultsView> createState() => _ResultsViewState();
}

class _ResultsViewState extends State<ResultsView> {
  /// How much of the room the first of two has.
  double _split = 0.5;

  /// A tab is being dragged.
  bool _dragged = false;

  Workspace get w => widget.w;

  @override
  Widget build(BuildContext context) {
    if (w.results.length < 2 && w.pinned.isEmpty) return widget.one(w.run);
    return Column(
      children: [
        SizedBox(
          height: widget.touch ? 48 : 34,
          child: ListView(
            scrollDirection: Axis.horizontal,
            padding: const EdgeInsets.symmetric(horizontal: 8),
            children: [
              for (final (i, r) in w.results.indexed)
                Padding(
                  padding: const EdgeInsets.only(right: 6),
                  child: Center(
                    child: Draggable<int>(
                      data: r.run,
                      // Along the tabs they are scrolled.
                      affinity: Axis.vertical,
                      maxSimultaneousDrags: w.running || w.job != null || w.results.length < 2 ? 0 : 1,
                      dragAnchorStrategy: pointerDragAnchorStrategy,
                      feedback: Material(
                        elevation: 4,
                        borderRadius: BorderRadius.circular(6),
                        child: Padding(
                          padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 6),
                          child: Text(tr('Result ({0})', [i + 1]), style: const TextStyle(fontSize: 12)),
                        ),
                      ),
                      onDragStarted: () => setState(() => _dragged = true),
                      onDragEnd: (_) => mounted ? setState(() => _dragged = false) : null,
                      child: ResultTab(w, i, touch: widget.touch),
                    ),
                  ),
                ),
            ],
          ),
        ),
        Expanded(
          child: LayoutBuilder(
            builder: (context, box) {
              final across = box.maxWidth >= 560;
              final room = across ? box.maxWidth : box.maxHeight;
              final two = w.beside != null && room >= 200;
              return Stack(
                children: [
                  Positioned.fill(child: two ? _two(across, room) : widget.one(w.run)),
                  if (_dragged)
                    Positioned.fill(
                      child: Flex(
                        direction: across ? Axis.horizontal : Axis.vertical,
                        children: [
                          for (final first in const [true, false]) Expanded(child: _Place(w, first)),
                        ],
                      ),
                    ),
                ],
              );
            },
          ),
        ),
      ],
    );
  }

  Widget _two(bool across, double room) {
    final c = Theme.of(context).colorScheme;
    final panes = w.panes;
    Widget pane(int r) {
      final i = w.results.indexWhere((x) => x.run == r);
      final active = r == w.run;
      return Listener(
        key: ValueKey(r),
        behavior: HitTestBehavior.translucent,
        onPointerDown: (_) => w.focus(r),
        child: Column(
          children: [
            Container(
              height: widget.touch ? 36 : 24,
              padding: const EdgeInsets.only(left: 10),
              decoration: BoxDecoration(
                color: active ? c.secondaryContainer : c.surfaceContainerLow,
                border: Border(top: BorderSide(width: 2, color: active ? c.primary : Colors.transparent)),
              ),
              child: Row(
                children: [
                  Expanded(
                    child: Text(
                      tr('Result ({0}) · {1}', [i + 1, brief(w.results[i].sql, 120)]),
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: TextStyle(fontSize: 11.5, color: active ? c.onSecondaryContainer : c.onSurfaceVariant),
                    ),
                  ),
                  Tooltip(
                    message: tr('Show only the other'),
                    child: InkWell(
                      onTap: w.running || w.job != null ? null : () => w.leave(r),
                      child: Padding(
                        padding: EdgeInsets.symmetric(horizontal: widget.touch ? 12 : 6),
                        child: const Icon(Icons.close, size: 14),
                      ),
                    ),
                  ),
                ],
              ),
            ),
            Expanded(child: widget.one(r)),
          ],
        ),
      );
    }

    final first = (room - 7) * _split;
    return Flex(
      direction: across ? Axis.horizontal : Axis.vertical,
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        SizedBox(width: across ? first : null, height: across ? null : first, child: pane(panes[0])),
        MouseRegion(
          cursor: across ? SystemMouseCursors.resizeColumn : SystemMouseCursors.resizeRow,
          child: GestureDetector(
            behavior: HitTestBehavior.opaque,
            dragStartBehavior: DragStartBehavior.down,
            onPanUpdate: (d) =>
                setState(() => _split = (_split + (across ? d.delta.dx : d.delta.dy) / room).clamp(0.2, 0.8)),
            child: across
                ? const SizedBox(width: 7, child: Center(child: VerticalDivider(width: 1)))
                : const SizedBox(height: 7, child: Center(child: Divider(height: 1))),
          ),
        ),
        Expanded(child: pane(panes[1])),
      ],
    );
  }
}

/// Where a dragged result can be let go.
class _Place extends StatelessWidget {
  const _Place(this.w, this.first);
  final Workspace w;
  final bool first;

  @override
  Widget build(BuildContext context) {
    final c = Theme.of(context).colorScheme;
    return DragTarget<int>(
      onAcceptWithDetails: (d) => w.place(d.data, first: first),
      builder: (context, over, _) => Container(
        margin: const EdgeInsets.all(4),
        decoration: BoxDecoration(
          color: c.primary.withValues(alpha: over.isEmpty ? 0.05 : 0.2),
          border: Border.all(color: c.primary, width: over.isEmpty ? 1 : 2),
          borderRadius: BorderRadius.circular(6),
        ),
      ),
    );
  }
}

class ResultTab extends StatelessWidget {
  const ResultTab(this.w, this.at, {super.key, required this.touch});
  final Workspace w;
  final int at;
  final bool touch;

  @override
  Widget build(BuildContext context) {
    final c = Theme.of(context).colorScheme;
    final r = w.results[at];
    final end = w.ended[r.run];
    final active = r.run == w.run, shown = active || r.run == w.beside;
    final pinned = w.pinned.contains(r.run);
    final free = !w.running && w.job == null;
    return Material(
      color: active
          ? c.secondaryContainer
          : shown
          ? c.surfaceContainerHigh
          : Colors.transparent,
      shape: RoundedRectangleBorder(
        side: BorderSide(color: shown ? c.primary : c.outlineVariant),
        borderRadius: BorderRadius.circular(6),
      ),
      clipBehavior: Clip.antiAlias,
      child: Tooltip(
        message: brief(r.sql, 400),
        waitDuration: const Duration(milliseconds: 600),
        child: InkWell(
          onTap: () => w.choose(r.run),
          child: Padding(
            padding: const EdgeInsets.only(left: 8),
            child: Row(
              mainAxisSize: MainAxisSize.min,
              children: [
                switch (end?.phase) {
                  'done' => const Icon(Icons.check, size: 14, color: Color(0xFF2DA44E)),
                  null => const Icon(Icons.hourglass_empty, size: 14),
                  _ => Icon(Icons.error_outline, size: 14, color: c.error),
                },
                const SizedBox(width: 6),
                Text(tr('Result ({0})', [at + 1]), style: const TextStyle(fontSize: 12)),
                Text(
                  ' · ${brief(r.sql, 24)}${end?.phase == 'done' ? ' · ${count(end!.rows)}' : ''}',
                  style: TextStyle(fontSize: 12, color: c.onSurfaceVariant),
                ),
                if (pinned)
                  Padding(
                    padding: const EdgeInsets.only(left: 4),
                    child: Icon(Icons.push_pin, size: 13, color: c.primary),
                  ),
                SizedBox(
                  width: touch ? 36 : 24,
                  height: touch ? 36 : 26,
                  child: PopupMenuButton<VoidCallback>(
                    tooltip: tr('Pin it, show it beside another'),
                    enabled: free,
                    padding: EdgeInsets.zero,
                    icon: const Icon(Icons.more_vert, size: 14),
                    onSelected: (f) => f(),
                    itemBuilder: (_) => [
                      PopupMenuItem(
                        value: () => w.pin(r.run),
                        child: Text(pinned ? tr('Unpin') : tr('Pin: keep it when others are run')),
                      ),
                      if (r.run == w.beside || (active && w.beside != null))
                        PopupMenuItem(value: () => w.leave(r.run), child: Text(tr('Show only the other')))
                      else if (w.results.length > 1)
                        PopupMenuItem(
                          value: () => w.place(r.run, first: false),
                          child: Text(active ? tr('Show another beside it') : tr('Show beside')),
                        ),
                      if (w.results.length > 1) PopupMenuItem(value: () => w.discard(r.run), child: Text(tr('Close'))),
                    ],
                  ),
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}
