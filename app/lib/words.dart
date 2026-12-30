// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

/// The app's words in the user's language. The English text is the key:
/// what a language lacks is shown in English.
library;

import 'dart:convert';

import 'package:flutter/widgets.dart';

import 'assets.dart';

/// The languages, each by its own name.
const languages = {
  'en': 'English',
  'de': 'Deutsch',
  'es': 'Español',
  'fr': 'Français',
  'it': 'Italiano',
  'hu': 'Magyar',
};

final language = ValueNotifier('en');
Map<String, String> _words = const {};
final _read = <String, Map<String, String>>{'en': const {}};

/// Where more texts come from, by language: what extensions say.
final moreWords = <Future<Map<String, String>> Function(String language)>[];

/// Speaks another language from now on.
Future<void> speak(String to) async {
  final known = languages.containsKey(to) ? to : 'en';
  var words = _read[known] ??= {
    for (final MapEntry(:key, :value)
        in (jsonDecode(await ours.loadString('assets/words/$known.json')) as Map<String, dynamic>).entries)
      key: value as String,
  };
  if (known != 'en') {
    for (final more in moreWords) {
      words = {...await more(known), ...words};
    }
  }
  _words = words;
  language.value = known;
  // Everything in sight is said anew, and keeps its state.
  void renew(Element e) {
    e
      ..markNeedsBuild()
      ..visitChildren(renew);
  }

  if (WidgetsBinding.instance.rootElement case final root?) renew(root);
}

/// A text that is also a name by which something is known: said with [tr]
/// where it is shown.
String word(String text) => text;

/// [text] in the user's language, `{0}` and those after it filled in. One
/// English word with two meanings is told apart by what follows a `§`.
String tr(String text, [List<Object?> values = const []]) {
  final own = _words[text] ?? text.split('§').first;
  if (values.isEmpty) return own;
  return own.replaceAllMapped(RegExp(r'\{(\d)\}'), (m) => '${values[int.parse(m[1]!)]}');
}
