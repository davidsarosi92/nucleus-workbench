// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

/// What an app built on the workbench adds to it: `WorkbenchApp(extensions:
/// [...])`. All of it may be left as it is here, where it does nothing.
library;

import 'package:flutter/widgets.dart';

import 'events.dart';
import 'menus.dart';
import 'model.dart';
import 'settings.dart';

abstract class Extension {
  const Extension();

  /// Once, after the app has read its settings and before its pages are back.
  /// What it throws is told to the user; the app goes on.
  Future<void> start(AppState app) async {}

  /// The app ends, or its window is gone.
  void stop() {}

  /// An alert rang, or a scheduled job is over. Nothing waits for it. What it
  /// throws is told to the user and is in the log.
  Future<void> happened(AppState app, Event event) async {}

  /// Commands, by the menu they are added to: File, Query, Schema, Server,
  /// View, Result, or one of its own. Find anything… has them too. Asked anew
  /// whenever the app or its page in front changes.
  Map<String, List<Command>> commands(BuildContext context, AppState app) => const {};

  /// Pages of the settings, before the last one.
  List<Category> get settings => const [];

  /// Its texts in [language], by their English: for `tr`.
  Future<Map<String, String>> words(String language) async => const {};

  /// The user closed the window, which ends the app. True: not this time, the
  /// extension has put the window away and the app goes on. To end it all the
  /// same, as from a menu: `AppState.leave`, then `exit`.
  Future<bool> stays(AppState app) async => false;
}
