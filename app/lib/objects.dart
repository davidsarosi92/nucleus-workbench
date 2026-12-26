// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

/// Views, functions, procedures, triggers: what a schema has beside its
/// tables. Each opens as the SQL that makes it, to be changed and run.
library;

import 'dart:async';

import 'package:material_ui/material_ui.dart';

import 'core.dart';
import 'design.dart';
import 'model.dart';
import 'words.dart';
import 'ui.dart';

/// The kinds this database has: word, label, template.
List<Json> objectSorts(Workspace w) => ((w.design?['objects'] as List?) ?? const []).cast<Json>();

IconData objectIcon(String word) => switch (word) {
  'VIEW' || 'MATERIALIZED VIEW' => Icons.visibility_outlined,
  'TRIGGER' || 'EVENT' || 'EVENT TRIGGER' => Icons.bolt,
  'SEQUENCE' => Icons.pin_outlined,
  'TYPE' => Icons.category_outlined,
  _ => Icons.functions,
};

/// Its SQL on a page of its own; nothing is run.
Future<void> openObject(BuildContext context, AppState app, Workspace w, Json object) async {
  try {
    final sql = await Core.slow({'op': 'object_text', 'conn': w.conn, 'schema': w.schema, 'object': object}) as String;
    app.page(w, sql);
  } on CoreError catch (e) {
    if (context.mounted) fail(context, e.message);
  }
}

/// A view's SQL, from wherever it is seen as a table.
Future<void> openView(BuildContext context, AppState app, Workspace w, DbTable view) async {
  final schema = view.schema.isEmpty ? w.schema : view.schema;
  try {
    final all = await Core.slow({'op': 'objects', 'conn': w.conn, 'schema': schema}) as List;
    final object = all.cast<Json>().where((o) => '${o['word']}'.endsWith('VIEW') && o['name'] == view.name).firstOrNull;
    if (object == null) throw CoreError(tr('{0} is not there any more.', [view.name]));
    final sql = await Core.slow({'op': 'object_text', 'conn': w.conn, 'schema': schema, 'object': object}) as String;
    app.page(w, sql, schema: schema);
  } on CoreError catch (e) {
    if (context.mounted) fail(context, e.message);
  }
}

Future<void> dropObject(BuildContext context, AppState app, Workspace w, Json object) async {
  final sql = 'DROP ${object['word']} ${object['path']}';
  final yes = await showDialog<bool>(
    context: context,
    builder: (context) => AlertDialog(
      scrollable: true,
      title: Text(tr('Drop {0}?', [object['name']])),
      content: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        mainAxisSize: MainAxisSize.min,
        children: [
          Text(tr('What uses it stops working. To have it back, open it first and keep its SQL.')),
          const SizedBox(height: 12),
          SqlView(w.conn, sql),
        ],
      ),
      actions: [cancelButton(context), MainButton(tr('Drop'), () => Navigator.pop(context, true), loses: true)],
    ),
  );
  if (yes != true || !context.mounted) return;
  await applyDesign(
    context,
    app,
    w,
    {'op': 'object_drop', 'object': object},
    sql: sql,
    done: tr('{0} is dropped.', [object['name']]),
  );
}

/// The objects under the tables: read when they are first asked for, and
/// again when the tables are.
class ObjectList extends ChangeNotifier {
  ObjectList(this.app, this.w);
  final AppState app;
  final Workspace w;

  bool open = false;
  List<Json>? all;
  String? error;
  List<DbTable>? _of;
  bool _gone = false;

  @override
  void dispose() {
    _gone = true;
    super.dispose();
  }

  Future<void> _read() async {
    final of = _of = w.tables;
    List<Json>? found;
    String? why;
    try {
      found = (await Core.slow({'op': 'objects', 'conn': w.conn, 'schema': w.schema}) as List).cast<Json>();
    } on CoreError catch (e) {
      why = e.message;
    }
    if (_gone || !identical(of, _of)) return;
    all = found;
    error = why;
    notifyListeners();
  }

  /// A line each, as high as a table's.
  List<Widget> lines(BuildContext context, {required String words, required bool touch}) {
    final sorts = objectSorts(w);
    if (sorts.isEmpty || w.linkState == 'connecting') return const [];
    final c = Theme.of(context).colorScheme;
    final size = touch ? 15.0 : 13.0;
    if (open && !identical(_of, w.tables)) scheduleMicrotask(_read);
    Widget note(String text) => Padding(
      padding: const EdgeInsets.only(left: 36, right: 8),
      child: Align(
        alignment: Alignment.centerLeft,
        child: Text(
          text,
          maxLines: 1,
          overflow: TextOverflow.ellipsis,
          style: TextStyle(fontSize: size, color: c.outline),
        ),
      ),
    );
    final labels = [for (final s in sorts) tr((s['label'] as String).toLowerCase())].join(', ');
    return [
      InkWell(
        onTap: () {
          open = !open;
          notifyListeners();
        },
        child: Padding(
          padding: const EdgeInsets.only(left: 8, right: 8),
          child: Row(
            children: [
              Icon(open ? Icons.expand_more : Icons.chevron_right, size: 16, color: c.outline),
              const SizedBox(width: 4),
              Expanded(
                child: Text(
                  '${labels[0].toUpperCase()}${labels.substring(1)}',
                  overflow: TextOverflow.ellipsis,
                  style: TextStyle(fontSize: size, color: c.outline),
                ),
              ),
            ],
          ),
        ),
      ),
      if (open)
        if (error case final e?)
          Tooltip(message: e, child: note(e))
        else if (all == null)
          note(tr('Reading…'))
        else if (all!.isEmpty)
          note(tr('None yet'))
        else
          for (final o in all!)
            if (words.isEmpty || '${o['name']} ${o['table']}'.toLowerCase().contains(words))
              _line(context, o, c, size, touch),
    ];
  }

  Widget _line(BuildContext context, Json o, ColorScheme c, double size, bool touch) {
    final word = o['word'] as String, table = o['table'] as String;
    return InkWell(
      onTap: () => openObject(context, app, w, o),
      child: Padding(
        padding: const EdgeInsets.only(left: 28, right: 4),
        child: Row(
          children: [
            Tooltip(
              message: tr(word.toLowerCase()),
              child: Icon(objectIcon(word), size: touch ? 18 : 14, color: c.primary),
            ),
            const SizedBox(width: 8),
            Expanded(
              child: Text.rich(
                TextSpan(
                  text: o['name'] as String,
                  children: [
                    if (table.isNotEmpty)
                      TextSpan(
                        text: tr('  on {0}', [table]),
                        style: TextStyle(color: c.outline),
                      ),
                  ],
                ),
                overflow: TextOverflow.ellipsis,
                style: TextStyle(fontSize: size),
              ),
            ),
            if (o['broken'] == true)
              Tooltip(
                message: tr('It does not work as it is: open it to see why'),
                child: Icon(Icons.error_outline, size: 14, color: c.error),
              ),
            SizedBox.square(
              dimension: touch ? 48 : 26,
              child: PopupMenuButton<VoidCallback>(
                tooltip: tr('More'),
                padding: EdgeInsets.zero,
                iconSize: touch ? 20 : 15,
                icon: const Icon(Icons.more_vert),
                onSelected: (f) => f(),
                itemBuilder: (_) => [
                  if (word.endsWith('VIEW'))
                    PopupMenuItem(
                      enabled: !w.running,
                      value: () => w.execute('SELECT * FROM ${o['path']}'),
                      child: Text(tr('Show rows')),
                    ),
                  PopupMenuItem(value: () => openObject(context, app, w, o), child: Text(tr('Open its SQL'))),
                  PopupMenuItem(value: () => dropObject(context, app, w, o), child: Text(tr('Drop…'))),
                ],
              ),
            ),
          ],
        ),
      ),
    );
  }
}
