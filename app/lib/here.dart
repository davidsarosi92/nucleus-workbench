// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

/// The nucleus servers that run on this computer and have no connection yet.
library;

import 'dart:async';

import 'package:material_ui/material_ui.dart';

import 'connections.dart';
import 'core.dart';
import 'design.dart' show Json;
import 'export.dart' show hasFiles;
import 'marks.dart';
import 'model.dart';
import 'network.dart';
import 'words.dart';

class ServersHere extends StatefulWidget {
  const ServersHere(this.app, {super.key});
  final AppState app;

  /// Where they are looked for, on this computer alone; null: nowhere.
  static String? ports = hasFiles ? '20030-20199' : null;

  @override
  State<ServersHere> createState() => _ServersHereState();
}

class _ServersHereState extends State<ServersHere> {
  List<Json> _found = const [];
  bool _looking = false;
  late final AppLifecycleListener _life;

  @override
  void initState() {
    super.initState();
    // One may have been started meanwhile.
    _life = AppLifecycleListener(onResume: () => unawaited(_look()));
    unawaited(_look());
  }

  @override
  void dispose() {
    _life.dispose();
    super.dispose();
  }

  Future<void> _look() async {
    final ports = ServersHere.ports;
    if (_looking || ports == null) return;
    setState(() => _looking = true);
    try {
      final got = await Core.slow({'op': 'network_search', 'at': '127.0.0.1', 'ports': ports, 'job': Job('').id});
      _found = (got as List).cast();
    } on CoreError {
      // Then none is told of.
    }
    if (mounted) setState(() => _looking = false);
  }

  @override
  Widget build(BuildContext context) {
    final known = {
      for (final c in widget.app.saved)
        if (placeOf(c.target) case final p? when p.via.isEmpty) Network.keyOf(p.host, p.port),
    };
    final fresh = [
      for (final f in _found)
        if (!known.contains(Network.keyOf(f['host'] as String, f['port'] as int))) f,
    ];
    if (fresh.isEmpty) return const SizedBox.shrink();
    final t = Theme.of(context);
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Padding(
          padding: const EdgeInsets.fromLTRB(16, 12, 16, 0),
          child: Row(
            children: [
              Expanded(
                child: Text(
                  tr('On this computer'),
                  style: t.textTheme.titleSmall?.copyWith(color: t.colorScheme.outline),
                ),
              ),
              IconButton(
                tooltip: tr('Look again'),
                icon: const Icon(Icons.refresh, size: 18),
                onPressed: _looking ? null : _look,
              ),
            ],
          ),
        ),
        for (final f in fresh)
          ListTile(
            leading: const DbMark({'driver': 'nucleus'}, size: 26),
            title: Text('nucleus ${f['port']}'),
            subtitle: Text(
              [
                '${f['host']}:${f['port']}',
                if (f['release'] != '') '${f['release']}',
                tr('No connection to it yet'),
              ].join(' · '),
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
            ),
            trailing: const Icon(Icons.add),
            onTap: () => showConnectionForm(
              context,
              widget.app,
              start: {'driver': 'nucleus', 'host': f['host'], 'port': f['port'], if (f['tls'] == true) 'tls': true},
            ),
          ),
      ],
    );
  }
}
