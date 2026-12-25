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
import 'words.dart';
import 'ui.dart';

/// Phones have no folders to choose: they copy, for now.
final bool hasFiles = !(Platform.isAndroid || Platform.isIOS);

const kinds = {'csv': 'CSV', 'xlsx': 'Excel (xlsx)', 'json': 'JSON', 'sql': 'SQL (INSERT)'};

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

Future<void> _write(
  BuildContext context,
  Workspace w,
  String path,
  ExportOptions o, {
  List<int>? only,
  bool? hide,
}) async {
  Map<String, dynamic>? r;
  final why = await w.exportTo(path, o, (x) => r = x, only: only, hide: hide);
  if (!context.mounted) return;
  if (why != null) return fail(context, tr('Not exported: {0}', [why]));
  if (r case final r?) {
    final replaced = r['replaced'] as int, sheets = r['sheets'] as int;
    say(
      context,
      tr('{0} rows, {1}: {2}{3}{4}', [
        count(r['rows'] as int),
        size(r['bytes'] as int),
        path,
        replaced > 0 ? tr('\n{0} characters are not in this encoding: written as “?”.', [count(replaced)]) : '',
        sheets > 1 ? tr('\nOn {0} sheets: one holds at most 1 048 576 rows.', [sheets]) : '',
      ]),
      action: SnackBarAction(label: tr('Show'), onPressed: () => _reveal(path)),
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
  if (!w.hasResult) return say(context, tr('There is no result to copy.'));
  try {
    await Clipboard.setData(ClipboardData(text: await w.copyText(header: header)));
    if (context.mounted) {
      say(context, tr('{0} rows copied{1}.', [count(w.rows), header ? tr(', with their header') : '']));
    }
  } on CoreError catch (e) {
    if (context.mounted) fail(context, e.message);
  }
}

/// Asks how and where, starting from the settings.
Future<void> showExport(BuildContext context, AppState app, Workspace w) async {
  if (!w.hasResult) return say(context, tr('There is no result to export.'));
  var o = app.export;
  final columns = ChosenColumns(w.columns.length);
  final run = w.run;
  final Set<int> people;
  try {
    people = await w.hiddenOf(run!);
  } on CoreError catch (e) {
    if (context.mounted) fail(context, e.message);
    return;
  }
  if (!context.mounted) return;
  var hide = app.veil;
  final yes = await showDialog<bool>(
    context: context,
    builder: (context) => StatefulBuilder(
      builder: (context, set) => AlertDialog(
        title: Text(tr('Export')),
        content: SizedBox(
          width: MediaQuery.sizeOf(context).width < 900 ? 420 : 780,
          child: LayoutBuilder(
            builder: (context, box) {
              final form = Column(
                mainAxisSize: MainAxisSize.min,
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  ExportForm(o, (n) => set(() => o = n)),
                  if (people.isNotEmpty)
                    CheckboxListTile(
                      contentPadding: EdgeInsets.zero,
                      controlAffinity: ListTileControlAffinity.leading,
                      dense: true,
                      title: Text(tr('Hide what is about people')),
                      subtitle: Text([for (final i in people) w.columns[i].name].join(', ')),
                      value: hide,
                      onChanged: (v) => set(() => hide = v!),
                    ),
                ],
              );
              // Beside the form where there is room: under it they are not in sight.
              if (box.maxWidth > 700) {
                return Row(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  mainAxisSize: MainAxisSize.min,
                  children: [
                    Expanded(child: SingleChildScrollView(child: form)),
                    const SizedBox(width: 24),
                    Expanded(child: ColumnsPicker(w.columns, columns, () => set(() {}))),
                  ],
                );
              }
              return ColumnsPicker(w.columns, columns, () => set(() {}), above: form);
            },
          ),
        ),
        actions: [
          cancelButton(context),
          MainButton(tr('Choose the file…'), columns.on.isEmpty ? null : () => Navigator.pop(context, true)),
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
  if (w.run != run) return fail(context, tr('Not exported: the page shows another result now.'));
  await _write(context, w, place.path, o, only: columns.only, hide: hide);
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
          decoration: InputDecoration(labelText: label),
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
        choice('kind', tr('Format'), kinds),
        if (o.kind == 'sql') ...[
          Padding(
            padding: const EdgeInsets.only(top: 12),
            child: TextFormField(
              initialValue: o.get<String>('table'),
              decoration: InputDecoration(labelText: tr('Table'), hintText: tr('The one the result is from')),
              onChanged: (v) => onChanged(o.having('table', v)),
            ),
          ),
          choice('dialect', tr('Written for'), {
            '': tr('The result’s own database'),
            'nucleus': 'nucleus',
            'postgres': 'PostgreSQL',
            'mysql': 'MySQL',
            'mariadb': 'MariaDB',
            'sqlserver': 'SQL Server',
            'oracle': 'Oracle',
          }),
        ],
        if (o.kind == 'csv' || o.kind == 'sql')
          choice('encoding', tr('Encoding'), {
            'utf-8': 'UTF-8',
            'utf-8-bom': tr('UTF-8 with a mark (BOM), for Excel'),
            'windows-1250': tr('Windows-1250 (Central European)'),
            'iso-8859-2': tr('ISO 8859-2 (Latin-2)'),
            'windows-1252': tr('Windows-1252 (Western)'),
            'utf-16le': 'UTF-16',
          }),
        if (o.kind == 'sql') ...[
          choice('crlf', tr('Line ends'), {false: tr('LF (macOS, Linux)'), true: tr('CR LF (Windows)')}),
          const SizedBox(height: 8),
          yes('header', tr('Column names in every INSERT')),
          if (o.get<bool>('header')) yes('create', tr('CREATE TABLE first, if it is not there')),
        ],
        if (o.kind == 'csv') ...[
          choice('separator', tr('Between values'), {
            ',': tr('Comma ( , )'),
            ';': tr('Semicolon ( ; )'),
            '\t': tr('Tab'),
            '|': tr('Bar ( | )'),
          }),
          choice('quote', tr('Around texts'), {
            '"': tr('Double quote ( " )'),
            "'": tr('Apostrophe ( \' )'),
            '': tr('Nothing'),
          }),
          choice('crlf', tr('Line ends'), {false: tr('LF (macOS, Linux)'), true: tr('CR LF (Windows)')}),
          choice('null', tr('NULL is written as'), {'': tr('Nothing'), 'NULL': 'NULL', r'\N': r'\N'}),
          const SizedBox(height: 8),
          yes('header', tr('Column names in the first row')),
          yes('quote_all', tr('Quote every value')),
          yes('decimal_comma', tr('Decimal comma in numbers')),
        ],
        if (o.kind == 'xlsx') ...[const SizedBox(height: 8), yes('header', tr('Column names in the first row'))],
        if (o.kind == 'json') ...[
          const SizedBox(height: 8),
          yes('header', tr('Column names with every value')),
          yes('json_lines', tr('A row a line, not one array')),
        ],
      ],
    );
  }
}

/// Which columns are exported, and in what order.
class ChosenColumns {
  ChosenColumns(int n) : order = [for (var i = 0; i < n; i++) i], on = {for (var i = 0; i < n; i++) i};
  final List<int> order;
  final Set<int> on;

  /// Null: all as they are.
  List<int>? get only {
    final all = [
      for (final i in order)
        if (on.contains(i)) i,
    ];
    return all.length == order.length && all.indexed.every((e) => e.$1 == e.$2) ? null : all;
  }
}

/// The columns, to be ticked and dragged into another order.
class ColumnsPicker extends StatelessWidget {
  const ColumnsPicker(this.columns, this.chosen, this.onChanged, {super.key, this.above});

  /// Scrolled with them: a list that scrolls inside another that does would
  /// slip from under what is dragged.
  final Widget? above;
  final List<ResultColumn> columns;
  final ChosenColumns chosen;
  final VoidCallback onChanged;

  @override
  Widget build(BuildContext context) {
    final c = Theme.of(context).colorScheme;
    final all = chosen.on.length == columns.length;
    return Material(
      type: MaterialType.transparency,
      clipBehavior: Clip.hardEdge,
      child: ReorderableListView.builder(
        shrinkWrap: true,
        buildDefaultDragHandles: false,
        itemExtent: 40,
        header: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            if (above != null) ...[above!, const SizedBox(height: 12)],
            Row(
              children: [
                Expanded(
                  child: Text(
                    all
                        ? tr('Columns: all {0}', [columns.length])
                        : tr('Columns: {0} of {1}', [chosen.on.length, columns.length]),
                    style: Theme.of(context).textTheme.titleSmall,
                  ),
                ),
                TextButton(
                  onPressed: () {
                    all ? chosen.on.clear() : chosen.on.addAll(chosen.order);
                    onChanged();
                  },
                  child: Text(all ? tr('None') : tr('All')),
                ),
              ],
            ),
            const Divider(height: 1),
          ],
        ),
        itemCount: columns.length,
        onReorderItem: (from, to) {
          chosen.order.insert(to, chosen.order.removeAt(from));
          onChanged();
        },
        itemBuilder: (context, at) {
          final i = chosen.order[at];
          void tick() {
            if (!chosen.on.remove(i)) chosen.on.add(i);
            onChanged();
          }

          return InkWell(
            key: ValueKey(i),
            onTap: tick,
            child: Row(
              children: [
                Checkbox(value: chosen.on.contains(i), onChanged: (_) => tick()),
                Expanded(child: Text(columns[i].name, overflow: TextOverflow.ellipsis)),
                const SizedBox(width: 8),
                ConstrainedBox(
                  constraints: const BoxConstraints(maxWidth: 110),
                  child: Text(
                    columns[i].type,
                    overflow: TextOverflow.ellipsis,
                    style: TextStyle(fontSize: 11, color: c.outline),
                  ),
                ),
                ReorderableDragStartListener(
                  index: at,
                  child: const MouseRegion(
                    cursor: SystemMouseCursors.grab,
                    child: Padding(padding: EdgeInsets.all(10), child: Icon(Icons.drag_indicator, size: 18)),
                  ),
                ),
              ],
            ),
          );
        },
      ),
    );
  }
}
