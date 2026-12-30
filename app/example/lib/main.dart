// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

// The workbench inside another app, which adds to it.

import 'package:material_ui/material_ui.dart';
import 'package:workbench/events.dart';
import 'package:workbench/extension.dart';
import 'package:workbench/main.dart';
import 'package:workbench/menus.dart';
import 'package:workbench/model.dart';
import 'package:workbench/report.dart';
import 'package:workbench/settings.dart';
import 'package:workbench/updates.dart';
import 'package:workbench/words.dart';

void main() => runApp(WorkbenchApp(extensions: [Sample()]));

/// A little of each that an extension can add.
class Sample extends Extension {
  bool started = false, keeps = false;
  int greeted = 0, asked = 0;
  final heard = <Event>[];
  ReportLook? look;

  @override
  Future<void> start(AppState app) async => started = true;

  @override
  void stop() => started = false;

  @override
  Future<void> happened(AppState app, Event event) async {
    heard.add(event);
    if (event.name == 'Trouble') throw 'the sample cannot tell it';
  }

  @override
  Map<String, List<Command>> commands(BuildContext context, AppState app) => {
    'View': [(label: tr('Greet…'), run: () => greeted++, keys: null)],
    'Sample': [(label: tr('Greet twice'), run: () => greeted += 2, keys: null)],
  };

  @override
  List<Category> get settings => [Category('Greetings', Icons.waving_hand_outlined, page: (_) => Text(tr('Greet…')))];

  @override
  Future<Map<String, String>> words(String language) async =>
      language == 'hu' ? const {'Greet…': 'Köszönés…', 'Greetings': 'Köszönések'} : const {};

  @override
  Future<ReportLook?> reportLook(AppState app, String connection) async => look;

  @override
  Channel? get channel =>
      const Channel(name: 'Sample', server: 'http://127.0.0.1:9', key: '00', page: 'http://127.0.0.1:9/{0}');

  @override
  Future<bool> stays(AppState app) async {
    asked++;
    return keeps;
  }
}
