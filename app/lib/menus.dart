// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

/// The menu bar: the system's on macOS, in the window elsewhere.
library;

import 'dart:io';

import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import 'connections.dart';
import 'editing.dart';
import 'export.dart';
import 'files.dart';
import 'main.dart';
import 'migrate.dart';
import 'compare.dart';
import 'design.dart';
import 'diagram.dart';
import 'closing.dart';
import 'agents.dart';
import 'model.dart';
import 'objects.dart';
import 'queries.dart';
import 'server.dart';
import 'settings.dart';
import 'tour.dart';

typedef _Item = ({String label, VoidCallback? run, SingleActivator? keys});

class Menus extends StatelessWidget {
  const Menus(this.app, {super.key, required this.child});
  final AppState app;
  final Widget child;

  static SingleActivator _keys(LogicalKeyboardKey k, {bool shift = false}) =>
      SingleActivator(k, meta: Platform.isMacOS, control: !Platform.isMacOS, shift: shift);

  /// Groups, with lines between them.
  Map<String, List<List<_Item>>> _menus(BuildContext context, Workspace? w) {
    _Item item(String label, VoidCallback run, {bool on = true, SingleActivator? keys}) =>
        (label: label, run: on ? run : null, keys: keys);
    final idle = w != null && !w.running;
    final result = w != null && w.hasResult && w.job == null;
    return {
      'File': [
        [
          item('New connection…', () => showConnectionForm(context, app), keys: _keys(LogicalKeyboardKey.keyN)),
          item(
            'Another page on this connection',
            () => app.another(w!),
            on: w != null,
            keys: _keys(LogicalKeyboardKey.keyT),
          ),
          item(
            'Close this page',
            () => closePage(context, app, w!),
            on: w != null,
            keys: _keys(LogicalKeyboardKey.keyW),
          ),
        ],
        if (hasFiles)
          [
            item(
              'Open an SQL file…',
              () => openSql(context, app, w!),
              on: w != null,
              keys: _keys(LogicalKeyboardKey.keyO),
            ),
            item('Save', () => saveSql(context, app, w!), on: w != null, keys: _keys(LogicalKeyboardKey.keyS)),
            item(
              'Save as…',
              () => saveSql(context, app, w!, as: true),
              on: w != null,
              keys: _keys(LogicalKeyboardKey.keyS, shift: true),
            ),
            item('Close the file', () => closeSql(context, app, w!), on: w?.file != null || w?.query != null),
          ],
        if (hasFiles)
          [
            item('Import rows from a file…', () => showImport(context, app, w!), on: w?.design != null),
            item('Make a backup…', () => showBackup(context, app, w!), on: w?.design != null),
            item('Load a backup or run a file…', () => showRunFile(context, app, w!), on: w != null),
          ],
        [item('Copy tables to another database…', () => showMigrate(context, app, w!), on: w != null)],
        if (hasAgents) [item('AI agents…', () => AgentsPage.show(context, app))],
        [item('Settings…', () => SettingsPage.show(context, app), keys: _keys(LogicalKeyboardKey.comma))],
      ],
      'Query': [
        [
          item('Run', () => w!.executeEditor(), on: idle),
          item('Run all', () => w!.executeAll(), on: idle, keys: _keys(LogicalKeyboardKey.keyR, shift: true)),
          item('Keep up to date', () => MoreMenu.tell(context, w!.follow()), on: idle && w.canLive),
          item('Stop', () => w!.stop(), on: w != null && (w.running || w.job != null)),
        ],
        [
          item('Begin a transaction', () => w!.execute('BEGIN'), on: idle && w.txn == 'idle'),
          item('Commit', () => w!.execute('COMMIT'), on: idle && w.txn == 'open'),
          item('Rollback', () => w!.execute('ROLLBACK'), on: idle && (w.txn == 'open' || w.txn == 'failed')),
        ],
        [
          item(
            'Keep as a query…',
            () => showQueryForm(context, app, w!),
            on: w != null,
            keys: _keys(LogicalKeyboardKey.keyB),
          ),
        ],
        [
          item('Find and replace', () => w!.sql.open(), on: w != null, keys: _keys(LogicalKeyboardKey.keyF)),
          item(
            'Lay out the SQL',
            () => w!.sql.layOut(),
            on: w != null,
            keys: _keys(LogicalKeyboardKey.keyL, shift: true),
          ),
        ],
        [
          item('Explain', () => MoreMenu.explain(context, w!, measure: false), on: idle && w.canExplain),
          item('Run and measure', () => MoreMenu.explain(context, w!, measure: true), on: idle && w.canMeasure),
          item('Examine', () => MoreMenu.tell(context, w!.examine()), on: idle && w.canCheck),
        ],
      ],
      'Schema': [
        [
          item(
            'Diagram',
            () => DiagramPage.show(context, app, w!),
            on: w != null,
            keys: _keys(LogicalKeyboardKey.keyD),
          ),
          item('Design a diagram…', () => DesignerPage.show(context, app, w!), on: w?.design != null),
          item('Compare with another schema…', () => ComparePage.show(context, app, w!), on: w?.design != null),
          item('New table…', () => DesignPage.show(context, app, w!), on: w?.design != null),
        ],
        [
          for (final what in ['schema', 'database'])
            item('New $what…', () => createPlace(context, app, w!, what), on: w?.design?['create_$what'] == true),
        ],
        if (w != null && objectSorts(w).isNotEmpty)
          [
            for (final s in objectSorts(w))
              item('New ${(s['word'] as String).toLowerCase()}…', () => app.page(w, s['template'] as String)),
          ],
        [item('Read it again', () => w!.reconnect(), on: idle)],
      ],
      'Server': [
        [
          item(
            'Load, sessions, users…',
            () => ServerPage.show(context, app, w!),
            on: w?.canAdmin ?? false,
            keys: _keys(LogicalKeyboardKey.keyU, shift: true),
          ),
        ],
      ],
      'View': [
        [
          for (final (m, name) in const [
            (ThemeMode.system, 'As the system'),
            (ThemeMode.light, 'Light'),
            (ThemeMode.dark, 'Dark'),
          ])
            item(themeMode.value == m ? '✓ $name' : name, () => app.setTheme(m)),
        ],
        [item('Tour of nucleus', () => Tour.start(app))],
      ],
      'Result': [
        [
          item(
            'Export…',
            () => showExport(context, app, w!),
            on: result,
            keys: _keys(LogicalKeyboardKey.keyE, shift: true),
          ),
          item('Quick export', () => quickExport(context, app, w!), on: result, keys: _keys(LogicalKeyboardKey.keyE)),
        ],
        [
          item(
            'Find in the result',
            () => w!.toggleFilter(w.run!),
            on: result,
            keys: _keys(LogicalKeyboardKey.keyF, shift: true),
          ),
          item('Add a row', () => addRow(context, w!), on: result),
          item(
            'Look over and save the changes…',
            () => lookOver(context, w!, w.run!),
            on: result && w.editsOf(w.run) != null,
          ),
        ],
        [
          item('Copy all with header', () => copyResult(context, w!, header: true), on: result),
          item('Copy all without header', () => copyResult(context, w!, header: false), on: result),
        ],
        [
          item(
            w != null && w.pinned.contains(w.run) ? 'Unpin' : 'Pin: keep it beside the next',
            () => w!.pin(w.run!),
            on: result,
          ),
          item(
            w?.beside == null ? 'Show two side by side' : 'Show only one',
            () => w!.beside == null ? w.place(w.run!, first: false) : w.leave(w.beside!),
            on: result && w.results.length > 1,
          ),
        ],
      ],
    };
  }

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: Listenable.merge([app, app.active]),
    builder: (context, _) {
      final menus = _menus(context, app.active);
      if (Platform.isMacOS) {
        PlatformMenuItem item(_Item i) => PlatformMenuItem(label: i.label, onSelected: i.run, shortcut: i.keys);
        return PlatformMenuBar(
          menus: [
            const PlatformMenu(
              label: 'nucleus workbench',
              menus: [
                PlatformProvidedMenuItem(type: PlatformProvidedMenuItemType.about),
                PlatformMenuItemGroup(
                  members: [
                    PlatformProvidedMenuItem(type: PlatformProvidedMenuItemType.hide),
                    PlatformProvidedMenuItem(type: PlatformProvidedMenuItemType.quit),
                  ],
                ),
              ],
            ),
            for (final m in menus.entries)
              PlatformMenu(
                label: m.key,
                menus: [for (final g in m.value) PlatformMenuItemGroup(members: g.map(item).toList())],
              ),
            const PlatformMenu(
              label: 'Window',
              menus: [
                PlatformProvidedMenuItem(type: PlatformProvidedMenuItemType.minimizeWindow),
                PlatformProvidedMenuItem(type: PlatformProvidedMenuItemType.zoomWindow),
                PlatformProvidedMenuItem(type: PlatformProvidedMenuItemType.toggleFullScreen),
              ],
            ),
          ],
          child: child,
        );
      }
      if (!hasFiles) return child;
      return CallbackShortcuts(
        bindings: {
          for (final i in menus.values.expand((g) => g).expand((g) => g))
            if ((i.keys, i.run) case (final k?, final f?)) k: f,
        },
        child: Column(
          children: [
            Row(
              children: [
                Expanded(
                  child: MenuBar(
                    children: [
                      for (final m in menus.entries)
                        SubmenuButton(
                          menuChildren: [
                            for (final (n, g) in m.value.indexed) ...[
                              if (n > 0) const Divider(height: 1),
                              for (final i in g)
                                MenuItemButton(onPressed: i.run, shortcut: i.keys, child: Text(i.label)),
                            ],
                          ],
                          child: Text(m.key),
                        ),
                    ],
                  ),
                ),
              ],
            ),
            Expanded(child: child),
          ],
        ),
      );
    },
  );
}
