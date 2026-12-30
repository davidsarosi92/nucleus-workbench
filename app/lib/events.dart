// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

/// What happens by itself, while nobody may be looking: told to extensions.
library;

sealed class Event {
  const Event({
    required this.at,
    required this.name,
    required this.connection,
    required this.text,
    required this.failed,
  });

  final DateTime at;

  /// The alert's or the job's, as the user named it.
  final String name;

  /// The page's it belongs to.
  final String connection;

  /// What happened, in the user's language. What is about people is hidden in
  /// it while the user has it hidden.
  final String text;

  /// An alert that cannot be asked any more; a job that was not done.
  final bool failed;
}

/// An alert: its value is past its limit, told once until that is over.
class Rang extends Event {
  const Rang({
    required super.at,
    required super.name,
    required super.connection,
    required super.text,
    required super.failed,
    required this.personal,
  });

  /// The value is about people, whether it is hidden now or not: to be thought
  /// of before [text] leaves this computer.
  final bool personal;
}

/// A scheduled backup, export or report was made, or could not be.
class Made extends Event {
  const Made({
    required super.at,
    required super.name,
    required super.connection,
    required super.text,
    required super.failed,
    this.file,
  });

  /// Null: it failed.
  final String? file;
}
