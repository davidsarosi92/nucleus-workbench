// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

/// The settings: a tree of categories, and what is in the one chosen.
library;

import 'package:file_selector/file_selector.dart';
import 'package:material_ui/material_ui.dart';

import 'assistant.dart';
import 'core.dart';
import 'drivers.dart';
import 'export.dart';
import 'model.dart';
import 'updates.dart';
import 'words.dart';
import 'ui.dart';

/// A category: with others under it, or with settings of its own. A new one
/// is a line in [settings].
class Category {
  const Category(this.name, this.icon, {this.under = const [], this.page});
  final String name;
  final IconData icon;
  final List<Category> under;
  final Widget Function(AppState app)? page;
}

final settings = [
  Category(word('Appearance'), Icons.palette_outlined, page: _Appearance.new),
  Category(
    word('Results'),
    Icons.grid_on,
    under: [Category(word('Quick export'), Icons.file_download_outlined, page: _QuickExport.new)],
  ),
  Category(word('Queries'), Icons.bookmark_outline, page: _Queries.new),
  Category(word('AI in the editor'), Icons.auto_awesome_outlined, page: AssistantSettings.new),
  if (hasDrivers)
    Category(
      word('Databases'),
      Icons.storage_outlined,
      under: [Category(word('Drivers'), Icons.extension_outlined, page: _Drivers.new)],
    ),
  Category(word('About'), Icons.info_outline, page: AboutSettings.new),
];

class SettingsPage extends StatefulWidget {
  const SettingsPage(this.app, {this.at, super.key});
  final AppState app;

  /// The name of the category that is open first.
  final String? at;

  static Future<void> show(BuildContext context, AppState app, {String? at}) =>
      Navigator.of(context).push(MaterialPageRoute<void>(builder: (_) => SettingsPage(app, at: at)));

  @override
  State<SettingsPage> createState() => _SettingsPageState();
}

class _SettingsPageState extends State<SettingsPage> {
  late final _all = [
    ...settings.take(settings.length - 1),
    for (final x in widget.app.extensions) ...x.settings,
    settings.last,
  ];

  /// Null: the first; in a narrow window, the tree itself.
  late Category? _chosen = _all.where((c) => c.name == widget.at).firstOrNull;
  final _closed = <Category>{};

  static Category _first(List<Category> all) => all.first.page != null ? all.first : _first(all.first.under);

  List<Widget> _tree(List<Category> all, Category? chosen, int depth) => [
    for (final c in all) ...[
      ListTile(
        dense: true,
        selected: c == chosen,
        selectedTileColor: Theme.of(context).colorScheme.secondaryContainer,
        contentPadding: EdgeInsets.only(left: 12 + depth * 20, right: 8),
        horizontalTitleGap: 10,
        leading: Icon(c.icon, size: 18),
        title: Text(tr(c.name), style: const TextStyle(fontSize: 14)),
        trailing: c.under.isEmpty
            ? null
            : Icon(_closed.contains(c) ? Icons.chevron_right : Icons.expand_more, size: 18),
        onTap: () => setState(() {
          if (c.page != null) {
            _chosen = c;
          } else if (!_closed.remove(c)) {
            _closed.add(c);
          }
        }),
      ),
      if (!_closed.contains(c)) ..._tree(c.under, chosen, depth + 1),
    ],
  ];

  @override
  Widget build(BuildContext context) {
    final narrow = MediaQuery.sizeOf(context).width < 700;
    final chosen = _chosen ?? (narrow ? null : _first(_all));
    final tree = ListView(
      padding: const EdgeInsets.symmetric(vertical: 8),
      children: [
        Material(
          type: MaterialType.transparency,
          child: Column(children: _tree(_all, chosen, 0)),
        ),
      ],
    );
    Widget page(Category c) => ListenableBuilder(
      listenable: widget.app,
      builder: (context, _) => Align(
        alignment: Alignment.topLeft,
        child: ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 600),
          child: ListView(
            key: ValueKey(c.name),
            padding: const EdgeInsets.all(24),
            children: [
              if (!narrow) ...[
                Text(tr(c.name), style: Theme.of(context).textTheme.titleLarge),
                const SizedBox(height: 16),
              ],
              c.page!(widget.app),
            ],
          ),
        ),
      ),
    );
    return PopScope(
      canPop: !narrow || _chosen == null,
      onPopInvokedWithResult: (gone, _) => gone ? null : setState(() => _chosen = null),
      child: Scaffold(
        appBar: AppBar(title: Text(narrow && chosen != null ? tr(chosen.name) : tr('Settings'))),
        body: narrow
            ? (chosen == null ? tree : page(chosen))
            : Row(
                children: [
                  SizedBox(width: 230, child: tree),
                  const VerticalDivider(width: 1),
                  Expanded(child: page(chosen!)),
                ],
              ),
      ),
    );
  }
}

class _Appearance extends StatelessWidget {
  const _Appearance(this.app);
  final AppState app;

  @override
  Widget build(BuildContext context) => RadioGroup<ThemeMode>(
    groupValue: themeMode.value,
    onChanged: (m) => app.setTheme(m!),
    child: Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        DropdownButtonFormField<String>(
          initialValue: language.value,
          isExpanded: true,
          decoration: InputDecoration(labelText: tr('Language')),
          items: [for (final l in languages.entries) DropdownMenuItem(value: l.key, child: Text(l.value))],
          onChanged: (l) => app.setLanguage(l!),
        ),
        const SizedBox(height: 16),
        for (final (mode, name) in [
          (ThemeMode.system, tr('As the system')),
          (ThemeMode.light, tr('Light')),
          (ThemeMode.dark, tr('Dark')),
        ])
          RadioListTile(contentPadding: EdgeInsets.zero, value: mode, title: Text(name)),
      ],
    ),
  );
}

class _QuickExport extends StatelessWidget {
  const _QuickExport(this.app);
  final AppState app;

  @override
  Widget build(BuildContext context) => Column(
    crossAxisAlignment: CrossAxisAlignment.stretch,
    children: [
      Text(tr('What the export buttons do at once; the Export… window starts from here too.')),
      ExportForm(app.export, app.setExport),
      if (hasFiles)
        ListTile(
          contentPadding: EdgeInsets.zero,
          title: Text(tr('Folder')),
          subtitle: Text(app.export.folder),
          trailing: TextButton(
            onPressed: () async {
              final d = await getDirectoryPath(initialDirectory: app.export.folder);
              if (d != null) await app.setExport(app.export.having('folder', d));
            },
            child: Text(tr('Choose…')),
          ),
        ),
      Align(
        alignment: Alignment.centerLeft,
        child: TextButton(
          onPressed: () => app.setExport(const ExportOptions({})),
          child: Text(tr('Back to the defaults')),
        ),
      ),
    ],
  );
}

class _Queries extends StatelessWidget {
  const _Queries(this.app);
  final AppState app;

  @override
  Widget build(BuildContext context) => Column(
    crossAxisAlignment: CrossAxisAlignment.stretch,
    children: [
      SwitchListTile(
        contentPadding: EdgeInsets.zero,
        title: Text(tr('Run runs all statements')),
        subtitle: Text(
          tr(
            'When nothing is selected; else only the one at the cursor. What is selected is always run alone. Each statement has a result of its own.',
          ),
        ),
        value: app.runsAll,
        onChanged: app.setRunsAll,
      ),
      const SizedBox(height: 8),
      SwitchListTile(
        contentPadding: EdgeInsets.zero,
        title: Text(tr('Open the pages of the last time')),
        subtitle: Text(
          tr(
            'What is in the editors is kept on this computer and is there again at the next start, saved or not. Nothing is run again.',
          ),
        ),
        value: app.keeps,
        onChanged: app.setKeeps,
      ),
      const SizedBox(height: 8),
      _offers(),
      const SizedBox(height: 8),
      SwitchListTile(
        contentPadding: EdgeInsets.zero,
        title: Text(tr('Ask before what is hard to undo')),
        subtitle: Text(
          tr(
            'UPDATE and DELETE without a WHERE, TRUNCATE, DROP. A connection marked as production asks before every change, whatever is set here.',
          ),
        ),
        value: app.asks,
        onChanged: app.setAsks,
      ),
    ],
  );

  Widget _offers() => SwitchListTile(
    contentPadding: EdgeInsets.zero,
    title: Text(tr('Offer to keep queries that come back')),
    subtitle: Text(
      tr(
        'When a statement was run three times with only its values changed. It is found in the log on this computer; nothing leaves it.',
      ),
    ),
    value: app.offers,
    onChanged: app.setOffers,
  );
}

/// The makers' drivers added so far.
class _Drivers extends StatefulWidget {
  const _Drivers(this.app);
  final AppState app;

  @override
  State<_Drivers> createState() => _DriversState();
}

class _DriversState extends State<_Drivers> {
  List<Map<String, dynamic>>? _all;
  String? _error;
  final _java = GlobalKey<JavaLineState>();

  @override
  void initState() {
    super.initState();
    _do(() async {});
  }

  /// Does [f], then reads the drivers anew.
  Future<void> _do(Future<void> Function() f) async {
    String? error;
    try {
      await f();
    } on CoreError catch (e) {
      error = e.message;
    }
    try {
      final a = await Core.slow({'op': 'drivers'}) as Map<String, dynamic>;
      _all = (a['installed'] as List).cast();
    } on CoreError catch (e) {
      error ??= e.message;
    }
    if (mounted) setState(() => _error = error);
    // It may have come with the driver.
    await _java.currentState?.look();
  }

  Future<void> _remove(Map<String, dynamic> d) async {
    final used = [
      for (final c in widget.app.saved)
        if (c.target['id'] == d['id']) c.name,
    ];
    final yes = await showDialog<bool>(
      context: context,
      builder: (context) => AlertDialog(
        scrollable: true,
        title: Text(tr('Remove {0} {1}?', [d['name'], d['version']])),
        content: Text(
          used.isEmpty
              ? tr('No saved connection uses it.')
              : tr('These connections will not open without it: {0}.', [used.join(', ')]),
        ),
        actions: [cancelButton(context), MainButton(tr('Remove'), () => Navigator.pop(context, true), loses: true)],
      ),
    );
    if (yes == true) await _do(() => Core.slow({'op': 'driver_remove', 'id': d['id']}));
  }

  @override
  Widget build(BuildContext context) => Column(
    crossAxisAlignment: CrossAxisAlignment.start,
    children: [
      Text(tr('Databases other than nucleus are reached through their makers’ JDBC drivers (.jar files).')),
      const SizedBox(height: 8),
      JavaLine(key: _java),
      for (final d in _all ?? const <Map<String, dynamic>>[])
        ListTile(
          contentPadding: EdgeInsets.zero,
          title: Text('${d['name']} ${d['version']}'),
          subtitle: Text('${d['class']}'),
          trailing: IconButton(
            tooltip: tr('Remove'),
            icon: const Icon(Icons.delete_outline),
            onPressed: () => _remove(d),
          ),
        ),
      if (_all?.isEmpty ?? false) Padding(padding: EdgeInsets.all(8), child: Text(tr('None yet.'))),
      if (_error case final e?) Wrong(e),
      const SizedBox(height: 8),
      OutlinedButton(onPressed: () => _do(() => addDriver(context)), child: Text(tr('Add driver…'))),
    ],
  );
}
