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
import 'finding.dart';
import 'main.dart';
import 'migrate.dart';
import 'migrations.dart';
import 'compare.dart';
import 'design.dart';
import 'dictionary.dart';
import 'diagram.dart';
import 'closing.dart';
import 'agents.dart';
import 'assistant.dart';
import 'model.dart';
import 'network.dart';
import 'notebook.dart';
import 'objects.dart';
import 'palette.dart';
import 'queries.dart';
import 'routines.dart';
import 'schedules.dart';
import 'server.dart';
import 'settings.dart';
import 'similar.dart';
import 'tour.dart';
import 'dashboard.dart';
import 'timed.dart';
import 'watch.dart';
import 'words.dart';

/// Null for `run`: not now.
typedef Command = ({String label, VoidCallback? run, SingleActivator? keys});

class Menus extends StatelessWidget {
  const Menus(this.app, {super.key, required this.child});
  final AppState app;
  final Widget child;

  static SingleActivator _keys(LogicalKeyboardKey k, {bool shift = false}) =>
      SingleActivator(k, meta: Platform.isMacOS, control: !Platform.isMacOS, shift: shift);

  /// Whatever can be done now, with the menu it is in.
  static List<({String menu, String label, VoidCallback run, SingleActivator? keys})> commands(
    BuildContext context,
    AppState app,
  ) {
    final m = Menus(app, child: const SizedBox());
    return [
      for (final e in {
        ...m._menus(context, app.active),
        'Workbench': [m._own(context)],
      }.entries)
        for (final i in e.value.expand((g) => g))
          if (i.run case final run? when i.label != tr('Find anything…'))
            (menu: e.key, label: i.label.replaceFirst('✓ ', ''), run: run, keys: i.keys),
    ];
  }

  /// The app's own: on macOS in the menu of its name, as is usual there.
  List<Command> _own(BuildContext context) => [
    if (hasAgents) (label: tr('AI agents…'), run: () => AgentsPage.show(context, app), keys: null),
    (label: tr('About and updates…'), run: () => SettingsPage.show(context, app, at: 'About'), keys: null),
    (label: tr('Settings…'), run: () => SettingsPage.show(context, app), keys: _keys(LogicalKeyboardKey.comma)),
  ];

  /// Groups, with lines between them; last in each what the extensions add.
  Map<String, List<List<Command>>> _menus(BuildContext context, Workspace? w) {
    final all = _base(context, w);
    for (final x in app.extensions) {
      for (final MapEntry(:key, :value) in x.commands(context, app).entries) {
        if (value.isNotEmpty) (all[key] ??= []).add(value);
      }
    }
    return all;
  }

  Map<String, List<List<Command>>> _base(BuildContext context, Workspace? w) {
    Command item(String label, VoidCallback run, {bool on = true, SingleActivator? keys}) =>
        (label: label, run: on ? run : null, keys: keys);
    final idle = w != null && !w.running;
    final result = w != null && w.hasResult && w.job == null;
    return {
      'File': [
        [
          item(tr('New connection…'), () => showConnectionForm(context, app), keys: _keys(LogicalKeyboardKey.keyN)),
          item(
            tr('Another page on this connection'),
            () => app.another(w!),
            on: w != null,
            keys: _keys(LogicalKeyboardKey.keyT),
          ),
          item(
            tr('Close this page'),
            () => closePage(context, app, w!),
            on: w != null,
            keys: _keys(LogicalKeyboardKey.keyW),
          ),
        ],
        if (hasFiles)
          [
            item(
              tr('Open an SQL file…'),
              () => openSql(context, app, w!),
              on: w != null,
              keys: _keys(LogicalKeyboardKey.keyO),
            ),
            item(tr('Save'), () => saveSql(context, app, w!), on: w != null, keys: _keys(LogicalKeyboardKey.keyS)),
            item(
              tr('Save as…'),
              () => saveSql(context, app, w!, as: true),
              on: w != null,
              keys: _keys(LogicalKeyboardKey.keyS, shift: true),
            ),
            item(tr('Close the file'), () => closeSql(context, app, w!), on: w?.file != null || w?.query != null),
          ],
        if (hasFiles)
          [
            item(tr('Import rows from a file…'), () => showImport(context, app, w!), on: w?.design != null),
            item(tr('Make a backup…'), () => showBackup(context, app, w!), on: w?.design != null),
            item(tr('Scheduled backups, exports and reports…'), () => TimedPage.show(context, app)),
            item(tr('Load a backup or run a file…'), () => showRunFile(context, app, w!), on: w != null),
          ],
        if (hasFiles)
          [
            item(tr('New notebook…'), () => NotebookPage.show(context, app, w!), on: w != null),
            item(tr('Open a notebook…'), () => NotebookPage.open(context, app, w!), on: w != null),
          ],
        [item(tr('Copy tables to another database…'), () => showMigrate(context, app, w!), on: w != null)],
        if (!Platform.isMacOS) _own(context),
      ],
      'Query': [
        [
          item(tr('Run'), () => w!.executeEditor(), on: idle),
          item(tr('Run all'), () => w!.executeAll(), on: idle, keys: _keys(LogicalKeyboardKey.keyR, shift: true)),
          item(tr('Keep up to date'), () => MoreMenu.tell(context, w!.follow()), on: idle && w.canLive),
          item(tr('Alert when a value changes…'), () => askWatch(context, app, w!), on: idle),
          item(tr('Put it on the dashboard…'), () => askTile(context, app, w!, w.chosenFilled()), on: idle),
          item(tr('Stop'), () => w!.stop(), on: w != null && (w.running || w.job != null)),
        ],
        [
          item(tr('Begin a transaction'), () => w!.execute('BEGIN'), on: idle && w.txn == 'idle'),
          item(tr('Commit'), () => w!.execute('COMMIT'), on: idle && w.txn == 'open'),
          item(tr('Rollback'), () => w!.execute('ROLLBACK'), on: idle && (w.txn == 'open' || w.txn == 'failed')),
        ],
        [
          item(
            tr('Keep as a query…'),
            () => showQueryForm(context, app, w!),
            on: w != null,
            keys: _keys(LogicalKeyboardKey.keyB),
          ),
        ],
        [
          item(tr('Ask AI…'), () => askAi(context, app, w!), on: w != null, keys: _keys(LogicalKeyboardKey.keyI)),
          item(tr('Find and replace'), () => w!.sql.open(), on: w != null, keys: _keys(LogicalKeyboardKey.keyF)),
          item(
            tr('Lay out the SQL'),
            () => w!.sql.layOut(),
            on: w != null,
            keys: _keys(LogicalKeyboardKey.keyL, shift: true),
          ),
        ],
        [
          item(tr('Explain'), () => MoreMenu.explain(context, w!, measure: false), on: idle && w.canExplain),
          item(tr('Run and measure'), () => MoreMenu.explain(context, w!, measure: true), on: idle && w.canMeasure),
          item(tr('Examine'), () => MoreMenu.tell(context, w!.examine()), on: idle && w.canCheck),
          item(tr('Rows alike…'), () => SimilarPage.show(context, app, w!), on: w?.hasVectors ?? false),
        ],
      ],
      'Schema': [
        [
          item(
            tr('Diagram'),
            () => DiagramPage.show(context, app, w!),
            on: w != null,
            keys: _keys(LogicalKeyboardKey.keyD),
          ),
          item(tr('Design a diagram…'), () => DesignerPage.show(context, app, w!), on: w?.design != null),
          item(tr('Compare with another schema…'), () => ComparePage.show(context, app, w!), on: w?.design != null),
          if (hasFiles) item(tr('Migrations…'), () => MigrationsPage.show(context, app, w!), on: w?.design != null),
          item(tr('Functions and triggers…'), () => RoutinesPage.show(context, app, w!), on: routinesOf(w) != null),
          item(tr('Schedules…'), () => SchedulesPage.show(context, app, w!), on: schedulesOf(w) != null),
          item(tr('New table…'), () => DesignPage.show(context, app, w!), on: w?.design != null),
          item(tr('Fill with test data…'), () => showSeed(context, app, w!), on: w?.design != null && !w!.readOnly),
          item(tr('Build a query…'), () => BuilderPage.show(context, app, w!), on: w != null),
          item(tr('Find in every table…'), () => FindPage.show(context, app, w!), on: w != null),
          item(tr('What the data means…'), () => DictionaryPage.show(context, w!), on: w != null),
        ],
        [
          for (final what in ['schema', 'database'])
            item(
              tr('New {0}…', [what]),
              () => createPlace(context, app, w!, what),
              on: w?.design?['create_$what'] == true,
            ),
        ],
        if (w != null && objectSorts(w).isNotEmpty)
          [
            for (final s in objectSorts(w))
              item(
                tr('New {0}…', [tr((s['word'] as String).toLowerCase())]),
                () => app.page(w, s['template'] as String),
              ),
          ],
        [item(tr('Read it again'), () => w!.reconnect(), on: idle)],
      ],
      'Server': [
        [
          item(
            tr('Load, sessions, users…'),
            () => ServerPage.show(context, app, w!),
            on: w?.canAdmin ?? false,
            keys: _keys(LogicalKeyboardKey.keyU, shift: true),
          ),
          item(tr('Network…'), () => NetworkPage.show(context, app)),
        ],
      ],
      'View': [
        [item(tr('Find anything…'), () => showPalette(context, app), keys: _keys(LogicalKeyboardKey.keyK))],
        [
          for (final (m, name) in [
            (ThemeMode.system, tr('As the system')),
            (ThemeMode.light, tr('Light')),
            (ThemeMode.dark, tr('Dark')),
          ])
            item(themeMode.value == m ? '✓ $name' : name, () => app.setTheme(m)),
        ],
        [
          item(
            app.veil ? '✓ ${tr('Hide what is about people')}' : tr('Hide what is about people'),
            () => app.setVeil(!app.veil),
          ),
        ],
        [
          item(tr('Dashboard'), () => DashboardPage.show(context, app, w!), on: w != null),
          item(tr('Alerts…'), () => WatchesPage.show(context, app)),
        ],
        [item(tr('Tour of nucleus'), () => Tour.start(app))],
      ],
      'Result': [
        [
          item(
            tr('Export…'),
            () => showExport(context, app, w!),
            on: result,
            keys: _keys(LogicalKeyboardKey.keyE, shift: true),
          ),
          item(
            tr('Quick export'),
            () => quickExport(context, app, w!),
            on: result,
            keys: _keys(LogicalKeyboardKey.keyE),
          ),
        ],
        [
          item(
            w != null && w.isChart(w.run) ? tr('Show it as rows') : tr('Show it as a chart'),
            () => w!.toggleChart(w.run!),
            on: result,
            keys: _keys(LogicalKeyboardKey.keyG, shift: true),
          ),
          item(
            w != null && w.isMap(w.run) ? tr('Show it as rows') : tr('Show it on a map'),
            () => w!.toggleMap(w.run!),
            on: result,
          ),
          item(
            tr('Find in the result'),
            () => w!.toggleFilter(w.run!),
            on: result,
            keys: _keys(LogicalKeyboardKey.keyF, shift: true),
          ),
          item(tr('Join it with others…'), () => showGather(context, app, w!), on: result),
          item(tr('Add a row'), () => addRow(context, w!), on: result),
          item(
            tr('Look over and save the changes…'),
            () => lookOver(context, w!, w.run!),
            on: result && w.editsOf(w.run) != null,
          ),
        ],
        [
          item(tr('Copy all with header'), () => copyResult(context, w!, header: true), on: result),
          item(tr('Copy all without header'), () => copyResult(context, w!, header: false), on: result),
        ],
        [
          item(
            w != null && w.pinned.contains(w.run) ? tr('Unpin') : tr('Pin: keep it beside the next'),
            () => w!.pin(w.run!),
            on: result,
          ),
          item(
            w?.beside == null ? tr('Show two side by side') : tr('Show only one'),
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
        PlatformMenuItem item(Command i) => PlatformMenuItem(label: i.label, onSelected: i.run, shortcut: i.keys);
        return PlatformMenuBar(
          menus: [
            PlatformMenu(
              label: 'nucleus workbench',
              menus: [
                const PlatformProvidedMenuItem(type: PlatformProvidedMenuItemType.about),
                PlatformMenuItemGroup(members: _own(context).map(item).toList()),
                const PlatformMenuItemGroup(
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
            PlatformMenu(
              label: tr('Window'),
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
