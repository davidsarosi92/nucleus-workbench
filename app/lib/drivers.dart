// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

/// Drivers for other databases, and the Java they run with: one of those
/// known, one found in Maven Central, or the user's own files. Nothing is
/// asked of the internet before a button says so.
library;

import 'dart:async';

import 'package:file_selector/file_selector.dart';
import 'package:material_ui/material_ui.dart';

import 'core.dart';
import 'design.dart' show Json;
import 'files.dart' show JobDialog;
import 'marks.dart';
import 'model.dart' show Job;
import 'status_bar.dart' show size;
import 'ui.dart';
import 'words.dart';

/// Does [order] as a job that is shown and can be stopped; null: it was.
Future<dynamic> _job(BuildContext context, String what, Json order) async {
  final job = Job(what);
  final answer = Core.slow({...order, 'job': job.id});
  unawaited(
    showDialog<void>(
      context: context,
      barrierDismissible: false,
      builder: (_) => JobDialog(job, answer.then<void>((_) {}, onError: (_) {})),
    ),
  );
  try {
    return await answer;
  } on CoreError {
    if (job.stopping) return null;
    rethrow;
  }
}

String _host(String url) => Uri.tryParse(url)?.host ?? url;

/// Whether there is a Java to run drivers with, downloaded now if the user
/// wants it.
Future<bool> haveJava(BuildContext context) async {
  final java = (await Core.slow({'op': 'driver_sources'}) as Json)['java'] as Json;
  if (java['path'] != null) return true;
  if (!context.mounted) return false;
  return fetchJava(context, java['offer'] as Json?);
}

Future<bool> fetchJava(BuildContext context, Json? offer) async {
  if (offer == null) {
    throw CoreError(tr('Drivers need Java 17 or newer: install it on this computer.'));
  }
  final yes = await showDialog<bool>(
    context: context,
    builder: (context) => AlertDialog(
      scrollable: true,
      title: Text(tr('Download Java?')),
      content: Text(
        tr(
          'Drivers run in Java. Java {0} ({1}) is downloaded from {2} into the app’s own folder; nothing else on this computer changes.',
          [offer['version'], size(offer['size'] as int), _host(offer['url'] as String)],
        ),
      ),
      actions: [cancelButton(context), MainButton(tr('Download'), () => Navigator.pop(context, true))],
    ),
  );
  if (yes != true || !context.mounted) return false;
  return await _job(context, tr('Java'), {'op': 'java_fetch'}) != null;
}

/// Asks for a driver and adds it; its id, or null.
Future<String?> addDriver(BuildContext context) async {
  final sources = await Core.slow({'op': 'driver_sources'}) as Json;
  if (!context.mounted) return null;
  final chosen = await showDialog<Object>(context: context, builder: (_) => _Picker(sources));
  if (chosen == null || !context.mounted) return null;
  if (chosen == _files) return _fromFiles(context);
  final plan = await showDialog<Json>(
    context: context,
    builder: (_) => _Plan(chosen as _Choice, sources['java'] as Json),
  );
  if (plan == null || !context.mounted) return null;
  final d = await _job(context, tr('Downloading the driver'), {'op': 'driver_fetch', 'plan': plan}) as Json?;
  return d?['id'] as String?;
}

Future<String?> _fromFiles(BuildContext context) async {
  final files = await openFiles(
    acceptedTypeGroups: [
      XTypeGroup(label: tr('JDBC driver'), extensions: ['jar']),
    ],
  );
  if (files.isEmpty || !context.mounted) return null;
  final yes = await showDialog<bool>(
    context: context,
    builder: (context) => AlertDialog(
      scrollable: true,
      title: Text(tr('Add this driver?')),
      content: Text(
        tr(
          '{0}\n\nA driver is a program: it runs with your rights on this computer. Add only one from the database’s maker or another source you trust.',
          [files.map((f) => f.name).join('\n')],
        ),
      ),
      actions: [cancelButton(context), MainButton(tr('Add'), () => Navigator.pop(context, true))],
    ),
  );
  if (yes != true || !context.mounted || !await haveJava(context)) return null;
  final d = await Core.slow({
    'op': 'driver_add',
    'files': [for (final f in files) f.path],
  }) as Json;
  return d['id'] as String;
}

const _files = 'files';

/// A database known by its [name], or what Maven calls [maven].
class _Choice {
  const _Choice.known(String this.name) : maven = null;
  const _Choice.maven(String this.maven) : name = null;
  final String? name, maven;
}

class _Picker extends StatefulWidget {
  const _Picker(this.sources);
  final Json sources;

  @override
  State<_Picker> createState() => _PickerState();
}

class _PickerState extends State<_Picker> {
  final _text = TextEditingController();

  /// What Maven Central has for [_asked].
  List<Json>? _hits;
  String _asked = '';
  String? _error;
  bool _busy = false;

  @override
  void dispose() {
    _text.dispose();
    super.dispose();
  }

  Future<void> _search() async {
    final text = _text.text.trim();
    if (text.isEmpty || _busy) return;
    setState(() {
      _busy = true;
      _error = _hits = null;
      _asked = text;
    });
    try {
      _hits = (await Core.slow({'op': 'driver_search', 'text': text}) as List).cast();
    } on CoreError catch (e) {
      _error = e.message;
    }
    if (mounted) setState(() => _busy = false);
  }

  void _take(_Choice c) => Navigator.pop<Object>(context, c);

  @override
  Widget build(BuildContext context) {
    final c = Theme.of(context).colorScheme;
    final text = _text.text.trim(), low = text.toLowerCase();
    final known = [
      for (final d in (widget.sources['known'] as List).cast<Json>())
        if ('${d['name']} ${d['maven']} ${d['address']}'.toLowerCase().contains(low)) d,
    ];
    final named = RegExp(r'^[\w.-]+:[\w.-]+(:[\w.+-]+){0,2}$').hasMatch(text) && !low.startsWith('jdbc:');
    Widget head(String s) => Padding(
      padding: const EdgeInsets.fromLTRB(0, 12, 0, 4),
      child: Text(s, style: Theme.of(context).textTheme.labelLarge?.copyWith(color: c.primary)),
    );
    Widget line(Widget mark, String title, String under, _Choice choice) => ListTile(
      dense: true,
      contentPadding: const EdgeInsets.symmetric(horizontal: 4),
      leading: mark,
      title: Text(title, overflow: TextOverflow.ellipsis),
      subtitle: Text(under, maxLines: 1, overflow: TextOverflow.ellipsis),
      onTap: () => _take(choice),
    );
    return AlertDialog(
      title: Text(tr('Add a driver')),
      content: SizedBox(
        width: 520,
        height: 440,
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            TextField(
              controller: _text,
              autofocus: true,
              autocorrect: false,
              enableSuggestions: false,
              decoration: InputDecoration(labelText: tr('Database'), prefixIcon: const Icon(Icons.search, size: 18)),
              onChanged: (_) => setState(() {}),
              onSubmitted: (_) => _search(),
            ),
            const SizedBox(height: 4),
            Expanded(
              child: ListView(
                children: [
                  if (known.isNotEmpty) head(tr('Known')),
                  for (final d in known)
                    line(
                      DbMark({'driver': 'jdbc', 'url': d['address']}),
                      d['name'] as String,
                      d['maven'] as String,
                      _Choice.known(d['name'] as String),
                    ),
                  if (text.isNotEmpty) ...[
                    head('Maven Central'),
                    if (named)
                      line(const Icon(Icons.tag, size: 16), text, tr('By its name in Maven'), _Choice.maven(text)),
                    if (_busy) const LinearProgressIndicator(),
                    if (_error case final e?) Wrong(e),
                    if (_asked == text && _hits != null) ...[
                      if (_hits!.isEmpty)
                        Text(
                          tr('Nothing was found. Try the database’s name alone, or add the .jar its maker gives.'),
                          style: TextStyle(color: c.outline),
                        )
                      else
                        Text(
                          tr('Anyone can publish here: look whether the group under the name is the maker’s.'),
                          style: TextStyle(color: c.outline, fontSize: 12),
                        ),
                      for (final h in _hits!)
                        line(
                          const Icon(Icons.inventory_2_outlined, size: 16),
                          '${h['artifact']}',
                          '${h['group']} · ${h['version']}',
                          _Choice.maven('${h['group']}:${h['artifact']}'),
                        ),
                    ],
                  ],
                ],
              ),
            ),
          ],
        ),
      ),
      actions: [
        cancelButton(context),
        OtherButton(tr('From files…'), () => Navigator.pop<Object>(context, _files)),
        MainButton(tr('Search Maven Central'), text.isEmpty || _busy ? null : _search),
      ],
    );
  }
}

/// What would be downloaded for a choice, and from where.
class _Plan extends StatefulWidget {
  const _Plan(this.choice, this.java);
  final _Choice choice;
  final Json java;

  @override
  State<_Plan> createState() => _PlanState();
}

class _PlanState extends State<_Plan> {
  Json? _plan;
  List<(String, bool)> _versions = const [];
  String? _version, _error;
  Job? _job;

  @override
  void initState() {
    super.initState();
    _look();
  }

  @override
  void dispose() {
    _stop();
    super.dispose();
  }

  void _stop() {
    if (_job case final j?) Core.stopJob(j.id);
  }

  Future<void> _look() async {
    _stop();
    final job = _job = Job('');
    setState(() => _plan = _error = null);
    try {
      var what = widget.choice.name ?? widget.choice.maven!;
      if (widget.choice.maven != null) {
        final parts = what.split(':');
        if (_versions.isEmpty && parts.length == 2) {
          final all = await Core.slow({'op': 'driver_versions', 'maven': what}) as List;
          if (_job != job || !mounted) return;
          _versions = [for (final v in all.cast<List<dynamic>>()) (v[0] as String, v[1] as bool)];
          _version = (_versions.where((v) => v.$2).firstOrNull ?? _versions.firstOrNull)?.$1;
        }
        if (_version != null) what = '${parts[0]}:${parts[1]}:$_version';
      }
      final plan = await Core.slow({'op': 'driver_plan', 'what': what, 'job': job.id}) as Json;
      if (_job == job) _plan = plan;
    } on CoreError catch (e) {
      if (_job == job) _error = e.message;
    }
    if (_job != job) return;
    _job = null;
    if (mounted) setState(() {});
  }

  @override
  Widget build(BuildContext context) {
    final c = Theme.of(context).colorScheme, p = _plan;
    final files = (p?['files'] as List? ?? const []).cast<Json>();
    final missing = (p?['missing'] as List? ?? const []).cast<String>();
    final offer = widget.java['path'] == null ? widget.java['offer'] as Json? : null;
    final noJava = widget.java['path'] == null && offer == null;
    final total = files.fold<int>(offer?['size'] as int? ?? 0, (n, f) => n + (f['size'] as int));
    Widget file(String name, int bytes, String url) => Padding(
      padding: const EdgeInsets.symmetric(vertical: 2),
      child: Tooltip(
        message: url,
        child: Row(
          children: [
            Expanded(child: Text(name, overflow: TextOverflow.ellipsis)),
            const SizedBox(width: 8),
            Text(
              '${_host(url)}${bytes > 0 ? ' · ${size(bytes)}' : ''}',
              style: TextStyle(color: c.outline, fontSize: 12),
            ),
          ],
        ),
      ),
    );
    return AlertDialog(
      scrollable: true,
      title: Text(widget.choice.name ?? widget.choice.maven!.split(':').take(2).join(':')),
      content: SizedBox(
        width: 520,
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            if (_versions.isNotEmpty) ...[
              DropdownButtonFormField<String>(
                initialValue: _version,
                isExpanded: true,
                menuMaxHeight: 360,
                decoration: InputDecoration(labelText: tr('Version')),
                items: [
                  for (final (v, done) in _versions)
                    DropdownMenuItem(
                      value: v,
                      child: Text(done ? v : tr('{0} (not a finished one)', [v]), overflow: TextOverflow.ellipsis),
                    ),
                ],
                onChanged: (v) {
                  _version = v;
                  _look();
                },
              ),
              const SizedBox(height: 12),
            ],
            if (_error case final e?) Wrong(e),
            if (noJava) Wrong(tr('Drivers need Java 17 or newer: install it on this computer.')),
            if (p == null && _error == null) ...[
              Text(tr('Finding out what it needs…')),
              const SizedBox(height: 8),
              const LinearProgressIndicator(),
            ],
            if (p != null) ...[
              if ('${p['licence']}'.isNotEmpty) ...[
                Text(tr('Its licence: {0}', [p['licence']])),
                const SizedBox(height: 10),
              ],
              if (missing.isNotEmpty) ...[
                Text(
                  tr('Not found, and it may not work without: {0}', [missing.join(', ')]),
                  style: TextStyle(color: c.error),
                ),
                const SizedBox(height: 10),
              ],
              Text(
                widget.choice.name != null
                    ? tr('A driver is a program: it runs with your rights on this computer.')
                    : tr(
                        'A driver is a program: it runs with your rights on this computer. Add only one from the database’s maker or another source you trust.',
                      ),
                style: TextStyle(color: c.outline),
              ),
              const SizedBox(height: 10),
              if (offer != null) file('Java ${offer['version']}', offer['size'] as int, offer['url'] as String),
              for (final f in files) file(f['name'] as String, f['size'] as int, (f['urls'] as List).first as String),
            ],
          ],
        ),
      ),
      actions: [
        cancelButton(context),
        MainButton(
          p == null ? tr('Download') : tr('Download {0}', [size(total)]),
          p == null || noJava ? null : () => Navigator.pop(context, p),
        ),
      ],
    );
  }
}

/// Which Java drivers run with, in the settings.
class JavaLine extends StatefulWidget {
  const JavaLine({super.key});

  @override
  State<JavaLine> createState() => JavaLineState();
}

class JavaLineState extends State<JavaLine> {
  Json? _sources;
  String? _error;

  @override
  void initState() {
    super.initState();
    look();
  }

  Future<void> look() => _do(() async {});

  Future<void> _do(Future<void> Function() f) async {
    String? error;
    try {
      await f();
      _sources = await Core.slow({'op': 'driver_sources'}) as Json;
    } on CoreError catch (e) {
      error = e.message;
    }
    if (mounted) setState(() => _error = error);
  }

  @override
  Widget build(BuildContext context) {
    final java = _sources?['java'] as Json?, offer = java?['offer'] as Json?;
    final own = java?['own'] == true;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        if (_error case final e?) Wrong(e),
        if (java != null)
          ListTile(
            contentPadding: EdgeInsets.zero,
            title: Text(java['path'] == null ? tr('No Java yet') : 'Java ${java['version']}'),
            subtitle: Text(
              java['path'] == null
                  ? tr('Drivers run in it. It is downloaded with the first one.')
                  : own
                  ? tr('Downloaded by the app')
                  : '${java['path']}',
              maxLines: 2,
              overflow: TextOverflow.ellipsis,
            ),
            trailing: Row(
              mainAxisSize: MainAxisSize.min,
              children: [
                if (offer != null)
                  OtherButton(tr('Download {0}…', [offer['version']]), () => _do(() => fetchJava(context, offer))),
                if (own)
                  IconButton(
                    tooltip: tr('Remove'),
                    icon: const Icon(Icons.delete_outline),
                    onPressed: () => _do(() => Core.slow({'op': 'java_remove'})),
                  ),
              ],
            ),
          ),
      ],
    );
  }
}
