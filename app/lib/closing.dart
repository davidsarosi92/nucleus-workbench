// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

/// Pages closed, and the app left, without losing work unasked.
library;

import 'dart:async';

import 'package:material_ui/material_ui.dart';

import 'agents.dart' show short;
import 'files.dart';
import 'model.dart';
import 'words.dart';
import 'ui.dart';

/// Changes nothing, as far as its words tell.
bool onlyReads(String sql) {
  final s = sql.replaceAll(RegExp(r'--[^\n]*|/\*.*?\*/', dotAll: true), ' ').trimLeft().toLowerCase();
  if (RegExp(r'^(show|values|table|describe|desc)\b').hasMatch(s)) return true;
  return RegExp(r'^(select|with|explain|analyze query|\()').hasMatch(s) &&
      !RegExp(r'\b(insert|update|delete|merge|into)\b').hasMatch(s);
}

enum _Way { commit, leave }

/// What closing [w] would lose, and the ways to go on; null: nothing.
({String text, bool commit, String leave})? _atStake(Workspace w) {
  final open = w.txn == 'open';
  if (open && w.running) {
    return (
      text: tr('A statement is running in an open transaction. Closed now, the transaction’s changes are lost.'),
      commit: false,
      leave: tr('Stop and roll back'),
    );
  }
  if (open) {
    return (
      text: tr('Its transaction is open: the changes made in it are lost unless you commit them.'),
      commit: true,
      leave: tr('Roll back'),
    );
  }
  final writes = [if (w.running && !w.live) w.statement, ...w.waiting].where((s) => !onlyReads(s));
  if (writes.isNotEmpty) {
    final s = writes.first.trim().replaceAll(RegExp(r'\s+'), ' ');
    return (
      text: tr('This is not over yet:\n\n{0}', [s.length > 200 ? '${s.substring(0, 200)}…' : s]),
      commit: false,
      leave: tr('Stop and close'),
    );
  }
  if (w.unsaved > 0) {
    final n = w.unsaved;
    return (
      text: n == 1 ? tr('One changed row is not saved yet.') : tr('{0} changed rows are not saved yet.', [n]),
      commit: false,
      leave: tr('Discard and close'),
    );
  }
  if (w.job case final j? when j.what == tr('Exporting')) {
    return (text: tr('Its result is still being exported.'), commit: false, leave: tr('Stop and close'));
  }
  return null;
}

Future<void> _over(Workspace w, Duration most) async {
  final from = DateTime.now();
  while ((w.running || w.job != null) && DateTime.now().difference(from) < most) {
    await Future<void>.delayed(const Duration(milliseconds: 30));
  }
}

Future<T?> _ask<T>(BuildContext context, String title, String text, List<Widget> Function(BuildContext) actions) =>
    showDialog<T>(
      context: context,
      builder: (context) => AlertDialog(
        scrollable: true,
        title: Text(title),
        content: Text(text),
        actions: [cancelButton(context), ...actions(context)],
      ),
    );

/// Closes a page and its session; asks first where something would be
/// lost, unless its text is [kept] anyway. False: it stays.
Future<bool> closePage(BuildContext context, AppState app, Workspace w, {bool kept = false}) async {
  if (!kept && !await keepEdits(context, app, w) || !context.mounted) return false;
  if (_atStake(w) case final s?) {
    final way = await _ask<_Way>(
      context,
      tr('Close “{0}”?', [w.title]),
      s.text,
      (context) => [
        if (s.commit) ...[
          OtherButton(s.leave, () => Navigator.pop(context, _Way.leave), loses: true),
          MainButton(tr('Commit'), () => Navigator.pop(context, _Way.commit)),
        ] else
          MainButton(s.leave, () => Navigator.pop(context, _Way.leave), loses: true),
      ],
    );
    if (way == null) return false;
    if (way == _Way.commit && w.txn == 'open') {
      w.execute('COMMIT');
      while (w.running) {
        await Future<void>.delayed(const Duration(milliseconds: 30));
      }
      if (w.phase != 'done') {
        app.show(w);
        if (context.mounted) fail(context, tr('Not committed: {0}', [w.error?['message'] ?? w.phase]));
        return false;
      }
    } else if (w.running || w.job != null) {
      // Waited for, so that the log tells how it ended.
      w.stop();
      await _over(w, const Duration(seconds: 3));
    }
  }
  app.close(w);
  return true;
}

/// What is at work and would be stopped, a line each.
List<String> _atWork(AppState app) => [
  for (final j in app.copies) j.what,
  if (app.simulation.trying != null) tr('The trial of the simulated network'),
  for (final w in app.open)
    if (_atStake(w) == null && (w.running && !w.live || w.job != null))
      '${w.title}: ${w.running ? short(w.statement) : w.job!.what}',
  for (final r in app.agents.requests)
    if (r['stage'] == 'waiting' || r['stage'] == 'running') tr('{0} asks to change {1}', [r['agent'], r['name']]),
];

/// Before the app ends: asks where work goes on or something would be lost,
/// then closes the sessions. The pages are kept for the next start. False:
/// it stays.
Future<bool> closeAll(BuildContext context, AppState app) async {
  for (final may in [...app.guards.reversed]) {
    if (!await may()) return false;
  }
  final kept = await app.keepPages();
  app.leaving = true;
  if (_atWork(app) case final all when all.isNotEmpty) {
    if (!context.mounted) return false;
    final more = all.length > 8 ? '\n…' : '';
    final yes = await _ask<bool>(
      context,
      tr('Quit?'),
      tr('This is not over yet:\n\n{0}', ['${all.take(8).map((s) => '• $s').join('\n')}$more']),
      (context) => [MainButton(tr('Stop and quit'), () => Navigator.pop(context, true), loses: true)],
    );
    if (yes != true) return false;
  }
  for (final w in [...app.open]) {
    if (_atStake(w) == null && (kept || !w.edited)) continue;
    app.show(w);
    if (!context.mounted || !await closePage(context, app, w, kept: kept)) return false;
  }
  final busy = app.open.where((w) => w.running || w.job != null).toList();
  for (final w in busy) {
    w.stop();
  }
  final slow = Timer(const Duration(milliseconds: 500), () {
    if (context.mounted) say(context, tr('Closing the connections…'));
  });
  await Future.wait([for (final w in busy) _over(w, const Duration(milliseconds: 1500))]);
  await app.closeSessions();
  await app.simulation.end();
  slow.cancel();
  return true;
}
