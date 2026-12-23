// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

/// Results as files and on the clipboard: at once, as the settings say, or
/// asked about each time.
library;

import 'dart:io';

import 'package:file_selector/file_selector.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import 'core.dart';
import 'model.dart';
import 'status_bar.dart';

/// Phones have no folders to choose: they copy, for now.
final bool hasFiles = !(Platform.isAndroid || Platform.isIOS);

const kinds = {'csv': 'CSV', 'xlsx': 'Excel (xlsx)', 'json': 'JSON'};

/// A name for the file, free in [folder].
String freeName(String folder, Workspace w, String kind) {
  String two(int n) => '$n'.padLeft(2, '0');
  final t = DateTime.now();
  final name = w.title.replaceAll(RegExp(r'[<>:"/\\|?*\x00-\x1f]+'), '-').trim();
  final base =
      '${name.isEmpty ? 'result' : name} ${t.year}-${two(t.month)}-${two(t.day)} '
      '${two(t.hour)}.${two(t.minute)}.${two(t.second)}';
  var path = '$base.$kind';
  for (var n = 2; File('$folder${Platform.pathSeparator}$path').existsSync(); n++) {
    path = '$base ($n).$kind';
  }
  return path;
}

Future<void> _write(BuildContext context, Workspace w, String path, ExportOptions o) async {
  Map<String, dynamic>? r;
  final why = await w.exportTo(path, o, (x) => r = x);
  if (!context.mounted) return;
  if (why != null) return say(context, 'Not exported: $why');
  if (r case final r?) {
    final replaced = r['replaced'] as int, sheets = r['sheets'] as int;
    say(
      context,
      '${count(r['rows'] as int)} rows, ${size(r['bytes'] as int)}: $path'
      '${replaced > 0 ? '\n${count(replaced)} characters are not in this encoding: written as “?”.' : ''}'
      '${sheets > 1 ? '\nOn $sheets sheets: one holds at most 1 048 576 rows.' : ''}',
      action: SnackBarAction(label: 'Show', onPressed: () => _reveal(path)),
    );
  }
}

void _reveal(String path) {
  final (program, arguments) = Platform.isMacOS
      ? ('open', ['-R', path])
      : Platform.isWindows
      ? ('explorer', ['/select,', path])
      : ('xdg-open', [File(path).parent.path]);
  Process.run(program, arguments).ignore();
}

/// As the settings say, into their folder.
Future<void> quickExport(BuildContext context, AppState app, Workspace w, {String? kind}) {
  final o = app.export.having('kind', kind ?? app.export.kind);
  final folder = o.folder;
  return _write(context, w, '$folder${Platform.pathSeparator}${freeName(folder, w, o.kind)}', o);
}

Future<void> copyResult(BuildContext context, Workspace w, {required bool header}) async {
  if (!w.hasResult) return say(context, 'There is no result to copy.');
  try {
    await Clipboard.setData(ClipboardData(text: await w.copyText(header: header)));
    if (context.mounted) say(context, '${count(w.rows)} rows copied${header ? ', with their header' : ''}.');
  } on CoreError catch (e) {
    if (context.mounted) say(context, e.message);
  }
}

/// Asks how and where, starting from the settings.
Future<void> showExport(BuildContext context, AppState app, Workspace w) async {
  if (!w.hasResult) return say(context, 'There is no result to export.');
  var o = app.export;
  final yes = await showDialog<bool>(
    context: context,
    builder: (context) => StatefulBuilder(
      builder: (context, set) => AlertDialog(
        title: const Text('Export'),
        content: SizedBox(width: 420, child: SingleChildScrollView(child: ExportForm(o, (n) => set(() => o = n)))),
        actions: [
          TextButton(onPressed: () => Navigator.pop(context, false), child: const Text('Cancel')),
          FilledButton(onPressed: () => Navigator.pop(context, true), child: const Text('Choose the file…')),
        ],
      ),
    ),
  );
  if (yes != true) return;
  final folder = o.folder;
  // The system's own window asks before a file is replaced.
  final place = await getSaveLocation(
    initialDirectory: folder,
    suggestedName: freeName(folder, w, o.kind),
    acceptedTypeGroups: [
      XTypeGroup(label: kinds[o.kind], extensions: [o.kind]),
    ],
  );
  if (place == null || !context.mounted) return;
  await _write(context, w, place.path, o);
}

/// The options that matter for the kind chosen.
class ExportForm extends StatelessWidget {
  const ExportForm(this.o, this.onChanged, {super.key});
  final ExportOptions o;
  final void Function(ExportOptions) onChanged;

  @override
  Widget build(BuildContext context) {
    Widget choice<T>(String name, String label, Map<T, String> all) {
      final value = o.get<T>(name);
      return Padding(
        padding: const EdgeInsets.only(top: 12),
        child: DropdownButtonFormField<T>(
          key: ValueKey('$name $value'),
          initialValue: value,
          isExpanded: true,
          decoration: InputDecoration(labelText: label, border: const OutlineInputBorder()),
          items: [
            for (final e in {if (!all.containsKey(value)) value: '$value', ...all}.entries)
              DropdownMenuItem(
                value: e.key,
                child: Text(e.value, overflow: TextOverflow.ellipsis),
              ),
          ],
          onChanged: (v) => onChanged(o.having(name, v)),
        ),
      );
    }

    Widget yes(String name, String label) => CheckboxListTile(
      contentPadding: EdgeInsets.zero,
      controlAffinity: ListTileControlAffinity.leading,
      dense: true,
      title: Text(label),
      value: o.get<bool>(name),
      onChanged: (v) => onChanged(o.having(name, v)),
    );

    return Column(
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        choice('kind', 'Format', kinds),
        if (o.kind == 'csv') ...[
          choice('encoding', 'Encoding', const {
            'utf-8': 'UTF-8',
            'utf-8-bom': 'UTF-8 with a mark (BOM), for Excel',
            'windows-1250': 'Windows-1250 (Central European)',
            'iso-8859-2': 'ISO 8859-2 (Latin-2)',
            'windows-1252': 'Windows-1252 (Western)',
            'utf-16le': 'UTF-16',
          }),
          choice('separator', 'Between values', const {
            ',': 'Comma ( , )',
            ';': 'Semicolon ( ; )',
            '\t': 'Tab',
            '|': 'Bar ( | )',
          }),
          choice('quote', 'Around texts', const {'"': 'Double quote ( " )', "'": "Apostrophe ( ' )", '': 'Nothing'}),
          choice('crlf', 'Line ends', const {false: 'LF (macOS, Linux)', true: 'CR LF (Windows)'}),
          choice('null', 'NULL is written as', const {'': 'Nothing', 'NULL': 'NULL', r'\N': r'\N'}),
          const SizedBox(height: 8),
          yes('header', 'Column names in the first row'),
          yes('quote_all', 'Quote every value'),
          yes('decimal_comma', 'Decimal comma in numbers'),
        ],
        if (o.kind == 'xlsx') ...[const SizedBox(height: 8), yes('header', 'Column names in the first row')],
        if (o.kind == 'json') ...[const SizedBox(height: 8), yes('json_lines', 'A row a line, not one array')],
      ],
    );
  }
}

/// The settings: so far, how a quick export goes.
class SettingsPage extends StatelessWidget {
  const SettingsPage(this.app, {super.key});
  final AppState app;

  static Future<void> show(BuildContext context, AppState app) =>
      Navigator.of(context).push(MaterialPageRoute<void>(builder: (_) => SettingsPage(app)));

  @override
  Widget build(BuildContext context) => Scaffold(
    appBar: AppBar(title: const Text('Settings')),
    body: ListenableBuilder(
      listenable: app,
      builder: (context, _) => Align(
        alignment: Alignment.topCenter,
        child: ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 520),
          child: ListView(
            padding: const EdgeInsets.all(16),
            children: [
              Text('Appearance', style: Theme.of(context).textTheme.titleMedium),
              Padding(
                padding: const EdgeInsets.only(top: 8, bottom: 24),
                child: SegmentedButton<ThemeMode>(
                  segments: const [
                    ButtonSegment(value: ThemeMode.system, label: Text('As the system')),
                    ButtonSegment(value: ThemeMode.light, label: Text('Light')),
                    ButtonSegment(value: ThemeMode.dark, label: Text('Dark')),
                  ],
                  selected: {themeMode.value},
                  onSelectionChanged: (s) => app.setTheme(s.first),
                ),
              ),
              Text('Quick export', style: Theme.of(context).textTheme.titleMedium),
              const Text('What the export button does at once; the Export… window starts from here too.'),
              ExportForm(app.export, app.setExport),
              if (hasFiles)
                ListTile(
                  contentPadding: EdgeInsets.zero,
                  title: const Text('Folder'),
                  subtitle: Text(app.export.folder),
                  trailing: TextButton(
                    onPressed: () async {
                      final d = await getDirectoryPath(initialDirectory: app.export.folder);
                      if (d != null) await app.setExport(app.export.having('folder', d));
                    },
                    child: const Text('Choose…'),
                  ),
                ),
              Align(
                alignment: Alignment.centerLeft,
                child: TextButton(
                  onPressed: () => app.setExport(const ExportOptions({})),
                  child: const Text('Back to the defaults'),
                ),
              ),
            ],
          ),
        ),
      ),
    ),
  );
}
