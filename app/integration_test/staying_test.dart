// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

/// What the app is connected to stays so while it starts other programs: it
/// asks the Javas of the computer for their version. `STAYS`: for how many
/// seconds that is watched.
library;

import 'dart:async';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:integration_test/integration_test.dart';
import 'package:workbench/core.dart';
import 'package:workbench/main.dart';

import 'support.dart';

const _stays = int.fromEnvironment('STAYS', defaultValue: 5);

void main() {
  IntegrationTestWidgetsFlutterBinding.ensureInitialized();
  setUpAll(useOwnFolder);

  testWidgets('connections stay when Java was asked for', (t) async {
    await t.pumpWidget(const WorkbenchApp());
    await t.pumpUntilSettled();
    final server = await ServerSocket.bind(InternetAddress.loopbackIPv4, 0);
    addTearDown(server.close);
    server.listen((s) => s.listen(s.add, onError: (_) {}, onDone: s.destroy));
    final gone = <String>[];
    final heard = List.filled(20, 0);
    final all = [for (var i = 0; i < heard.length; i++) await Socket.connect(server.address, server.port)];
    for (final (i, s) in all.indexed) {
      s.listen((b) => heard[i] += b.length, onError: (e) => gone.add('$i: $e'), onDone: () => gone.add('$i: closed'));
      s.done.then((_) {}, onError: (e) => gone.add('$i, writing: $e')).ignore();
    }
    final begun = Stopwatch()..start();
    var said = 0, asked = 0;
    while (begun.elapsed.inSeconds < _stays) {
      if (asked < 12) {
        await Core.slow({'op': 'java'});
        asked++;
      }
      for (final s in all) {
        s.add([1]);
      }
      said++;
      for (var i = 0; i < 10; i++) {
        await t.pump(const Duration(milliseconds: 50));
      }
      expect(gone, isEmpty, reason: 'after ${begun.elapsed}, Java asked for $asked times');
    }
    await t.until('every answer', () => heard.every((n) => n == said), told: () => '$heard of $said');
    for (final s in all) {
      s.destroy();
    }
  });
}
