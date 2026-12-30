// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

/// Secrets of an extension, in the system's keychain beside the connections'
/// passwords: never in the app's own store, nor in what is exported.
library;

import 'core.dart';

class Secrets {
  /// [of] whom: each extension has its own name, and does not find another's.
  const Secrets(this.of);
  final String of;

  String _place(String name) => 'extension/$of/$name';

  /// null: there is none. Throws a [CoreError] where the keychain is not to be
  /// had, as when the user did not let the app at it.
  Future<String?> read(String name) async => await Core.slow({'op': 'secret', 'name': _place(name)}) as String?;

  /// An empty one is forgotten.
  Future<void> keep(String name, String secret) =>
      Core.slow({'op': 'set_secret', 'name': _place(name), 'secret': secret});

  Future<void> forget(String name) => keep(name, '');
}
