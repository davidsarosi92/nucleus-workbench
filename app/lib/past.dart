// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

/// A table as it was.
library;

import 'package:material_ui/material_ui.dart';

import 'model.dart';
import 'words.dart';

Future<void> showPast(BuildContext context, Workspace w, DbTable t) =>
    showDialog(context: context, builder: (_) => PastDialog(w, t));

class PastDialog extends StatefulWidget {
  const PastDialog(this.w, this.t, {super.key});
  final Workspace w;
  final DbTable t;

  @override
  State<PastDialog> createState() => _PastDialogState();
}

class _PastDialogState extends State<PastDialog> {
  final _when = TextEditingController();
  late final _name = TextEditingController(text: '${widget.t.name}_restored');
  String? _error;

  @override
  void initState() {
    super.initState();
    _ago(const Duration(minutes: 5));
  }

  @override
  void dispose() {
    _when.dispose();
    _name.dispose();
    super.dispose();
  }

  void _ago(Duration d) => _when.text = '${DateTime.now().subtract(d)}'.split('.').first;

  /// The table then, or null when the time cannot be read.
  String? _then() {
    final at = DateTime.tryParse(_when.text.trim());
    if (at == null || at.isAfter(DateTime.now())) {
      setState(() => _error = tr('A time that has passed, like 2026-12-23 14:30:00.'));
      return null;
    }
    return "SELECT * FROM ${widget.t.sql} AS OF TIMESTAMP '${at.toUtc().toIso8601String()}'";
  }

  void _show() {
    final sql = _then();
    if (sql == null) return;
    Navigator.pop(context);
    widget.w.execute(sql);
  }

  void _restore() {
    final sql = _then();
    if (sql == null) return;
    final name = _name.text.trim();
    if (name.isEmpty || widget.w.tables.any((t) => t.name == name)) {
      setState(
        () => _error = name.isEmpty ? tr('The new table needs a name.') : tr('There is a table “{0}” already.', [name]),
      );
      return;
    }
    Navigator.pop(context);
    widget.w.execute('CREATE TABLE ${DbTable.quoted(name)} AS $sql');
  }

  @override
  Widget build(BuildContext context) => AlertDialog(
    title: Text(tr('“{0}” as it was', [widget.t.name])),
    scrollable: true,
    content: SizedBox(
      width: 420,
      child: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Wrap(
            spacing: 6,
            children: [
              for (final (label, d) in [
                (tr('5 minutes ago'), Duration(minutes: 5)),
                (tr('1 hour ago'), Duration(hours: 1)),
                (tr('1 day ago'), Duration(days: 1)),
              ])
                ActionChip(label: Text(label), onPressed: () => _ago(d)),
            ],
          ),
          const SizedBox(height: 12),
          TextField(
            controller: _when,
            decoration: InputDecoration(
              labelText: tr('At (your time)'),
              errorText: _error,
              errorMaxLines: 2,
              border: const OutlineInputBorder(),
            ),
          ),
          const SizedBox(height: 16),
          TextField(
            controller: _name,
            decoration: InputDecoration(
              labelText: tr('Restore into a new table'),
              helperText: tr(
                'The table of today is left as it is. The new one has the rows, not the keys and indexes.',
              ),
              helperMaxLines: 3,
              border: OutlineInputBorder(),
            ),
          ),
        ],
      ),
    ),
    actions: [
      TextButton(onPressed: () => Navigator.pop(context), child: Text(tr('Cancel'))),
      TextButton(onPressed: _restore, child: Text(tr('Restore'))),
      FilledButton(onPressed: _show, child: Text(tr('Show'))),
    ],
  );
}
