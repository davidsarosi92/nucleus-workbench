// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

part of 'network.dart';

/// Whether servers that are to have the same work together: asked, and a row
/// written through one read through the others.
class CheckDialog extends StatefulWidget {
  const CheckDialog(this.net, this.servers, {super.key});
  final Network net;
  final List<NetServer> servers;

  @override
  State<CheckDialog> createState() => _CheckDialogState();
}

class _CheckDialogState extends State<CheckDialog> {
  /// In servers of one's own only when told so.
  late bool _write = widget.servers.every((s) => s.sim != null);
  bool _busy = false;
  String? _wrong;
  List<Json>? _got;

  /// A database all of those that can be asked have; each of them there.
  late final List<({String name, Map<String, Object?> way})> _asked = () {
    final reached = widget.servers.where((s) => s.some != null).toList();
    if (reached.isEmpty) return const <({String name, Map<String, Object?> way})>[];
    final base = reached.first.reached.firstWhere(
      (b) => reached.every((s) => s.way(b) != null),
      orElse: () => reached.first.some!,
    );
    return [
      for (final s in reached)
        if (s.way(base) case final way?) (name: s.name, way: way),
    ];
  }();

  Future<void> _check() async {
    setState(() {
      _busy = true;
      _wrong = _got = null;
    });
    try {
      final got = await Core.slow({
        'op': 'network_check',
        'write': _write,
        'servers': [
          for (final s in _asked) {'name': s.name, ...s.way},
        ],
      }) as List;
      if (mounted) setState(() => _got = got.cast());
    } on CoreError catch (e) {
      if (mounted) setState(() => _wrong = e.message);
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  static String _said(Json c) {
    final name = c['server'] as String, ok = c['ok'] == true, n = c['count'], ms = c['ms'];
    return switch (c['what']) {
      'answers' => ok ? tr('{0} answers, in {1} ms', [name, ms]) : tr('{0} does not answer', [name]),
      'nodes' => ok ? tr('{0} hears all the other nodes', [name]) : tr('{0} does not hear {1} of the nodes', [name, n]),
      'ranges' =>
        ok
            ? tr('Every range has its leader and its copies')
            : tr('Ranges without a leader or with too few copies: {0}', [n]),
      'written' => ok ? tr('A row was written through {0}, in {1} ms', [name, ms]) : tr('No row could be written'),
      'read' => ok ? tr('{0} has it, after {1} ms', [name, ms]) : tr('{0} did not have it after {1} ms', [name, ms]),
      _ => tr('The table made for it could not be dropped: {0}', [c['message']]),
    };
  }

  @override
  Widget build(BuildContext context) {
    final c = Theme.of(context).colorScheme, got = _got;
    final left = widget.servers.length - _asked.length;
    return AlertDialog(
      scrollable: true,
      title: Text(tr('Check that they work together')),
      content: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          if (_wrong case final why?) Wrong(why),
          Text(tr('Asked: {0}.', [_asked.map((s) => s.name).join(', ')])),
          if (left > 0) Hint(tr('Without a connection, so not asked: {0}.', [left]), strong: true),
          CheckboxListTile(
            contentPadding: EdgeInsets.zero,
            controlAffinity: ListTileControlAffinity.leading,
            value: _write,
            onChanged: _busy ? null : (v) => setState(() => _write = v!),
            title: Text(tr('Write a row and read it elsewhere')),
            subtitle: Text(tr('In a table made for it, which is dropped afterwards.')),
          ),
          if (_busy) const Padding(padding: EdgeInsets.only(top: 10), child: LinearProgressIndicator()),
          if (got != null) ...[
            const SizedBox(height: 8),
            for (final one in got)
              Padding(
                padding: const EdgeInsets.symmetric(vertical: 4),
                child: Row(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Icon(
                      one['ok'] == true ? Icons.check : Icons.error_outline,
                      size: 18,
                      color: one['ok'] == true ? c.primary : c.error,
                    ),
                    const SizedBox(width: 8),
                    Expanded(
                      child: Text(
                        [
                          _said(one),
                          if (one['ok'] != true && one['what'] != 'removed' && '${one['message']}'.isNotEmpty)
                            '${one['message']}',
                        ].join('\n'),
                      ),
                    ),
                  ],
                ),
              ),
          ],
        ],
      ),
      actions: [
        cancelButton(context),
        MainButton(got == null ? tr('Check') : tr('Check again'), _busy || _asked.isEmpty ? null : _check),
      ],
    );
  }
}

/// Asks, and has [s] leave its cluster. Whether it was told to.
Future<bool> takeOut(BuildContext context, Network net, NetServer s) async {
  final node = net.nodeOf(s)!, all = net.nodesOf(s);
  final driver = all.where((n) => n['driver'] == true).firstOrNull;
  final asked = driver == null ? null : net._ofNode(driver['address'] as String);
  final base = asked?.some, way = base == null ? null : asked!.way(base);
  if (way == null) {
    fail(context, tr('This is asked of {0}, and there is no connection to it.', ['${driver?['address'] ?? '?'}']));
    return false;
  }
  final active = all.where((n) => n['state'] == 'active').length;
  final yes = await showDialog<bool>(
    context: context,
    builder: (context) => AlertDialog(
      scrollable: true,
      title: Text(tr('Take “{0}” out of the cluster?', [s.name])),
      content: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Text(
            tr(
              'It hands what it keeps to the other nodes, and is gone once nothing needs it: then its server can be stopped. It does not come back with what it has now.',
            ),
          ),
          if (active <= 3)
            Hint(
              tr(
                'There are {0} nodes at work. What is kept on three nodes goes only where there is another to take it: add a node first, or this does not end.',
                [active],
              ),
              strong: true,
            ),
          const SizedBox(height: 12),
          SqlView(null, 'SELECT nc_decommission(${node['id']})'),
        ],
      ),
      actions: [cancelButton(context), MainButton(tr('Take it out'), () => Navigator.pop(context, true), loses: true)],
    ),
  );
  if (yes != true || !context.mounted) return false;
  final why = await _did(net.app, asked!.name, [
    'SELECT nc_decommission(${node['id']})',
  ], () => Core.slow({'op': 'network_take_out', ...way, 'node': '${node['id']}'}));
  if (!context.mounted) return false;
  why == null ? say(context, tr('It is being taken out: ask again to see how far it is.')) : fail(context, why);
  return why == null;
}
