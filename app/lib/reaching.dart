// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

/// Connecting before there is a page: one that cannot be reached opens none.
library;

import 'package:material_ui/material_ui.dart';

import 'core.dart';
import 'model.dart';
import 'ui.dart';
import 'words.dart';

/// Takes the SSH server for the one with this [fingerprint] from now on.
Future<void> trustServer(Map<Object?, Object?> ssh, String fingerprint) =>
    Core.slow({'op': 'ssh_trust', 'host': ssh['host'], 'port': ssh['port'], 'fingerprint': fingerprint});

/// Whether an SSH server that was never seen is what stands in the way.
bool asksForTrust(Map<String, dynamic> error) => error['code'] == 'ssh_unknown_server';

/// Whether an administrator was refused for where they log in from: through an
/// SSH server they would be on the server's machine.
bool asksForTunnel(Map<String, dynamic> error) =>
    error['code'] == '28000' && '${error['hint']}'.contains('superuser_from');

/// Why there is no connection.
class NoConnection extends StatelessWidget {
  const NoConnection(this.error, {super.key});
  final Map<String, dynamic> error;

  @override
  Widget build(BuildContext context) => Column(
    crossAxisAlignment: CrossAxisAlignment.stretch,
    mainAxisSize: MainAxisSize.min,
    children: [
      Wrong('${error['message']}'),
      if (asksForTrust(error))
        Hint(
          tr(
            'Compare it with the one whoever runs the server gave you. Trusted once, it is asked about again only if it changes: then someone may be in between.',
          ),
        )
      else if (asksForTunnel(error))
        Hint(
          tr(
            'Administrators log in to this server from certain machines only, mostly its own. Reach it through an SSH server, or use another account: the owner of a database is one for working from afar.',
          ),
        )
      else if (error['code'] == '3D000' && '${error['hint']}'.contains('GRANT CONNECT'))
        Hint(
          tr(
            'There is none of this name, or you may not enter it: which of the two is not told. Its owner can let you in.',
          ),
        )
      else if (error['hint'] case final String hint)
        Hint(hint),
    ],
  );
}

/// A page in another [database] of [w]'s server, once it is connected.
Future<void> openBeside(BuildContext context, AppState app, Workspace w, String database) async {
  while (true) {
    final (:page, :error) = await app.reachBeside(w, database);
    if (page != null || error == null || !context.mounted) return;
    final again = await showDialog<bool>(
      context: context,
      builder: (context) => AlertDialog(
        scrollable: true,
        title: Text(tr('No connection to “{0}”', [database])),
        content: NoConnection(error),
        actions: [cancelButton(context), MainButton(tr('Try again'), () => Navigator.pop(context, true))],
      ),
    );
    if (again != true || !context.mounted) return;
  }
}

/// A page on the [saved] connection or [target], once it is connected; if it
/// cannot be, why, and what can be done.
Future<void> openPage(
  BuildContext context,
  AppState app,
  String name, {
  SavedConnection? saved,
  Map<String, Object?>? target,
  void Function({bool far})? edit,
}) async {
  // What was clicked may be gone by then.
  final home = Navigator.of(context).context;
  while (true) {
    final (:page, :error) = await app.reach(name, saved: saved?.id, target: target);
    if (page != null || error == null || !home.mounted) return;
    final trust = asksForTrust(error);
    final how = await showDialog<String>(
      context: home,
      builder: (context) => AlertDialog(
        scrollable: true,
        title: Text(tr('No connection to “{0}”', [name])),
        content: NoConnection(error),
        actions: [
          cancelButton(context),
          if (edit != null)
            asksForTunnel(error)
                ? OtherButton(tr('Through an SSH server…'), () => Navigator.pop(context, 'far'))
                : OtherButton(tr('Edit'), () => Navigator.pop(context, 'edit')),
          MainButton(trust ? tr('Trust it and connect') : tr('Try again'), () => Navigator.pop(context, 'again')),
        ],
      ),
    );
    if (how == 'edit' || how == 'far') return edit!(far: how == 'far');
    if (how != 'again') return;
    if (trust) {
      try {
        await trustServer((saved?.target ?? target!)['ssh']! as Map, '${error['hint']}');
      } on CoreError catch (e) {
        if (home.mounted) fail(home, e.message);
        return;
      }
    }
  }
}
