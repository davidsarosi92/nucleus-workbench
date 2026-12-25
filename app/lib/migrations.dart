// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

/// Changes of a schema as files in a folder, for git, and which of them a
/// database has.
library;

import 'dart:async';

import 'package:file_selector/file_selector.dart';
import 'package:material_ui/material_ui.dart';

import 'core.dart';
import 'design.dart';
import 'model.dart';
import 'ui.dart';
import 'words.dart';

const _keptIn = 'migrations';

/// The folder last used with the database of [w].
Future<String?> migrationsOf(Workspace w) async {
  final all = await Core.slow({'op': 'setting', 'name': _keptIn});
  return all is Map ? all[w.address] as String? : null;
}

Future<void> _keep(Workspace w, String folder) async {
  final all = await Core.slow({'op': 'setting', 'name': _keptIn});
  await Core.slow({
    'op': 'set_setting',
    'name': _keptIn,
    'value': {if (all is Map) ...all, w.address: folder},
  });
}

/// Asks for a name and a folder, and writes [sql] as the next migration;
/// [down]: what takes it back, if that is known.
Future<void> saveMigration(BuildContext context, Workspace w, String sql, {Future<String> Function()? down}) async {
  final folder = await migrationsOf(w);
  if (!context.mounted) return;
  await showDialog<void>(
    context: context,
    builder: (_) => MigrationForm(w, sql, folder: folder, down: down),
  );
}

class MigrationForm extends StatefulWidget {
  const MigrationForm(this.w, this.sql, {super.key, this.folder, this.down});
  final Workspace w;
  final String sql;
  final String? folder;
  final Future<String> Function()? down;

  @override
  State<MigrationForm> createState() => MigrationFormState();
}

class MigrationFormState extends State<MigrationForm> {
  final _title = TextEditingController();
  late String? folder = widget.folder;
  late bool _back = widget.down != null;
  bool _busy = false;
  String? _error;

  @override
  void dispose() {
    _title.dispose();
    super.dispose();
  }

  Future<void> _save() async {
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      final name = await Core.slow({
        'op': 'migration',
        'path': folder,
        'title': _title.text,
        'sql': widget.sql,
        'down': _back ? await widget.down!() : '',
      });
      await _keep(widget.w, folder!);
      if (!mounted) return;
      say(context, tr('{0} is saved.', ['$name.sql']));
      Navigator.pop(context);
    } on CoreError catch (e) {
      if (mounted) {
        setState(() {
          _busy = false;
          _error = e.message;
        });
      }
    }
  }

  @override
  Widget build(BuildContext context) => AlertDialog(
    scrollable: true,
    title: Text(tr('Save as a migration')),
    content: SizedBox(
      width: 440,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        mainAxisSize: MainAxisSize.min,
        children: [
          Hint(tr('A file with the statements, to be kept in git and applied to each database in turn.')),
          const SizedBox(height: 12),
          TextField(
            controller: _title,
            autofocus: true,
            onChanged: (_) => setState(() {}),
            decoration: InputDecoration(labelText: tr('What it does, in a few words')),
          ),
          const SizedBox(height: 12),
          FolderField(folder, _busy ? null : (f) => setState(() => folder = f)),
          if (widget.down != null)
            CheckboxListTile(
              contentPadding: EdgeInsets.zero,
              dense: true,
              controlAffinity: ListTileControlAffinity.leading,
              title: Text(tr('The way back too, in a file of its own')),
              value: _back,
              onChanged: (v) => setState(() => _back = v!),
            ),
          if (_error case final e?) Wrong(e),
        ],
      ),
    ),
    actions: [
      cancelButton(context),
      MainButton(tr('Save'), _busy || folder == null || _title.text.trim().isEmpty ? null : _save),
    ],
  );
}

/// A folder and the button that chooses it.
class FolderField extends StatelessWidget {
  const FolderField(this.folder, this.onChosen, {super.key});
  final String? folder;
  final void Function(String)? onChosen;

  @override
  Widget build(BuildContext context) => Row(
    children: [
      const Icon(Icons.folder_outlined, size: 18),
      const SizedBox(width: 8),
      Expanded(child: Text(folder ?? tr('No folder is chosen yet.'), maxLines: 2, overflow: TextOverflow.ellipsis)),
      OtherButton(
        tr('Choose…'),
        onChosen == null
            ? null
            : () async {
                final f = await getDirectoryPath(initialDirectory: folder);
                if (f != null) onChosen!(f);
              },
      ),
    ],
  );
}

class MigrationsPage extends StatefulWidget {
  const MigrationsPage(this.app, this.w, {super.key});
  final AppState app;
  final Workspace w;

  static Future<void> show(BuildContext context, AppState app, Workspace w) =>
      Navigator.of(context).push(MaterialPageRoute<void>(builder: (_) => MigrationsPage(app, w)));

  @override
  State<MigrationsPage> createState() => MigrationsPageState();
}

class MigrationsPageState extends State<MigrationsPage> {
  String? folder;
  List<Json>? all;
  String? error;
  bool busy = false;

  /// The one whose SQL is in sight.
  String? _open;

  @override
  void initState() {
    super.initState();
    unawaited(_begin());
  }

  Future<void> _begin() async {
    final f = await migrationsOf(widget.w);
    if (f != null && mounted) {
      folder = f;
      await look();
    } else if (mounted) {
      setState(() => all = []);
    }
  }

  Future<void> choose(String f) async {
    folder = f;
    await _keep(widget.w, f);
    await look();
  }

  Map<String, Object?> _on(String op, [List<String> names = const []]) => {
    'op': op,
    'conn': widget.w.conn,
    'schema': widget.w.schemas.isEmpty ? '' : widget.w.schema,
    'path': folder,
    'names': names,
  };

  Future<void> look() async {
    if (!mounted) return;
    setState(() {
      busy = true;
      error = null;
    });
    try {
      all = (await Core.slow(_on('migrations')) as List).cast<Json>();
    } on CoreError catch (e) {
      error = e.message;
      all = [];
    }
    if (mounted) setState(() => busy = false);
  }

  List<Json> get waiting => [
    for (final m in all ?? const <Json>[])
      if (m['state'] == 'waiting') m,
  ];

  /// Does [op] with [some], once it is agreed to.
  Future<void> _do(
    String op,
    List<Json> some, {
    required String ask,
    required String yes,
    required String done,
    String note = '',
    bool loses = false,
  }) async {
    final names = [for (final m in some) m['name'] as String];
    final agreed = await showDialog<bool>(
      context: context,
      builder: (context) => AlertDialog(
        scrollable: true,
        title: Text(ask),
        content: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          mainAxisSize: MainAxisSize.min,
          children: [
            Text(names.join('\n')),
            if (note.isNotEmpty) Padding(padding: const EdgeInsets.only(top: 12), child: Text(note)),
            if (widget.w.mark == 'production')
              Padding(
                padding: const EdgeInsets.only(top: 12),
                child: Text(
                  tr('This is a production database.'),
                  style: TextStyle(color: Theme.of(context).colorScheme.error),
                ),
              ),
          ],
        ),
        actions: [
          cancelButton(context),
          MainButton(yes, () => Navigator.pop(context, true), loses: loses),
        ],
      ),
    );
    if (agreed != true || !mounted) return;
    setState(() => busy = true);
    await applyDesign(context, widget.app, widget.w, _on(op, names), sql: names.join('\n'), done: done);
    await look();
  }

  Future<void> apply(List<Json> some) => _do(
    'migrations_apply',
    some,
    ask: tr('Apply to {0}?', [widget.w.title]),
    yes: tr('Apply'),
    done: tr('{0} migrations are applied.', [some.length]),
    note: tr('One after the other, to the first that fails.'),
    loses: some.any((m) => losesRows([m['sql'] as String])),
  );

  Future<void> have(Json m) => _do(
    'migrations_have',
    [m],
    ask: tr('Does {0} have it already?', [widget.w.title]),
    yes: tr('Note it'),
    done: tr('Noted: {0} has it.', [widget.w.title]),
    note: tr('It is noted as applied, and not run: for the database it was made on.'),
  );

  Future<void> back(Json m) => _do(
    'migrations_back',
    [m],
    ask: tr('Take it back?'),
    yes: tr('Take back'),
    done: tr('{0} is taken back.', [m['name']]),
    note: tr('Its .down.sql is run. What it drops is lost with its rows.'),
    loses: true,
  );

  Widget _one(Json m, bool last) {
    final c = Theme.of(context).colorScheme;
    final (icon, colour, word) = switch (m['state']) {
      'applied' => (Icons.check_circle_outline, Colors.green.shade700, tr('applied on {0} (UTC)', [m['at']])),
      'changed' => (
        Icons.error_outline,
        c.error,
        tr('its file was changed after it was applied on {0} (UTC)', [m['at']]),
      ),
      'missing' => (
        Icons.help_outline,
        c.error,
        tr('applied on {0} (UTC), but its file is not in the folder', [m['at']]),
      ),
      _ when m['late'] == true => (Icons.schedule, c.error, tr('waits, though later ones are applied')),
      _ => (Icons.schedule, c.primary, tr('waits')),
    };
    final open = _open == m['name'];
    final can = !busy && !widget.w.readOnly;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        ListTile(
          contentPadding: const EdgeInsets.symmetric(horizontal: 4),
          leading: Icon(icon, color: colour, size: 20),
          title: Text(m['name'] as String),
          subtitle: Text(word),
          onTap: m['sql'] == '' ? null : () => setState(() => _open = open ? null : m['name'] as String),
          trailing: PopupMenuButton<VoidCallback>(
            tooltip: tr('What to do with it'),
            enabled: can && m['state'] != 'missing' && (m['state'] != 'applied' || last && m['back'] == true),
            onSelected: (f) => f(),
            itemBuilder: (_) => [
              if (m['state'] == 'waiting') PopupMenuItem(value: () => apply([m]), child: Text(tr('Apply only this…'))),
              if (m['state'] == 'waiting' || m['state'] == 'changed')
                PopupMenuItem(value: () => have(m), child: Text(tr('The database has it already…'))),
              if (last && m['back'] == true) PopupMenuItem(value: () => back(m), child: Text(tr('Take it back…'))),
            ],
          ),
        ),
        if (open)
          Padding(padding: const EdgeInsets.fromLTRB(4, 0, 4, 12), child: SqlView(widget.w.conn, m['sql'] as String)),
      ],
    );
  }

  @override
  Widget build(BuildContext context) {
    final list = all;
    final last = list?.lastWhere((m) => m['at'] != '', orElse: () => const {})['name'];
    return Scaffold(
      appBar: AppBar(
        title: Text(tr('Migrations: {0}', [widget.w.title]), maxLines: 1, overflow: TextOverflow.ellipsis),
      ),
      bottomNavigationBar: PageBar(
        children: [
          OtherButton(
            tr('Save the page as one…'),
            busy || widget.w.sql.text.trim().isEmpty
                ? null
                : () async {
                    await saveMigration(context, widget.w, widget.w.sql.text);
                    await _begin();
                  },
          ),
          MainButton(
            waiting.isEmpty ? tr('Apply…') : tr('Apply {0}…', [waiting.length]),
            busy || waiting.isEmpty || widget.w.readOnly ? null : () => apply(waiting),
          ),
        ],
      ),
      body: SafeArea(
        child: ListView(
          padding: const EdgeInsets.all(16),
          children: [
            Hint(
              tr(
                'Changes of the schema as files in a folder, best one that git keeps. The database notes which it has, in the table workbench_migrations. Compare schemas writes them for you.',
              ),
            ),
            const SizedBox(height: 12),
            Row(
              children: [
                Expanded(child: FolderField(folder, busy ? null : choose)),
                IconButton(
                  tooltip: tr('Read the folder again'),
                  icon: const Icon(Icons.refresh, size: 18),
                  onPressed: busy || folder == null ? null : look,
                ),
              ],
            ),
            const SizedBox(height: 8),
            if (busy || list == null) const LinearProgressIndicator(),
            if (error case final e?) Wrong(e),
            if (list != null && list.isEmpty && folder != null && error == null && !busy)
              Nothing(tr('No .sql file is in it yet.')),
            for (final m in list ?? const <Json>[]) _one(m, m['name'] == last),
          ],
        ),
      ),
    );
  }
}
