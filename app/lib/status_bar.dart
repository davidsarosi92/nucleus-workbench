// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

import 'package:material_ui/material_ui.dart';

import 'closing.dart';
import 'core.dart';
import 'model.dart';
import 'words.dart';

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
  < 1000 => tr('{0} ms', [ms]),
  < 60000 => '${(ms / 1000).toStringAsFixed(1)} s',
  _ => tr('{0} min {1} s', [ms ~/ 60000, ms ~/ 1000 % 60]),
};

String size(int bytes) => bytes < 1 << 20
    ? tr('{0} KB', [bytes >> 10])
    : tr('{0} MB', [(bytes / (1 << 20)).toStringAsFixed(bytes < 10 << 20 ? 1 : 0)]);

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
            semanticsLabel: tr('Working'),
          ),
  );
}

/// What the workbench does now and, when it seems stuck, where and since
/// when, with the ways out.
/// What a connection is marked as, in words.
String _marked(String mark) => switch (mark) {
  'production' => tr('production'),
  'test' => tr('test'),
  'development' => tr('development'),
  _ => mark,
};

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
      return '${j.stopping ? tr('Stopping') : j.what}$part';
    }
    if (w.linkState == 'connecting') return tr('Connecting · {0}', [since]);
    if (w.linkState == 'lost' && !w.running) {
      return tr('Connection lost: {0}', [(w.link?['error'] as Map?)?['message'] ?? tr('unknown reason')]);
    }
    if (w.running && s != null) {
      final time = duration(s['elapsed_ms'] as int);
      if (w.live && s['cancelling'] != true) {
        final [times as int, came, went] = s['changes'] as List;
        final news = times < 2
            ? tr('no change yet')
            : tr('changed {0}×, the last time +{1} −{2}', [times - 1, came, went]);
        return tr('Live · {0} rows · {1}', [count(w.rows), news]);
      }
      if (s['cancelling'] == true) return tr('Stopping · {0}', [time]);
      if (s['stalled'] == true) {
        final where = w.phase == 'waiting' ? tr('No answer from the server yet') : tr('Rows stopped coming');
        return tr('{0} · silent for {1}', [where, duration(silent)]);
      }
      return switch (w.phase) {
        'queued' => tr('Waiting for the connection'),
        'waiting' => tr('Running · {0}', [time]),
        _ => tr('Receiving · {0} rows · {1}', [count(w.rows), time]),
      };
    }
    if (w.linkState == 'busy') return '${w.link?['doing']} · $since';
    if (s != null) {
      final time = duration(s['elapsed_ms'] as int);
      return switch (w.phase) {
        'failed' => tr('Failed · {0}', [time]),
        'cancelled' => tr('Stopped · {0} rows kept · {1}', [count(w.rows), time]),
        _ when w.columns.isEmpty => '${s['command']} ${s['count']} · $time',
        _ => tr('{0} rows · first in {1} · all in {2}', [
          count(w.rows),
          duration((s['first_row_ms'] as int?) ?? 0),
          time,
        ]),
      };
    }
    return tr('Ready');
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
    final state = switch (txn) {
      'open' => small(context) ? tr('Open§transaction') : tr('Transaction open'),
      'failed' => small(context) ? tr('Failed') : tr('Transaction failed'),
      _ => null,
    };
    final loud = TextStyle(color: stalled ? fore : c.error, fontWeight: FontWeight.w600);
    final narrow = small(context) ? TextButton.styleFrom(padding: const EdgeInsets.symmetric(horizontal: 6)) : null;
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
                                if (w.mark case final m?)
                                  small(context) ? _marked(m).characters.take(4).toString() : _marked(m),
                                if (w.readOnly) small(context) ? tr('reads') : tr('only reads'),
                              ].join(' · ').toUpperCase(),
                              style: TextStyle(
                                fontSize: 10.5,
                                fontWeight: FontWeight.w700,
                                color: stalled ? fore : markColour(w.mark) ?? c.onSurfaceVariant,
                              ),
                            ),
                          ),
                        // On a phone one text with what is going on, so that it gives way and the buttons do not.
                        Expanded(
                          child: Text.rich(
                            TextSpan(
                              children: [
                                if (small(context) && state != null) ...[
                                  TextSpan(text: state, style: loud),
                                  const TextSpan(text: ' · '),
                                ],
                                TextSpan(text: describe(w)),
                              ],
                            ),
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                          ),
                        ),
                        if (!small(context) && state != null)
                          Padding(
                            padding: const EdgeInsets.only(left: 12),
                            child: Text(state, style: loud),
                          ),
                        if ((txn == 'open' || txn == 'failed') && !w.running && w.job == null) ...[
                          if (txn == 'open')
                            Tooltip(
                              message: tr('Makes the transaction’s changes final'),
                              child: TextButton(
                                style: narrow,
                                onPressed: () => w.execute('COMMIT'),
                                child: Text(tr('Commit')),
                              ),
                            ),
                          Tooltip(
                            message: tr('Undoes the transaction’s changes'),
                            child: TextButton(
                              style: narrow,
                              onPressed: () => w.execute('ROLLBACK'),
                              child: Text(tr('Rollback')),
                            ),
                          ),
                        ],
                        if (usage != null && MediaQuery.sizeOf(context).width > 700)
                          Padding(
                            padding: const EdgeInsets.only(left: 12),
                            child: Text(
                              tr('{0} in memory{1}', [
                                size(usage['memory'] as int),
                                usage['disk'] == 0 ? '' : tr(' · {0} on disk', [size(usage['disk'] as int)]),
                              ]),
                            ),
                          ),
                        if ((w.running && w.status?['cancelling'] != true) || (!w.running && w.job?.stopping == false))
                          TextButton(onPressed: w.stop, child: Text(tr('Stop'))),
                        // The way out when stopping does not help.
                        if (lost && !w.running) TextButton(onPressed: w.reconnect, child: Text(tr('Reconnect'))),
                        if (stalled)
                          TextButton(onPressed: () => closePage(context, app, w), child: Text(tr('Disconnect'))),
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
