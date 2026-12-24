// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

/// The sessions open now, and what each is at.
library;

import 'dart:async';

import 'package:material_ui/material_ui.dart';

import 'closing.dart';
import 'core.dart';
import 'main.dart';
import 'marks.dart';
import 'model.dart';
import 'status_bar.dart';
import 'words.dart';

/// One session: tapped, it lists its statements, each with a way to stop it.
class SessionTile extends StatefulWidget {
  const SessionTile(this.app, this.w, {super.key});
  final AppState app;
  final Workspace w;

  @override
  State<SessionTile> createState() => _SessionTileState();
}

class _SessionTileState extends State<SessionTile> {
  bool _open = false;

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: widget.w,
    builder: (context, _) {
      final (w, c) = (widget.w, Theme.of(context).colorScheme);
      final txn = switch (w.txn) {
        'open' => tr('Transaction open · '),
        'failed' => tr('Transaction failed · '),
        _ => '',
      };
      return Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          ListTile(
            onTap: () => setState(() => _open = !_open),
            leading: Row(
              mainAxisSize: MainAxisSize.min,
              spacing: 10,
              children: [
                SizedBox(width: 14, child: Center(child: LinkDot(w))),
                DbMark(w.target, size: 26),
              ],
            ),
            title: Text(w.title, maxLines: 1, overflow: TextOverflow.ellipsis),
            subtitle: Text('$txn${StatusBar.describe(w)}', maxLines: 1, overflow: TextOverflow.ellipsis),
            trailing: Row(
              mainAxisSize: MainAxisSize.min,
              children: [
                Icon(
                  _open ? Icons.expand_less : Icons.expand_more,
                  semanticLabel: _open ? tr('Fewer') : tr('Statements'),
                ),
                IconButton(
                  tooltip: tr('Disconnect, and close its page'),
                  icon: const Icon(Icons.link_off),
                  onPressed: () => closePage(context, widget.app, w),
                ),
              ],
            ),
          ),
          if (_open)
            Padding(
              padding: const EdgeInsets.fromLTRB(56, 0, 16, 8),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  if (w.job case final j? when !w.running)
                    _Line(j.what, note: StatusBar.describe(w), stop: j.stopping ? null : w.stop),
                  if (w.running)
                    _Line(
                      w.statement,
                      note: StatusBar.describe(w),
                      stop: w.status?['cancelling'] == true ? null : w.stop,
                    )
                  else if (w.job == null)
                    Text(tr('Nothing is running.'), style: TextStyle(color: c.outline)),
                  for (final (i, s) in w.waiting.indexed)
                    _Line(s, note: tr('Waits for the one before'), stop: () => w.leaveOut(i), label: tr('Leave out')),
                  TextButton.icon(
                    onPressed: () => widget.app.show(w),
                    icon: const Icon(Icons.arrow_forward, size: 16),
                    label: Text(tr('Go to its page')),
                  ),
                ],
              ),
            ),
        ],
      );
    },
  );
}

/// A statement or other work, with the button that ends it.
class _Line extends StatelessWidget {
  const _Line(this.text, {required this.note, required this.stop, this.label});
  final String text;
  final String note;
  final VoidCallback? stop;
  final String? label;

  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsets.symmetric(vertical: 4),
    child: Row(
      children: [
        Expanded(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text(
                text.trim().replaceAll(RegExp(r'\s+'), ' '),
                maxLines: 2,
                overflow: TextOverflow.ellipsis,
                style: const TextStyle(
                  fontFamily: 'Menlo',
                  fontFamilyFallback: ['Consolas', 'monospace'],
                  fontSize: 12,
                ),
              ),
              Text(
                note,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                style: TextStyle(fontSize: 12, color: Theme.of(context).colorScheme.outline),
              ),
            ],
          ),
        ),
        const SizedBox(width: 8),
        OutlinedButton(onPressed: stop, child: Text(label ?? tr('Stop'))),
      ],
    ),
  );
}

/// Tables on their way from one database to another, a backup, a file run.
class CopyTile extends StatefulWidget {
  const CopyTile(this.job, {super.key});
  final Job job;

  @override
  State<CopyTile> createState() => _CopyTileState();
}

class _CopyTileState extends State<CopyTile> {
  late final Timer _timer = Timer.periodic(const Duration(milliseconds: 300), (_) => setState(() {}));

  @override
  void initState() {
    super.initState();
    _timer;
  }

  @override
  void dispose() {
    _timer.cancel();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final j = widget.job;
    final p = Core.progress(j.id);
    return Padding(
      padding: const EdgeInsets.symmetric(horizontal: 16),
      child: _Line(
        j.what,
        note: j.stopping
            ? tr('Stopping')
            : p == null
            ? tr('Starting')
            : '${p.$3}${p.$2 == 0 ? '' : ' · ${(p.$1 * 100 / p.$2).floor()}%'}',
        stop: j.stopping
            ? null
            : () {
                j.stopping = true;
                Core.stopJob(j.id);
              },
      ),
    );
  }
}
