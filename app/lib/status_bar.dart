// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

import 'package:material_ui/material_ui.dart';

import 'closing.dart';
import 'core.dart';
import 'model.dart';

/// Room for one part of a page at a time: a phone, upright or on its side.
bool small(BuildContext context) {
  final s = MediaQuery.sizeOf(context);
  return s.width < 700 || s.height < 440;
}

/// What a connection is marked with on its tab.
Color? markColour(String? mark) => switch (mark) {
  'production' => const Color(0xFFD1242F),
  'test' => const Color(0xFFBF8700),
  'development' => const Color(0xFF2DA44E),
  _ => null,
};

String duration(int ms) => switch (ms) {
  < 1000 => '$ms ms',
  < 60000 => '${(ms / 1000).toStringAsFixed(1)} s',
  _ => '${ms ~/ 60000} min ${ms ~/ 1000 % 60} s',
};

String size(int bytes) =>
    bytes < 1 << 20 ? '${bytes >> 10} KB' : '${(bytes / (1 << 20)).toStringAsFixed(bytes < 10 << 20 ? 1 : 0)} MB';

String count(int n) => n.toString().replaceAllMapped(RegExp(r'(\d)(?=(\d{3})+$)'), (m) => '${m[1]} ');

/// Says something for a moment, above the status bar: its Stop stays free.
void say(BuildContext context, String text, {SnackBarAction? action}) {
  if (!context.mounted) return;
  // Under the bars of a phone is the strip its system keeps for gestures.
  final view = View.of(context);
  final bottom = small(context) ? 112 + view.viewPadding.bottom / view.devicePixelRatio : 44.0;
  ScaffoldMessenger.of(context)
    ..hideCurrentSnackBar()
    ..showSnackBar(
      SnackBar(
        content: Text(text, maxLines: 5, overflow: TextOverflow.ellipsis),
        action: action,
        duration: const Duration(seconds: 6),
        behavior: SnackBarBehavior.floating,
        margin: EdgeInsets.fromLTRB(16, 0, 16, bottom),
      ),
    );
}

/// Moves while [w] is at work: only once it has been for a moment, as a
/// quick statement would make it flicker, and not when nothing is heard of
/// the work: then it stands still.
class WorkLine extends StatelessWidget {
  const WorkLine(this.w, {super.key});
  final Workspace w;

  /// How much of it is done, where that is known.
  double? get _part {
    final j = w.job;
    if (j == null || w.running) return null;
    final p = Core.progress(j.id);
    return p == null || p.$2 == 0 ? null : (p.$1 / p.$2).clamp(0.0, 1.0);
  }

  @override
  Widget build(BuildContext context) => SizedBox(
    height: 3,
    child: !w.working
        ? null
        : LinearProgressIndicator(
            value: w.stalled ? 1 : _part,
            color: w.stalled ? const Color(0xFFD29922) : null,
            semanticsLabel: 'Working',
          ),
  );
}

/// What the workbench does now and, when it seems stuck, where and since
/// when, with the ways out.
class StatusBar extends StatelessWidget {
  const StatusBar(this.app, this.w, {super.key});
  final AppState app;
  final Workspace w;

  /// The state in words.
  static String describe(Workspace w) {
    final s = w.status;
    final silent = (s?['silent_ms'] as int?) ?? 0;
    final since = duration((w.link?['for_ms'] as int?) ?? 0);
    if (w.job case final j? when !w.running) {
      final p = Core.progress(j.id);
      final part = p == null || p.$2 == 0 ? '' : ' · ${(p.$1 * 100 / p.$2).round()}%';
      return '${j.stopping ? 'Stopping' : j.what}$part';
    }
    if (w.linkState == 'connecting') return 'Connecting · $since';
    if (w.linkState == 'lost' && !w.running) {
      return 'Connection lost: ${(w.link?['error'] as Map?)?['message'] ?? 'unknown reason'}';
    }
    if (w.running && s != null) {
      final time = duration(s['elapsed_ms'] as int);
      if (w.live && s['cancelling'] != true) {
        final [times as int, came, went] = s['changes'] as List;
        final news = times < 2 ? 'no change yet' : 'changed ${times - 1}×, the last time +$came −$went';
        return 'Live · ${count(w.rows)} rows · $news';
      }
      if (s['cancelling'] == true) return 'Stopping · $time';
      if (s['stalled'] == true) {
        final where = w.phase == 'waiting' ? 'No answer from the server yet' : 'Rows stopped coming';
        return '$where · silent for ${duration(silent)}';
      }
      return switch (w.phase) {
        'queued' => 'Waiting for the connection',
        'waiting' => 'Running · $time',
        _ => 'Receiving · ${count(w.rows)} rows · $time',
      };
    }
    if (w.linkState == 'busy') return '${w.link?['doing']} · $since';
    if (s != null) {
      final time = duration(s['elapsed_ms'] as int);
      return switch (w.phase) {
        'failed' => 'Failed · $time',
        'cancelled' => 'Stopped · ${count(w.rows)} rows kept · $time',
        _ when w.columns.isEmpty => '${s['command']} ${s['count']} · $time',
        _ => '${count(w.rows)} rows · first in ${duration((s['first_row_ms'] as int?) ?? 0)} · all in $time',
      };
    }
    return 'Ready';
  }

  @override
  Widget build(BuildContext context) {
    final c = Theme.of(context).colorScheme;
    final stalled = w.stalled;
    final lost = w.linkState == 'lost';
    final back = stalled ? const Color(0xFFFFD58A) : c.surfaceContainer;
    final fore = stalled ? const Color(0xFF3D2A00) : c.onSurfaceVariant;
    final usage = w.status?['usage'] as Map?;
    final txn = w.link?['txn'];
    final dot = switch (w.linkState) {
      'ready' => const Color(0xFF2DA44E),
      'busy' || 'connecting' => const Color(0xFFD29922),
      _ => c.error,
    };
    return Semantics(
      liveRegion: stalled || lost,
      child: Material(
        color: back,
        child: SafeArea(
          top: false,
          child: DefaultTextStyle(
            style: TextStyle(fontSize: 12, color: fore),
            child: Column(
              mainAxisSize: MainAxisSize.min,
              children: [
                WorkLine(w),
                ConstrainedBox(
                  constraints: const BoxConstraints(minHeight: 28),
                  child: Padding(
                    padding: const EdgeInsets.symmetric(horizontal: 10),
                    child: Row(
                      children: [
                        Icon(Icons.circle, size: 9, color: dot),
                        const SizedBox(width: 8),
                        if (w.mark != null || w.readOnly)
                          Padding(
                            padding: const EdgeInsets.only(right: 8),
                            child: Text(
                              [
                                if (w.mark case final m?) small(context) ? m.substring(0, 4) : m,
                                if (w.readOnly) small(context) ? 'reads' : 'only reads',
                              ].join(' · ').toUpperCase(),
                              style: TextStyle(
                                fontSize: 10.5,
                                fontWeight: FontWeight.w700,
                                color: stalled ? fore : markColour(w.mark) ?? c.onSurfaceVariant,
                              ),
                            ),
                          ),
                        Expanded(child: Text(describe(w), maxLines: 1, overflow: TextOverflow.ellipsis)),
                        if (txn == 'open' || txn == 'failed')
                          Padding(
                            padding: const EdgeInsets.only(left: 12),
                            child: Text(
                              small(context)
                                  ? (txn == 'open' ? 'Open' : 'Failed')
                                  : (txn == 'open' ? 'Transaction open' : 'Transaction failed'),
                              style: TextStyle(color: stalled ? fore : c.error, fontWeight: FontWeight.w600),
                            ),
                          ),
                        if ((txn == 'open' || txn == 'failed') && !w.running && w.job == null) ...[
                          if (txn == 'open')
                            Tooltip(
                              message: 'Makes the transaction’s changes final',
                              child: TextButton(onPressed: () => w.execute('COMMIT'), child: const Text('Commit')),
                            ),
                          Tooltip(
                            message: 'Undoes the transaction’s changes',
                            child: TextButton(onPressed: () => w.execute('ROLLBACK'), child: const Text('Rollback')),
                          ),
                        ],
                        if (usage != null && MediaQuery.sizeOf(context).width > 700)
                          Padding(
                            padding: const EdgeInsets.only(left: 12),
                            child: Text(
                              '${size(usage['memory'] as int)} in memory'
                              '${usage['disk'] == 0 ? '' : ' · ${size(usage['disk'] as int)} on disk'}',
                            ),
                          ),
                        if ((w.running && w.status?['cancelling'] != true) || (!w.running && w.job?.stopping == false))
                          TextButton(onPressed: w.stop, child: const Text('Stop')),
                        // The way out when stopping does not help.
                        if (lost && !w.running) TextButton(onPressed: w.reconnect, child: const Text('Reconnect')),
                        if (stalled)
                          TextButton(onPressed: () => closePage(context, app, w), child: const Text('Disconnect')),
                      ],
                    ),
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
