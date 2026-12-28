// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

/// What comes again and again, so that it looks and acts the same
/// everywhere. The rules are in CONTRIBUTING.md, "The interface";
/// `tools/ui.py` looks after them.
library;

import 'package:material_ui/material_ui.dart';

import 'editor.dart' show SqlController;
import 'status_bar.dart';
import 'words.dart';

/// A file's name, of whatever something is called.
String plainName(String s) => s.replaceAll(RegExp(r'[<>:"/\\|?*\x00-\x1f]+'), '-');

// ---------------------------------------------------------------- buttons

/// Leaves everything as it is. The first of a dialog's buttons.
Widget cancelButton(BuildContext context) =>
    TextButton(onPressed: () => Navigator.pop(context), child: Text(tr('Cancel')));

/// Of a dialog that only tells something.
Widget closeButton(BuildContext context) =>
    FilledButton(onPressed: () => Navigator.pop(context), child: Text(tr('Close')));

/// What the dialog or the page is for: one of a kind, and the last. Red if
/// it [loses] something that cannot be had back.
class MainButton extends StatelessWidget {
  const MainButton(this.label, this.onPressed, {this.loses = false, super.key});
  final String label;
  final VoidCallback? onPressed;
  final bool loses;

  @override
  Widget build(BuildContext context) {
    final c = Theme.of(context).colorScheme;
    return FilledButton(
      style: loses ? FilledButton.styleFrom(backgroundColor: c.error, foregroundColor: c.onError) : null,
      onPressed: onPressed,
      child: Text(label),
    );
  }
}

/// Another way to go on, between the two.
class OtherButton extends StatelessWidget {
  const OtherButton(this.label, this.onPressed, {this.loses = false, super.key});
  final String label;
  final VoidCallback? onPressed;
  final bool loses;

  @override
  Widget build(BuildContext context) => TextButton(
    style: loses ? TextButton.styleFrom(foregroundColor: Theme.of(context).colorScheme.error) : null,
    onPressed: onPressed,
    child: Text(label),
  );
}

/// The buttons of a whole page, where a dialog has them too; beside them
/// what keeps the main one from being pressed. A `Scaffold`'s
/// `bottomNavigationBar`: what is said for a moment stays above it.
class PageBar extends StatelessWidget {
  const PageBar({required this.children, this.wrong, super.key});
  final List<Widget> children;
  final String? wrong;

  @override
  Widget build(BuildContext context) {
    final c = Theme.of(context).colorScheme;
    final buttons = Wrap(alignment: WrapAlignment.end, spacing: 8, children: children);
    return Material(
      color: c.surface,
      child: Padding(
        // Above a phone's keyboard.
        padding: EdgeInsets.only(bottom: MediaQuery.viewInsetsOf(context).bottom),
        child: SafeArea(
          top: false,
          child: Column(
            mainAxisSize: MainAxisSize.min,
            children: [
              const Divider(height: 1),
              Padding(
                padding: const EdgeInsets.fromLTRB(16, 8, 16, 8),
                child: Row(
                  children: [
                    if (wrong case final why?) ...[
                      Expanded(
                        child: Text(
                          why,
                          maxLines: 2,
                          overflow: TextOverflow.ellipsis,
                          style: TextStyle(color: c.error, fontSize: 13),
                        ),
                      ),
                      const SizedBox(width: 8),
                      buttons,
                    ] else
                      // In two rows where they have no room in one.
                      Expanded(child: buttons),
                  ],
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}

// --------------------------------------------------------------- messages

/// Why a page or a form cannot show or do what it is for; what is wrong with
/// one field stands under it, as its `errorText`.
class Wrong extends StatelessWidget {
  const Wrong(this.why, {super.key});
  final String why;

  @override
  Widget build(BuildContext context) {
    final c = Theme.of(context).colorScheme;
    return Container(
      margin: const EdgeInsets.only(bottom: 12),
      padding: const EdgeInsets.all(12),
      decoration: BoxDecoration(color: c.errorContainer, borderRadius: BorderRadius.circular(8)),
      child: SelectableText(why, style: TextStyle(color: c.onErrorContainer)),
    );
  }
}

/// Says for a moment what was done, or a hint.
void say(BuildContext context, String text, {SnackBarAction? action}) {
  if (context.mounted) _bar(context, text, action: action);
}

/// Says what could not be done, until it is closed or has been there for a
/// while; what is long is told in a dialog, to be read and copied.
void fail(BuildContext context, String why) {
  if (!context.mounted) return;
  if (why.length > 200 || '\n'.allMatches(why).length > 1) {
    showTold(context, tr('It could not be done'), why).ignore();
  } else {
    _bar(context, why, bad: true);
  }
}

/// Tells something longer.
Future<void> showTold(BuildContext context, String title, String text) => showDialog<void>(
  context: context,
  builder: (context) =>
      AlertDialog(scrollable: true, title: Text(title), content: SelectableText(text), actions: [closeButton(context)]),
);

/// Above the status bar: its Stop stays free.
void _bar(BuildContext context, String text, {bool bad = false, SnackBarAction? action}) {
  // Under the bars of a phone is the strip its system keeps for gestures.
  final view = View.of(context), c = Theme.of(context).colorScheme;
  final bottom = small(context) ? 112 + view.viewPadding.bottom / view.devicePixelRatio : 44.0;
  ScaffoldMessenger.of(context)
    ..hideCurrentSnackBar()
    ..showSnackBar(
      SnackBar(
        content: Row(
          children: [
            if (bad) ...[Icon(Icons.error_outline, size: 18, color: c.onErrorContainer), const SizedBox(width: 10)],
            Expanded(
              child: Text(
                text,
                maxLines: 5,
                overflow: TextOverflow.ellipsis,
                style: bad ? TextStyle(color: c.onErrorContainer) : null,
              ),
            ),
          ],
        ),
        backgroundColor: bad ? c.errorContainer : null,
        action: action,
        showCloseIcon: bad,
        closeIconColor: bad ? c.onErrorContainer : null,
        duration: Duration(seconds: bad ? 15 : 6),
        behavior: SnackBarBehavior.floating,
        margin: EdgeInsets.fromLTRB(16, 0, 16, bottom),
      ),
    );
}

/// There is nothing to show here, and what to do about it; or, before it is
/// known, that it is being asked.
class Nothing extends StatelessWidget {
  const Nothing(String this.text, {super.key});
  const Nothing.yet({super.key}) : text = null;
  final String? text;

  @override
  Widget build(BuildContext context) => Center(
    child: switch (text) {
      null => const CircularProgressIndicator(),
      final t => Padding(
        padding: const EdgeInsets.all(24),
        child: Text(
          t,
          textAlign: TextAlign.center,
          style: TextStyle(color: Theme.of(context).colorScheme.onSurfaceVariant),
        ),
      ),
    },
  );
}

/// Explains what stands above it; [strong] where it warns.
class Hint extends StatelessWidget {
  const Hint(this.text, {this.strong = false, super.key});
  final String text;
  final bool strong;

  @override
  Widget build(BuildContext context) {
    final c = Theme.of(context).colorScheme;
    return Padding(
      padding: const EdgeInsets.only(top: 6, bottom: 4),
      child: Text(text, style: TextStyle(fontSize: 12.5, color: strong ? c.error : c.onSurfaceVariant)),
    );
  }
}

// ------------------------------------------------------------------ looks

/// SQL and what else is code: the first of these that the system has.
const codeFont = 'Menlo';
const codeFonts = ['Consolas', 'DejaVu Sans Mono', 'Roboto Mono', 'monospace'];

/// Fields and dialogs alike, without a word where they are used.
ThemeData workbenchTheme(Brightness b) => ThemeData(
  colorScheme: ColorScheme.fromSeed(seedColor: const Color(0xFF0891B2), brightness: b),
  visualDensity: VisualDensity.compact,
  // On every system alike, however many buttons are beside it.
  appBarTheme: const AppBarThemeData(centerTitle: false),
  inputDecorationTheme: const InputDecorationThemeData(border: OutlineInputBorder(), isDense: true),
  dialogTheme: const DialogThemeData(
    insetPadding: EdgeInsets.all(16),
    constraints: BoxConstraints(minWidth: 280, maxWidth: 560),
  ),
);

/// Whether one of the statements drops rows, or a column of them.
bool losesRows(Iterable<String> statements) =>
    statements.any(RegExp(r'\bDROP (?:TABLE|COLUMN)\b', caseSensitive: false).hasMatch);

/// Statements in their colours, to be read and copied: those of a
/// connection know its tables, others are coloured by their words alone.
class SqlView extends StatefulWidget {
  const SqlView(this.conn, this.sql, {this.size = 13, this.maxLines, super.key});
  final int? conn;
  final String sql;
  final double size;
  final int? maxLines;

  @override
  State<SqlView> createState() => _SqlViewState();
}

class _SqlViewState extends State<SqlView> {
  late final _text = SqlController(widget.conn, text: widget.sql);

  @override
  void didUpdateWidget(SqlView old) {
    super.didUpdateWidget(old);
    if (_text.text != widget.sql) _text.text = widget.sql;
  }

  @override
  void dispose() {
    _text.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => TextField(
    controller: _text,
    readOnly: true,
    minLines: 1,
    maxLines: widget.maxLines,
    style: TextStyle(fontFamily: codeFont, fontFamilyFallback: codeFonts, fontSize: widget.size, height: 1.4),
    decoration: const InputDecoration.collapsed(hintText: null),
  );
}
