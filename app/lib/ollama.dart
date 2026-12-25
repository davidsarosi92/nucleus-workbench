// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

/// Models downloaded through Ollama, for whoever has none: a few that were
/// tried with SQL, or any other by its name. Ollama fetches and keeps them;
/// the workbench asks it to, and shows how far it is.
library;

import 'dart:async';
import 'dart:ffi';
import 'dart:io';

import 'package:ffi/ffi.dart';
import 'package:material_ui/material_ui.dart';

import 'assistant.dart';
import 'core.dart';
import 'model.dart';
import 'ui.dart';
import 'words.dart';

/// A model worth offering: [bytes] to download, and from how much [memory]
/// of the computer it runs beside other programs.
typedef Offered = ({String name, int bytes, int memory});

const _gb = 1000 * 1000 * 1000, _gib = 1 << 30;

/// From the smallest. All under the Apache 2.0 licence.
const offered = <Offered>[
  (name: 'qwen2.5-coder:1.5b', bytes: 986 * 1000 * 1000, memory: 4 * _gib),
  (name: 'qwen2.5-coder:7b', bytes: 47 * _gb ~/ 10, memory: 12 * _gib),
  (name: 'qwen3-coder:30b', bytes: 19 * _gb, memory: 32 * _gib),
];

/// The largest that suits a computer of this much [memory]; null: not known.
Offered? suited(int? memory) =>
    memory == null ? null : offered.where((m) => m.memory <= memory * 1.05).lastOrNull ?? offered.first;

/// How much memory this computer has, in bytes; null: it does not say.
Future<int?> memoryHere() async {
  try {
    if (Platform.isMacOS) {
      final r = await Process.run('/usr/sbin/sysctl', ['-n', 'hw.memsize']);
      return int.tryParse('${r.stdout}'.trim());
    }
    if (Platform.isLinux) {
      final t = await File('/proc/meminfo').readAsString();
      final kb = RegExp(r'^MemTotal:\s+(\d+) kB', multiLine: true).firstMatch(t)?[1];
      return kb == null ? null : int.parse(kb) * 1024;
    }
    if (Platform.isWindows) {
      final ask = DynamicLibrary.open('kernel32.dll')
          .lookupFunction<Int32 Function(Pointer<Uint64>), int Function(Pointer<Uint64>)>(
            'GetPhysicallyInstalledSystemMemory',
          );
      final kb = calloc<Uint64>();
      try {
        return ask(kb) == 0 ? null : kb.value * 1024;
      } finally {
        calloc.free(kb);
      }
    }
  } on Object {
    // Then none is said to suit it best.
  }
  return null;
}

/// As sizes of downloads are told: by thousands.
String inGb(int bytes) =>
    bytes < _gb ? '${(bytes / 1e6).round()} MB' : '${(bytes / _gb).toStringAsFixed(bytes < 10 * _gb ? 1 : 0)} GB';

/// The one download there may be. It goes on while the settings are closed;
/// broken off, Ollama keeps what it has and goes on from there.
class Pull extends ChangeNotifier {
  String? model, error;
  int done = 0, total = 0;

  /// The model that came last.
  String? came;
  StreamSubscription<void>? _coming;

  bool get busy => _coming != null;

  void start(AppState app, String name) {
    if (busy) return;
    final from = app.assistant;
    model = name;
    error = came = null;
    done = total = 0;
    _coming = from
        .pull(name)
        .listen(
          (p) {
            done = p.$1;
            total = p.$2;
            notifyListeners();
          },
          onError: (Object e) {
            _coming = null;
            error = e is CoreError ? e.message : '$e';
            notifyListeners();
          },
          onDone: () async {
            _coming = null;
            came = name;
            // Unless another was chosen meanwhile.
            if (app.assistant.address == from.address && app.assistant.model == from.model) {
              await app.setAssistant(Assistant(on: app.assistant.on, address: from.address, model: name));
            }
            notifyListeners();
          },
          cancelOnError: true,
        );
    notifyListeners();
  }

  void stop() {
    unawaited(_coming?.cancel());
    _coming = null;
    notifyListeners();
  }
}

/// What can be downloaded, and how far it is.
class ModelDownloads extends StatefulWidget {
  const ModelDownloads(this.app, this.here, {super.key});
  final AppState app;

  /// The models Ollama already has.
  final List<String> here;

  @override
  State<ModelDownloads> createState() => _ModelDownloadsState();
}

class _ModelDownloadsState extends State<ModelDownloads> {
  final _name = TextEditingController();
  int? _memory;

  Pull get _pull => widget.app.pull;

  @override
  void initState() {
    super.initState();
    if (widget.app.assistant.isHere) {
      unawaited(
        memoryHere().then((m) {
          if (mounted) setState(() => _memory = m);
        }),
      );
    }
  }

  @override
  void dispose() {
    _name.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: _pull,
    builder: (context, _) {
      final text = Theme.of(context).textTheme, best = suited(_memory);
      final name = _name.text.trim();
      return Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Text(tr('Download a model'), style: text.titleSmall),
          const SizedBox(height: 4),
          Hint(tr('Ollama downloads and keeps it. A larger one writes better queries, slower, and wants more memory.')),
          if (_pull.busy) ...[
            const SizedBox(height: 12),
            Text(
              _pull.total == 0
                  ? tr('{0}: starting…', [_pull.model])
                  : _pull.done >= _pull.total
                  ? tr('{0}: being checked…', [_pull.model])
                  : tr('{0}: {1} of {2}', [_pull.model, inGb(_pull.done), inGb(_pull.total)]),
            ),
            const SizedBox(height: 8),
            LinearProgressIndicator(
              value: _pull.total == 0 || _pull.done >= _pull.total ? null : _pull.done / _pull.total,
            ),
            Align(alignment: Alignment.centerLeft, child: OtherButton(tr('Stop'), _pull.stop)),
          ] else ...[
            for (final m in offered)
              if (!widget.here.contains(m.name))
                ListTile(
                  contentPadding: EdgeInsets.zero,
                  title: Text(m.name),
                  subtitle: Text(
                    [
                      inGb(m.bytes),
                      tr('from {0} GB of memory', [m.memory ~/ _gib]),
                      if (m == best) tr('suits this computer best'),
                    ].join(' · '),
                  ),
                  trailing: IconButton(
                    tooltip: tr('Download {0}', [m.name]),
                    icon: const Icon(Icons.download),
                    onPressed: () => _pull.start(widget.app, m.name),
                  ),
                ),
            TextField(
              controller: _name,
              decoration: InputDecoration(
                labelText: tr('Another, by its name'),
                helperText: tr('As ollama.com/library lists it.'),
                suffixIcon: IconButton(
                  tooltip: tr('Download'),
                  icon: const Icon(Icons.download),
                  onPressed: name.isEmpty ? null : () => _pull.start(widget.app, name),
                ),
              ),
              onChanged: (_) => setState(() {}),
              onSubmitted: (_) => name.isEmpty ? null : _pull.start(widget.app, name),
            ),
            if (_pull.error case final e?) Wrong(e),
          ],
        ],
      );
    },
  );
}
