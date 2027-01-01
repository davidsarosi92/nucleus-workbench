// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

import 'dart:async';
import 'dart:io';
import 'dart:ui' show AppExitResponse;

import 'package:flutter/services.dart' show MethodChannel;
import 'package:material_ui/material_ui.dart';

import 'closing.dart';
import 'compare.dart';
import 'connections.dart';
import 'agents.dart';
import 'assistant.dart';
import 'core.dart';
import 'design.dart';
import 'diagram.dart';
import 'editor.dart';
import 'editing.dart';
import 'export.dart';
import 'extension.dart';
import 'files.dart';
import 'finding.dart';
import 'grid.dart';
import 'log_panel.dart';
import 'marks.dart';
import 'map.dart';
import 'menus.dart';
import 'migrate.dart';
import 'migrations.dart';
import 'model.dart';
import 'notebook.dart';
import 'plan.dart';
import 'queries.dart';
import 'palette.dart';
import 'reaching.dart';
import 'result_chart.dart';
import 'results.dart';
import 'routines.dart';
import 'schedules.dart';
import 'server.dart';
import 'settings.dart';
import 'status_bar.dart';
import 'tables.dart';
import 'tour.dart';
import 'updates.dart';
import 'watch.dart';
import 'words.dart';
import 'ui.dart';

void main() => runApp(const WorkbenchApp());

class WorkbenchApp extends StatelessWidget {
  const WorkbenchApp({this.extensions = const [], super.key});
  final List<Extension> extensions;

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: Listenable.merge([themeMode, language]),
    builder: (_, _) => MaterialApp(
      title: 'nucleus workbench',
      debugShowCheckedModeBanner: false,
      theme: workbenchTheme(Brightness.light),
      darkTheme: workbenchTheme(Brightness.dark),
      themeMode: themeMode.value,
      locale: Locale(language.value),
      supportedLocales: [for (final l in languages.keys) Locale(l)],
      localizationsDelegates: GlobalMaterialLocalizations.delegates,
      home: Home(extensions: extensions),
    ),
  );
}

class Home extends StatefulWidget {
  const Home({this.extensions = const [], super.key});
  final List<Extension> extensions;

  @override
  State<Home> createState() => HomeState();
}

class HomeState extends State<Home> {
  late final app = AppState(extensions: widget.extensions);
  late final AppLifecycleListener _life;
  bool _leaving = false;

  /// macOS says here that the window is to be closed; elsewhere that is asked
  /// as the app's end.
  static const _window = MethodChannel('workbench/window');

  /// The window is to be closed: does an extension keep the app?
  Future<bool> stays() async {
    for (final x in app.extensions) {
      try {
        if (await x.stays(app)) return true;
      } catch (_) {
        // One that fails keeps nobody in.
      }
    }
    return false;
  }

  /// May the app end? Asked before it does.
  Future<AppExitResponse> leave() async {
    if (_leaving) return AppExitResponse.cancel;
    _leaving = true;
    try {
      if (mounted && await closeAll(context, app)) return AppExitResponse.exit;
      app.leaving = false;
      return AppExitResponse.cancel;
    } finally {
      _leaving = false;
    }
  }

  @override
  void initState() {
    super.initState();
    _life = AppLifecycleListener(
      onExitRequested: () async => !Platform.isMacOS && await stays() ? AppExitResponse.cancel : await leave(),
      onHide: app.keepPages,
    );
    _window.setMethodCallHandler((call) async => call.method == 'close' && await stays());
    app.leave = () async => await leave() == AppExitResponse.exit;
    app.tell = (text) => mounted ? say(context, text) : null;
    app.fail = (why) => mounted ? fail(context, why) : null;
    app.compare = (to, like) => mounted ? ComparePage.show(context, app, to, like: like) : null;
    app.ask = (title, text, go, loses) async {
      if (!mounted) return false;
      final yes = await showDialog<bool>(
        context: context,
        builder: (context) => AlertDialog(
          scrollable: true,
          title: Text(title),
          content: SelectableText(text),
          actions: [
            cancelButton(context),
            MainButton(go, () => Navigator.pop(context, true), loses: loses),
          ],
        ),
      );
      return yes == true;
    };
    _start();
  }

  Future<void> _start() async {
    moreWords.addAll(app.extensions.map((x) => x.words));
    await app.load();
    for (final x in app.extensions) {
      if (!mounted) return;
      try {
        await x.start(app);
      } catch (e) {
        app.fail?.call('$e');
      }
    }
    if (mounted) await app.restore();
    if (mounted) unawaited(app.updates.start());
    unawaited(app.simulation.sweep());
    // For development: WORKBENCH_URL=nucleus://user:password@host:port/database
    final url = Uri.tryParse(Platform.environment['WORKBENCH_URL'] ?? '');
    if (!mounted || url == null || url.scheme != 'nucleus' || url.host.isEmpty) return;
    final [user, ...rest] = url.userInfo.split(':').map(Uri.decodeComponent).toList();
    final target = {
      'driver': 'nucleus',
      'host': url.host,
      'port': url.hasPort ? url.port : 20035,
      'user': user,
      'password': rest.join(':'),
      'database': url.pathSegments.firstOrNull ?? 'nucleus',
    };
    final w = app.connect(app.nameOf(target), target: target);
    // And WORKBENCH_SQL=/a/file.sql, open on its page.
    final file = Platform.environment['WORKBENCH_SQL'] ?? '';
    if (file.isNotEmpty) await openSqlAt(context, app, w, file);
  }

  @override
  void dispose() {
    _window.setMethodCallHandler(null);
    moreWords.clear();
    for (final x in app.extensions) {
      x.stop();
    }
    _life.dispose();
    app.dispose();
    super.dispose();
  }

  /// The open connections, on a phone: a tab strip needs more room.
  void _choose() => showModalBottomSheet<void>(
    context: context,
    showDragHandle: true,
    builder: (context) => SafeArea(
      child: ListView(
        shrinkWrap: true,
        children: [
          for (final w in app.open)
            ListTile(
              leading: Row(
                mainAxisSize: MainAxisSize.min,
                spacing: 10,
                children: [LinkDot(w), DbMark(w.target, size: 20)],
              ),
              title: Text(w.title),
              selected: w == app.active,
              trailing: IconButton(
                tooltip: tr('Close'),
                icon: const Icon(Icons.close),
                onPressed: () {
                  Navigator.pop(context);
                  closePage(this.context, app, w);
                },
              ),
              onTap: () {
                Navigator.pop(context);
                app.show(w);
              },
            ),
          ListTile(
            leading: const Icon(Icons.add),
            title: Text(tr('Connections')),
            onTap: () {
              Navigator.pop(context);
              app.show(null);
            },
          ),
        ],
      ),
    ),
  );

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: app,
    builder: (context, _) {
      final touch = small(context);
      final active = app.active;
      return Scaffold(
        appBar: touch
            ? AppBar(
                toolbarHeight: 52,
                titleSpacing: 8,
                title: app.open.isEmpty
                    ? Padding(padding: EdgeInsets.only(left: 8), child: Text(tr('Connections')))
                    : TextButton(
                        onPressed: _choose,
                        child: Row(
                          mainAxisSize: MainAxisSize.min,
                          children: [
                            if (active != null) ...[DbMark(active.target, size: 20), const SizedBox(width: 8)],
                            Flexible(
                              child: Text(
                                active?.title ?? tr('Connections'),
                                overflow: TextOverflow.ellipsis,
                                style: const TextStyle(fontSize: 16),
                              ),
                            ),
                            const Icon(Icons.arrow_drop_down),
                          ],
                        ),
                      ),
                actions: [
                  if (active != null) ...[
                    // The bar is no higher and no wider for larger letters.
                    MediaQuery.withClampedTextScaling(maxScaleFactor: 1.2, child: RunButton(app, active)),
                    MoreMenu(app, active, whole: true),
                  ],
                  const SizedBox(width: 4),
                ],
              )
            : null,
        body: SafeArea(
          bottom: false,
          child: Menus(
            app,
            child: Column(
              children: [
                if (!touch) _Tabs(app),
                AgentsBar(app),
                WatchesBar(app),
                UpdateBar(app),
                Expanded(
                  // All kept, so each is found as it was left.
                  child: IndexedStack(
                    index: active == null ? 0 : app.open.indexOf(active) + 1,
                    children: [
                      ConnectionsPage(app),
                      for (final w in app.open) WorkspaceView(app, w, key: ObjectKey(w)),
                    ],
                  ),
                ),
              ],
            ),
          ),
        ),
      );
    },
  );
}

class LinkDot extends StatelessWidget {
  const LinkDot(this.w, {super.key});
  final Workspace w;

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: w,
    builder: (context, _) => w.live
        ? Icon(Icons.sensors, size: 14, color: Theme.of(context).colorScheme.primary)
        : w.working && !w.stalled
        ? const SizedBox.square(dimension: 9, child: CircularProgressIndicator(strokeWidth: 2))
        : Icon(
            Icons.circle,
            size: 9,
            color: switch (w.linkState) {
              'ready' => const Color(0xFF2DA44E),
              'busy' || 'connecting' => const Color(0xFFD29922),
              'asleep' => Theme.of(context).colorScheme.outline,
              _ => Theme.of(context).colorScheme.error,
            },
          ),
  );
}

/// Runs what is selected, or the statement at the caret; beside it, all.
class RunButton extends StatelessWidget {
  const RunButton(this.app, this.w, {super.key});
  final AppState app;
  final Workspace w;

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: Listenable.merge([w, w.sql]),
    builder: (context, _) {
      final what = w.selected
          ? tr('what is selected')
          : app.runsAll
          ? tr('all statements')
          : tr('the statement at the cursor');
      return Row(
        mainAxisSize: MainAxisSize.min,
        children: [
          Tooltip(
            message: tr('Runs {0}', [what]),
            child: FilledButton.icon(
              onPressed: w.running ? null : w.executeEditor,
              icon: const Icon(Icons.play_arrow, size: 18),
              label: Text(w.selected ? tr('Run selected') : tr('Run')),
            ),
          ),
          PopupMenuButton<VoidCallback>(
            tooltip: tr('What to run'),
            enabled: !w.running,
            icon: const Icon(Icons.arrow_drop_down, size: 20),
            onSelected: (f) => f(),
            itemBuilder: (_) => [
              PopupMenuItem(value: w.executeAll, child: Text(tr('Run all, each with its result'))),
              const PopupMenuDivider(),
              for (final (all, name) in [(false, tr('the statement at the cursor')), (true, tr('all statements'))])
                CheckedPopupMenuItem(
                  checked: app.runsAll == all,
                  value: () => app.setRunsAll(all),
                  child: Text(tr('With nothing selected: {0}', [name])),
                ),
            ],
          ),
        ],
      );
    },
  );
}

/// How it would run, pages, and queries about the database.
class MoreMenu extends StatelessWidget {
  const MoreMenu(this.app, this.w, {this.whole = false, super.key});
  final AppState app;
  final Workspace w;

  /// With what is the whole app's: on a phone there is no other place.
  final bool whole;

  /// Says why something could not be done, if so.
  static void tell(BuildContext context, String? why) {
    if (why != null) fail(context, why);
  }

  static void explain(BuildContext context, Workspace w, {required bool measure}) =>
      tell(context, w.explain(measure: measure));

  @override
  Widget build(BuildContext context) => PopupMenuButton<VoidCallback>(
    tooltip: tr('More'),
    onSelected: (f) => f(),
    itemBuilder: (_) => [
      PopupMenuItem(value: () => app.another(w), child: Text(tr('Another page on this connection'))),
      PopupMenuItem(enabled: !w.running, value: w.executeAll, child: Text(tr('Run all'))),
      PopupMenuItem(value: () => showQueryForm(context, app, w), child: Text(tr('Keep as a query…'))),
      PopupMenuItem(
        value: () {
          w.sql.open();
        },
        child: Text(tr('Find and replace')),
      ),
      PopupMenuItem(value: w.sql.layOut, child: Text(tr('Lay out the SQL'))),
      if (w.canLive)
        PopupMenuItem(enabled: !w.running, value: () => tell(context, w.follow()), child: Text(tr('Keep up to date'))),
      if (w.canExplain)
        PopupMenuItem(
          enabled: !w.running,
          value: () => explain(context, w, measure: false),
          child: Text(tr('Explain')),
        ),
      if (w.canMeasure)
        PopupMenuItem(
          enabled: !w.running,
          value: () => explain(context, w, measure: true),
          child: Text(tr('Run and measure')),
        ),
      if (w.canCheck)
        PopupMenuItem(enabled: !w.running, value: () => tell(context, w.examine()), child: Text(tr('Examine'))),
      const PopupMenuDivider(),
      PopupMenuItem(
        enabled: w.hasResult,
        value: () => copyResult(context, w, header: true),
        child: Text(tr('Copy result with header')),
      ),
      PopupMenuItem(
        enabled: w.hasResult,
        value: () => copyResult(context, w, header: false),
        child: Text(tr('Copy result without header')),
      ),
      PopupMenuItem(
        enabled: w.hasResult && w.job == null,
        value: () => w.toggleChart(w.run!),
        child: Text(w.isChart(w.run) ? tr('Show it as rows') : tr('Show it as a chart')),
      ),
      PopupMenuItem(
        enabled: w.hasResult && w.job == null,
        value: () => w.toggleMap(w.run!),
        child: Text(w.isMap(w.run) ? tr('Show it as rows') : tr('Show it on a map')),
      ),
      PopupMenuItem(
        enabled: w.hasResult && w.job == null,
        value: () => w.toggleFilter(w.run!),
        child: Text(tr('Find in the result')),
      ),
      PopupMenuItem(
        enabled: w.hasResult && w.job == null,
        value: () => addRow(context, w),
        child: Text(tr('Add a row')),
      ),
      if (w.txn == 'idle')
        PopupMenuItem(enabled: !w.running, value: () => w.execute('BEGIN'), child: Text(tr('Begin a transaction'))),
      if (w.canAdmin)
        PopupMenuItem(value: () => ServerPage.show(context, app, w), child: Text(tr('Server: load, sessions, users…'))),
      PopupMenuItem(value: () => BuilderPage.show(context, app, w), child: Text(tr('Build a query…'))),
      PopupMenuItem(value: () => FindPage.show(context, app, w), child: Text(tr('Find in every table…'))),
      PopupMenuItem(value: () => DiagramPage.show(context, app, w), child: Text(tr('Diagram'))),
      if (w.design != null)
        PopupMenuItem(value: () => DesignerPage.show(context, app, w), child: Text(tr('Design a diagram…'))),
      if (routinesOf(w) != null)
        PopupMenuItem(value: () => RoutinesPage.show(context, app, w), child: Text(tr('Functions and triggers…'))),
      if (schedulesOf(w) != null)
        PopupMenuItem(value: () => SchedulesPage.show(context, app, w), child: Text(tr('Schedules…'))),
      if (w.design != null) PopupMenuItem(value: () => DesignPage.show(context, app, w), child: Text(tr('New table…'))),
      if (w.design != null)
        PopupMenuItem(value: () => ComparePage.show(context, app, w), child: Text(tr('Compare with another schema…'))),
      if (hasFiles && w.design != null)
        PopupMenuItem(value: () => MigrationsPage.show(context, app, w), child: Text(tr('Migrations…'))),
      PopupMenuItem(value: () => showMigrate(context, app, w), child: Text(tr('Copy tables to another database…'))),
      if (hasFiles) ...[
        const PopupMenuDivider(),
        PopupMenuItem(value: () => NotebookPage.show(context, app, w), child: Text(tr('New notebook…'))),
        PopupMenuItem(value: () => NotebookPage.open(context, app, w), child: Text(tr('Open a notebook…'))),
        const PopupMenuDivider(),
        PopupMenuItem(value: () => openSql(context, app, w), child: Text(tr('Open an SQL file…'))),
        PopupMenuItem(value: () => saveSql(context, app, w), child: Text(tr('Save the SQL'))),
        if (w.file != null || w.query != null)
          PopupMenuItem(value: () => closeSql(context, app, w), child: Text(tr('Close the file'))),
        if (w.design != null)
          PopupMenuItem(value: () => showImport(context, app, w), child: Text(tr('Import rows from a file…'))),
        if (w.design != null)
          PopupMenuItem(value: () => showBackup(context, app, w), child: Text(tr('Make a backup…'))),
        PopupMenuItem(value: () => showRunFile(context, app, w), child: Text(tr('Load a backup or run a file…'))),
      ],
      if (whole) ...[
        const PopupMenuDivider(),
        if (hasAgents) PopupMenuItem(value: () => AgentsPage.show(context, app), child: Text(tr('AI agents'))),
        PopupMenuItem(value: () => SettingsPage.show(context, app), child: Text(tr('Settings'))),
      ],
      if (w.views.isNotEmpty) const PopupMenuDivider(),
      for (final v in w.views) PopupMenuItem(enabled: !w.running, value: () => w.execute(v.sql), child: Text(v.name)),
    ],
  );
}

/// What can be done with the statement; under the tabs, as it is the page's.
class _Toolbar extends StatelessWidget {
  const _Toolbar(this.app, this.w, {this.narrow = false});
  final AppState app;
  final Workspace w;

  /// Run and the menu are in the bar above.
  final bool narrow;

  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsets.fromLTRB(8, 6, 8, 2),
    child: Row(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Expanded(
          // In as many lines as the window's width needs.
          child: Wrap(
            spacing: 4,
            runSpacing: 4,
            crossAxisAlignment: WrapCrossAlignment.center,
            children: [
              if (!narrow) RunButton(app, w),
              if (w.canExplain)
                TextButton(
                  onPressed: w.running ? null : () => MoreMenu.explain(context, w, measure: false),
                  child: Text(tr('Explain')),
                ),
              if (w.canMeasure)
                TextButton(
                  onPressed: w.running ? null : () => MoreMenu.explain(context, w, measure: true),
                  child: Text(tr('Run and measure')),
                ),
              if (w.canCheck)
                Tooltip(
                  message: tr('What would make the query better'),
                  child: TextButton(
                    onPressed: w.running ? null : () => MoreMenu.tell(context, w.examine()),
                    child: Text(tr('Examine')),
                  ),
                ),
              if (w.canLive)
                Tooltip(
                  message: tr('Runs the query and keeps its result up to date'),
                  child: TextButton.icon(
                    onPressed: w.running ? null : () => MoreMenu.tell(context, w.follow()),
                    icon: const Icon(Icons.sensors, size: 16),
                    label: Text(tr('Live')),
                  ),
                ),
            ],
          ),
        ),
        if (app.assistant.on)
          IconButton(
            tooltip: tr('Ask AI for a query'),
            icon: const Icon(Icons.auto_awesome_outlined, size: 18),
            onPressed: () => askAi(context, app, w),
          ),
        if (!narrow) ...[
          IconButton(
            tooltip: tr('Keep as a query, to run it again'),
            icon: const Icon(Icons.bookmark_add_outlined, size: 18),
            onPressed: () => showQueryForm(context, app, w),
          ),
          IconButton(
            tooltip: tr('Another page on this connection: runs on its own'),
            icon: const Icon(Icons.add_to_photos_outlined, size: 18),
            onPressed: () => app.another(w),
          ),
          MoreMenu(app, w),
        ],
      ],
    ),
  );
}

/// The result at once in a file, by the settings, or on the clipboard.
class _ResultButtons extends StatelessWidget {
  const _ResultButtons(this.app, this.w);
  final AppState app;
  final Workspace w;

  @override
  Widget build(BuildContext context) {
    final on = w.job == null;
    Widget button(String text, String tip, VoidCallback run) => Tooltip(
      message: tip,
      child: TextButton(
        style: TextButton.styleFrom(
          padding: const EdgeInsets.symmetric(horizontal: 8),
          minimumSize: const Size(0, 26),
          textStyle: const TextStyle(fontSize: 12),
          tapTargetSize: MaterialTapTargetSize.shrinkWrap,
        ),
        onPressed: on ? run : null,
        child: Text(text),
      ),
    );
    final to = tr('to {0}, as the settings say', [app.export.folder]);
    return Row(
      children: [
        for (final (kind, name) in [('csv', 'CSV'), ('xlsx', 'XLSX'), ('json', 'JSON'), ('sql', 'SQL')])
          button(name, tr('Export {0}', [to]), () => quickExport(context, app, w, kind: kind)),
        PopupMenuButton<bool>(
          tooltip: tr('Copy the result'),
          enabled: on,
          icon: const Icon(Icons.copy, size: 15),
          onSelected: (header) => copyResult(context, w, header: header),
          itemBuilder: (_) => [
            PopupMenuItem(value: true, child: Text(tr('Copy with header'))),
            PopupMenuItem(value: false, child: Text(tr('Copy without header'))),
          ],
        ),
        button(tr('Export…'), tr('Choose how and where'), () => showExport(context, app, w)),
        IconButton(
          tooltip: tr('Join it with others: as a table of a scratch database'),
          visualDensity: VisualDensity.compact,
          icon: const Icon(Icons.join_inner, size: 17),
          onPressed: on ? () => showGather(context, app, w) : null,
        ),
        IconButton(
          tooltip: tr('Add a row'),
          visualDensity: VisualDensity.compact,
          icon: const Icon(Icons.playlist_add, size: 17),
          onPressed: on ? () => addRow(context, w) : null,
        ),
        IconButton(
          tooltip: w.isChart(w.run) ? tr('Show it as rows') : tr('Show it as a chart'),
          visualDensity: VisualDensity.compact,
          isSelected: w.isChart(w.run),
          icon: const Icon(Icons.insert_chart_outlined, size: 16),
          selectedIcon: const Icon(Icons.insert_chart, size: 16),
          onPressed: on ? () => w.toggleChart(w.run!) : null,
        ),
        IconButton(
          tooltip: w.isMap(w.run) ? tr('Show it as rows') : tr('Show it on a map'),
          visualDensity: VisualDensity.compact,
          isSelected: w.isMap(w.run),
          icon: const Icon(Icons.map_outlined, size: 16),
          selectedIcon: const Icon(Icons.map, size: 16),
          onPressed: on ? () => w.toggleMap(w.run!) : null,
        ),
        IconButton(
          tooltip: tr('Find in the result, show only some rows'),
          visualDensity: VisualDensity.compact,
          isSelected: w.filtering.contains(w.run),
          icon: const Icon(Icons.filter_alt_outlined, size: 15),
          selectedIcon: const Icon(Icons.filter_alt, size: 15),
          onPressed: on ? () => w.toggleFilter(w.run!) : null,
        ),
        IconButton(
          tooltip: w.pinned.contains(w.run)
              ? tr('Unpin: the next run replaces it')
              : tr('Pin: keep it beside the next result'),
          visualDensity: VisualDensity.compact,
          icon: Icon(w.pinned.contains(w.run) ? Icons.push_pin : Icons.push_pin_outlined, size: 15),
          onPressed: on ? () => w.pin(w.run!) : null,
        ),
        const SizedBox(width: 4),
      ],
    );
  }
}

class _Tabs extends StatelessWidget {
  const _Tabs(this.app);
  final AppState app;

  @override
  Widget build(BuildContext context) {
    final c = Theme.of(context).colorScheme;
    Widget tab({required bool on, required VoidCallback onTap, required List<Widget> children, Color? mark}) => InkWell(
      onTap: onTap,
      child: Container(
        height: 38,
        padding: const EdgeInsets.symmetric(horizontal: 12),
        decoration: BoxDecoration(
          color: on ? c.surface : null,
          border: Border(
            top: BorderSide(width: 3, color: mark ?? Colors.transparent),
            bottom: BorderSide(width: 2, color: on ? c.primary : Colors.transparent),
          ),
        ),
        child: Row(mainAxisSize: MainAxisSize.min, children: children),
      ),
    );
    return Material(
      color: c.surfaceContainer,
      child: Row(
        children: [
          Expanded(
            child: SingleChildScrollView(
              scrollDirection: Axis.horizontal,
              child: Row(
                children: [
                  Tooltip(
                    message: tr('Connections'),
                    child: tab(
                      on: app.active == null,
                      onTap: () => app.show(null),
                      children: const [Icon(Icons.dns_outlined, size: 17)],
                    ),
                  ),
                  for (final w in app.open)
                    tab(
                      on: w == app.active,
                      onTap: () => app.show(w),
                      mark: markColour(w.mark),
                      children: [
                        LinkDot(w),
                        const SizedBox(width: 8),
                        DbMark(w.target),
                        const SizedBox(width: 6),
                        ConstrainedBox(
                          constraints: const BoxConstraints(maxWidth: 220),
                          child: Tooltip(
                            message: w.target == null ? w.title : '${w.title}\n${SavedConnection.addressOf(w.target!)}',
                            child: ListenableBuilder(
                              listenable: Listenable.merge([w, w.sql]),
                              builder: (_, _) =>
                                  Text(w.label, overflow: TextOverflow.ellipsis, style: const TextStyle(fontSize: 13)),
                            ),
                          ),
                        ),
                        const SizedBox(width: 4),
                        InkResponse(
                          radius: 12,
                          onTap: () => closePage(context, app, w),
                          child: Tooltip(
                            message: tr('Close'),
                            child: Padding(padding: EdgeInsets.all(3), child: Icon(Icons.close, size: 14)),
                          ),
                        ),
                      ],
                    ),
                ],
              ),
            ),
          ),
          // The app's, not a page's: beside the tabs, on every one of them.
          IconButton(
            tooltip: tr('Find anything'),
            visualDensity: VisualDensity.compact,
            icon: const Icon(Icons.search, size: 18),
            onPressed: () => showPalette(context, app),
          ),
          if (hasAgents)
            IconButton(
              tooltip: tr('AI agents'),
              visualDensity: VisualDensity.compact,
              icon: const Icon(Icons.smart_toy_outlined, size: 18),
              onPressed: () => AgentsPage.show(context, app),
            ),
          ListenableBuilder(
            listenable: app.watches,
            builder: (context, _) => app.watches.all.isEmpty
                ? const SizedBox.shrink()
                : IconButton(
                    tooltip: tr('Alerts'),
                    visualDensity: VisualDensity.compact,
                    icon: const Icon(Icons.notifications_none, size: 18),
                    onPressed: () => WatchesPage.show(context, app),
                  ),
          ),
          IconButton(
            tooltip: tr('Settings'),
            visualDensity: VisualDensity.compact,
            icon: const Icon(Icons.settings_outlined, size: 18),
            onPressed: () => SettingsPage.show(context, app),
          ),
          const SizedBox(width: 4),
        ],
      ),
    );
  }
}

/// One connection: its tables, editor, result and log.
class WorkspaceView extends StatefulWidget {
  const WorkspaceView(this.app, this.w, {super.key});
  final AppState app;
  final Workspace w;

  @override
  State<WorkspaceView> createState() => WorkspaceViewState();
}

class WorkspaceViewState extends State<WorkspaceView> {
  int _tab = 1;
  bool _log = false;
  double _split = 0.4;
  late int? _run = w.run;
  late int _refused = w.refused;

  Workspace get w => widget.w;

  /// Shows a phone's part (tables, query, result, log), or a desktop's log.
  void show(int tab) => setState(() {
    _tab = tab;
    if (tab > 1) _log = tab == 3;
  });

  @override
  void initState() {
    super.initState();
    w.addListener(_changed);
  }

  @override
  void dispose() {
    w.removeListener(_changed);
    super.dispose();
  }

  /// A new statement: its result is what the user waits for.
  void _changed() {
    if (w.refused != _refused) {
      _refused = w.refused;
      if (_tab != 1 && small(context)) show(1); // where the values are given
    }
    if (w.run == _run) return;
    _run = w.run;
    show(2);
  }

  Widget _side(bool touch) => SidePanel(widget.app, w, touch: touch, onOpen: () => show(1), tables: _tables(touch));

  Widget _tables(bool touch) => TablesPanel(
    widget.app,
    w,
    touch: touch,
    onShow: (t) => w.execute('SELECT * FROM ${t.sql}'),
    onBranch: (b) => widget.app.another(w, branch: b),
  );

  Widget _editor(bool touch) => Column(
    children: [
      if (touch && MediaQuery.sizeOf(context).height >= 500) _Toolbar(widget.app, w, narrow: true),
      if (touch && w.tour != null) TourCard(w),
      if (w.offer != null) OfferBar(widget.app, w),
      Expanded(
        child: LayoutBuilder(
          builder: (context, box) => Column(
            children: [
              // A form on a phone: over what it is for, away from the keyboard.
              if (touch && w.params.isNotEmpty) ParamsForm(w, most: box.maxHeight * 0.55, touch: true),
              Expanded(
                child: SqlEditor(controller: w.sql, conn: w.conn, onRun: w.executeEditor, run: w.run, touch: touch),
              ),
              if (!touch && w.params.isNotEmpty) ParamsForm(w, most: box.maxHeight * 0.55, touch: false),
            ],
          ),
        ),
      ),
    ],
  );

  /// Adds a statement to the editor's.
  void _use(String sql, bool touch) {
    w.addStatement(sql);
    if (touch) show(1);
  }

  Widget _logView(bool touch) => ListenableBuilder(
    listenable: widget.app,
    builder: (_, _) => LogPanel(widget.app, touch: touch, onUse: (sql) => _use(sql, touch)),
  );

  Widget _result(bool touch) => ResultsView(w, touch: touch, one: (run) => _one(run, touch));

  Future<void> _trust(String fingerprint) async {
    final ssh = w.target!['ssh']! as Map;
    try {
      await trustServer(ssh, fingerprint);
      w.reconnect();
    } on CoreError catch (e) {
      if (mounted) fail(context, e.message);
    }
  }

  Widget _one(int? run, bool touch) {
    final c = Theme.of(context).colorScheme;
    final active = run == w.run;
    final columns = w.columnsOf(run);
    final running = active && w.running;
    final failure =
        w.statusOf(run)?['error'] as Map<String, dynamic>? ??
        (active && w.linkState == 'lost' && !w.running ? w.link!['error'] as Map<String, dynamic>? : null);
    if (failure case final e?) {
      return ListView(
        padding: const EdgeInsets.all(16),
        children: [
          SelectableText('${e['message']}', style: TextStyle(color: c.error)),
          if (widget.app.assistant.on && w.statementOf(run) != null)
            Align(
              alignment: Alignment.centerLeft,
              child: TextButton.icon(
                onPressed: () =>
                    askAi(context, widget.app, w, failed: (sql: w.statementOf(run)!, error: '${e['message']}')),
                icon: const Icon(Icons.auto_awesome_outlined, size: 16),
                label: Text(tr('Ask AI why')),
              ),
            ),
          if (e['code'] == 'ssh_unknown_server') ...[
            Padding(
              padding: EdgeInsets.symmetric(vertical: 8),
              child: Text(
                tr(
                  'Compare it with the one whoever runs the server gave you. Trusted once, it is asked about again only if it changes: then someone may be in between.',
                ),
              ),
            ),
            Align(
              alignment: Alignment.centerLeft,
              child: MainButton(tr('Trust it and connect'), () => _trust('${e['hint']}')),
            ),
          ] else if (e['hint'] != null)
            Padding(padding: const EdgeInsets.only(top: 8), child: SelectableText('${e['hint']}')),
          if (e['code'] == '72000')
            Padding(
              padding: EdgeInsets.only(top: 8),
              child: Text(tr('The server keeps no history that far back. It keeps one when started with --history.')),
            ),
          if (e['code'] != '' && e['code'] != 'ssh_unknown_server')
            Padding(padding: const EdgeInsets.only(top: 8), child: Text(tr('SQLSTATE {0}', [e['code']]))),
        ],
      );
    }
    if (run == null || columns.isEmpty) {
      final text = running
          ? tr('Waiting for rows')
          : run == null
          ? tr('Results appear here')
          : StatusBar.describe(w);
      return Nothing(text);
    }
    if (columns.length == 1 && columns[0].name.toUpperCase() == 'QUERY PLAN') return _plan(run);
    if (columns.map((c) => c.name).join(' ') == 'rule place finding fix' && !running) {
      final all = Core.window(run, 0, w.rowsOf(run).clamp(0, 500), const [0, 1, 2, 3]);
      return FindingsView([
        if (all != null)
          for (var r = 0; r < all.rows; r++) [for (var c = 0; c < 4; c++) all.text(r, c)],
      ], onUse: (sql) => _use(sql, touch));
    }
    if (w.isChart(run)) return ResultChart(widget.app, w, run, key: ValueKey(('chart', run)));
    if (w.isMap(run)) return ResultMap(widget.app, w, run, key: ValueKey(('map', run)));
    final all = [for (var i = 0; i < columns.length; i++) i];
    final edits = w.editsOf(run);
    final grid = DataGrid(
      key: ValueKey(run),
      columns: columns,
      rows: w.rowsOf(run) + (edits?.added ?? 0),
      edits: edits,
      editRevision: edits?.revision ?? 0,
      onEdit: (row, column, {required typed}) {
        w.focus(run);
        final why = w.cannotEdit(run, column);
        if (why == null) return !(w.editsOf(run)?.isDeleted(row) ?? false);
        typed ? say(context, tr('It cannot be changed here: {0}', [why])) : showValue(context, w, run, row, column);
        return false;
      },
      onChange: (row, column, value) => w.setCell(run, row, column, value),
      onDelete: (rows) {
        w.focus(run);
        final why = rows.rows > Workspace.mostRows
            ? tr('At most {0} rows are changed at once.', [count(Workspace.mostRows)])
            : w.cannotEdit(run);
        why == null ? w.toggleDeletedRows(run, rows) : say(context, tr('It cannot be deleted here: {0}', [why]));
      },
      onEmpty: (at, to) {
        w.focus(run);
        emptyCells(context, w, run, at, to);
      },
      onMenu: (where, row, column, at) {
        w.focus(run);
        showCellMenu(context, w, run, where, (row, column), at);
      },
      onCopy: (at) => copyCells(context, w, run, at),
      onPaste: (at) => pasteCells(context, w, run, at),
      onDraw: edits == null && w.cannotEdit(run) != null ? null : (from, to) => drawCells(context, w, run, from, to),
      onUndo: () => w.undoEdit(run),
      order: w.orderOf(run),
      revision: w.revisionOf(run),
      onSort: (c) async {
        w.focus(run);
        if (w.run != run) return say(context, tr('The other result is still at work.'));
        final why = await w.sort(c);
        if (why != null && mounted) {
          fail(context, why);
        }
      },
      touch: touch,
      read: (first, n) => Core.window(run, first, n, all),
      onOpen: (row, column) {
        w.focus(run);
        showValue(context, w, run, row, column);
      },
    );
    // The grid is always here, so that it stays where it is when a bar comes.
    // Both scroll before they take the grid's last place.
    return LayoutBuilder(
      builder: (_, box) => Column(
        children: [
          ConstrainedBox(
            constraints: BoxConstraints(maxHeight: box.maxHeight * 0.65),
            child: SingleChildScrollView(
              child: Column(
                children: [
                  if (w.filtering.contains(run)) FilterBar(w, run, touch: touch, key: ValueKey(('filter', run))),
                  if (edits != null) EditBar(w, run),
                ],
              ),
            ),
          ),
          Expanded(child: grid),
        ],
      ),
    );
  }

  /// A plan is a text to be read whole, not a column of cells.
  Widget _plan(int run) {
    final rows = Core.window(run, 0, w.rowsOf(run).clamp(0, 2000), const [0]);
    return PlanView([
      if (rows != null)
        for (var r = 0; r < rows.rows; r++) rows.text(r, 0),
    ]);
  }

  @override
  Widget build(BuildContext context) {
    final touch = small(context);
    return ListenableBuilder(
      listenable: w,
      builder: (context, _) => Column(
        children: [
          Expanded(child: touch ? _phone() : _desktop()),
          StatusBar(widget.app, w),
          if (touch)
            NavigationBar(
              height: 60,
              selectedIndex: _tab,
              onDestinationSelected: show,
              destinations: [
                NavigationDestination(icon: Icon(Icons.table_chart_outlined), label: tr('Browse')),
                NavigationDestination(icon: Icon(Icons.edit_note), label: tr('Query')),
                NavigationDestination(icon: Icon(Icons.grid_on), label: tr('Result')),
                NavigationDestination(icon: Icon(Icons.history), label: tr('Log')),
              ],
            ),
        ],
      ),
    );
  }

  Widget _phone() => IndexedStack(index: _tab, children: [_side(true), _editor(true), _result(true), _logView(true)]);

  Widget _desktop() {
    final c = Theme.of(context).colorScheme;
    Widget part(String name, bool log) => InkWell(
      onTap: () => setState(() => _log = log),
      child: Container(
        height: 28,
        alignment: Alignment.center,
        padding: const EdgeInsets.symmetric(horizontal: 14),
        decoration: BoxDecoration(
          border: Border(bottom: BorderSide(width: 2, color: _log == log ? c.primary : Colors.transparent)),
        ),
        child: Text(name, style: TextStyle(fontSize: 12.5, color: _log == log ? c.primary : c.onSurfaceVariant)),
      ),
    );
    return Row(
      children: [
        SizedBox(width: 250, child: _side(false)),
        const VerticalDivider(width: 1),
        Expanded(
          child: Column(
            children: [
              _Toolbar(widget.app, w),
              if (w.tour != null) TourCard(w),
              Expanded(
                child: LayoutBuilder(
                  builder: (context, box) => Column(
                    children: [
                      SizedBox(height: (box.maxHeight - 40).clamp(0, double.infinity) * _split, child: _editor(false)),
                      MouseRegion(
                        cursor: SystemMouseCursors.resizeRow,
                        child: GestureDetector(
                          behavior: HitTestBehavior.opaque,
                          onVerticalDragUpdate: (d) =>
                              setState(() => _split = (_split + d.delta.dy / box.maxHeight).clamp(0.15, 0.8)),
                          child: const SizedBox(height: 7, child: Center(child: Divider(height: 1))),
                        ),
                      ),
                      Row(
                        children: [
                          part(tr('Result'), false),
                          part(tr('Log'), true),
                          Expanded(
                            child: Align(
                              alignment: Alignment.centerRight,
                              child: !_log && w.hasResult
                                  ? SingleChildScrollView(
                                      scrollDirection: Axis.horizontal,
                                      child: _ResultButtons(widget.app, w),
                                    )
                                  : null,
                            ),
                          ),
                        ],
                      ),
                      Expanded(
                        child: IndexedStack(index: _log ? 1 : 0, children: [_result(false), _logView(false)]),
                      ),
                    ],
                  ),
                ),
              ),
            ],
          ),
        ),
      ],
    );
  }
}
