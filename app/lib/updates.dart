// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

/// A newer version: looked for, told of, downloaded and put in place. What
/// is downloaded is only opened once the core knows it for the workbench's.
library;

import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:typed_data';
import 'dart:ui' show AppExitType;

import 'package:flutter/foundation.dart' show kDebugMode;
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import 'core.dart';
import 'model.dart';
import 'status_bar.dart';
import 'ui.dart';
import 'words.dart';

const _home = 'https://github.com/davidsarosi92/nucleus-workbench';

/// Where versions come from, and by whose signature they are known. An app
/// built on the workbench has one of its own.
class Channel {
  const Channel({required this.name, required this.server, required this.key, required this.page, this.list});

  /// Of what comes from there.
  final String name;

  /// Asked for `latest/update.json`, and `releases/v…/` for the packages.
  final String server;

  /// The public half of the Ed25519 key its releases are signed with, in
  /// hexadecimal. null: the workbench's own, which the core knows. It is
  /// written in the app: never taken from a setting or from the network.
  final String? key;

  /// A version's page, `{0}` in the place of its number.
  final String page;

  /// GitHub's list of releases, for where the server does not answer; their
  /// files are the [_home]'s.
  final String? list;

  /// The free workbench's: GitHub's list, as each version before 1.0 is a
  /// preview, which it does not count as the latest.
  static const workbench = Channel(
    name: 'nucleus workbench',
    server: String.fromEnvironment('UPDATES', defaultValue: 'https://download.workbench.nucleusdb.org'),
    key: null,
    page: '$_home/releases/tag/v{0}',
    list: 'https://api.github.com/repos/davidsarosi92/nucleus-workbench/releases?per_page=10',
  );
}

/// Opens a page of the workbench's own in the browser.
void browse(String path) => _open('$_home$path');

void _open(String url) {
  final (program, arguments) = Platform.isMacOS
      ? ('/usr/bin/open', [url])
      : Platform.isWindows
      ? ('rundll32', ['url.dll,FileProtocolHandler', url])
      : ('xdg-open', [url]);
  Process.run(program, arguments).ignore();
}

enum UpdateStep { none, looking, offered, coming, ready }

class Updates extends ChangeNotifier {
  Updates(this.app);
  final AppState app;

  /// Not in tests, which ask no one, nor in a developer's build.
  static bool looksItself = hasUpdates && !kDebugMode;

  /// Of tests, instead of the app's own.
  static Channel? instead;

  /// Where this app's versions come from: the last extension that has one
  /// says it.
  late final Channel own =
      instead ?? app.extensions.reversed.map((x) => x.channel).nonNulls.firstOrNull ?? Channel.workbench;

  /// Where what is offered comes from. Another than [own]: the user asked for
  /// that edition in this one's place.
  late Channel from = own;
  bool get changes => from != own;

  UpdateStep step = UpdateStep.none;
  String? version, error;

  /// Why the app cannot replace itself; it is downloaded by hand then.
  String? byHand;
  int done = 0, total = 0;

  /// Whether it looks by itself, once a day.
  bool on = true;
  String? _passed;
  DateTime? _looked;
  Map<String, dynamic>? _package;
  Timer? _timer;
  HttpClient? _http;
  bool _gone = false;

  /// Told of on every page: not what was put off.
  bool get told =>
      version != null && step != UpdateStep.none && step != UpdateStep.looking && (changes || version != _passed);

  void _is(UpdateStep s) {
    step = s;
    if (!_gone) notifyListeners();
  }

  Future<void> start() async {
    if (!looksItself) return;
    final failed = await Core.slow({'op': 'update_finish'});
    if (failed is String) {
      app.fail?.call(tr('The update was not put in place, the version before it is: {0}', [failed]));
    }
    final k = await Core.slow({'op': 'setting', 'name': 'updates'});
    if (k is Map) {
      on = k['on'] != false;
      _passed = k['passed'] as String?;
      _looked = DateTime.tryParse('${k['looked']}');
    }
    if (_gone) return;
    _timer = Timer.periodic(const Duration(hours: 1), (_) => _daily());
    await _daily();
  }

  Future<void> _daily() async {
    final last = _looked;
    if (!on || step != UpdateStep.none || last != null && DateTime.now().difference(last).inHours.abs() < 24) return;
    // Not there, or no network: the next day will do.
    await look();
    error = null;
  }

  Future<void> _keep() => Core.slow({
    'op': 'set_setting',
    'name': 'updates',
    'value': {'on': on, 'passed': _passed, 'looked': _looked?.toIso8601String()},
  });

  Future<void> setOn(bool v) async {
    on = v;
    notifyListeners();
    await _keep();
  }

  /// Not told of again until there is a newer one.
  Future<void> pass() async {
    if (changes) return _forget();
    _passed = version;
    notifyListeners();
    await _keep();
  }

  /// Nothing is offered.
  void _forget() {
    from = own;
    version = error = byHand = _package = null;
    _is(UpdateStep.none);
  }

  Future<List<int>> _get(HttpClient http, String url, {int most = 1 << 20}) async {
    final all = BytesBuilder(copy: false);
    await for (final part in await _ask(http, url)) {
      all.add(part);
      if (all.length > most) throw CoreError(tr('The answer is not as expected.'));
    }
    return all.takeBytes();
  }

  Future<HttpClientResponse> _ask(HttpClient http, String url) async {
    final r = await (await http.getUrl(Uri.parse(url))).close().timeout(const Duration(seconds: 30));
    if (r.statusCode != 200) {
      r.drain<void>().ignore();
      throw CoreError(tr('The server answered {0}.', [r.statusCode]));
    }
    return r;
  }

  HttpClient _client() => _http = HttpClient()
    ..userAgent = 'nucleus-workbench'
    ..connectionTimeout = const Duration(seconds: 15);

  static String _why(Object e) => switch (e) {
    CoreError() => e.message,
    SocketException() ||
    TimeoutException() ||
    HandshakeException() ||
    HttpException() => tr('The download server cannot be reached.'),
    _ => '$e',
  };

  /// The newest release's `update.json`; null: there is no release.
  Future<String?> _news(HttpClient http) async {
    try {
      return utf8.decode(await _get(http, '${from.server}/latest/update.json'));
    } catch (_) {
      final l = from.list;
      if (l == null) rethrow;
      final all = (jsonDecode(utf8.decode(await _get(http, l))) as List).cast<Map<String, dynamic>>();
      final tag = all
          .where((r) => r['draft'] != true && (r['assets'] as List).any((a) => (a as Map)['name'] == 'update.json'))
          .map((r) => r['tag_name'] as String)
          .firstOrNull;
      if (tag == null) return null;
      return utf8.decode(await _get(http, '$_home/releases/download/${Uri.encodeComponent(tag)}/update.json'));
    }
  }

  /// Looks for [edition], which the user asked for in this one's place, of
  /// this version or a newer one: never by itself. True: it is there, and is
  /// offered as a newer version is. Its [Channel.key] alone is good for it.
  Future<bool> change(Channel edition) async {
    if (step == UpdateStep.looking || step == UpdateStep.coming) {
      throw CoreError(tr('Another version is being fetched.'));
    }
    _forget();
    from = edition;
    final there = await look();
    if (there) return true;
    final why = error ?? tr('{0} has no version yet that could take the place of this one.', [edition.name]);
    _forget();
    throw CoreError(why);
  }

  /// Looks for a newer version. True: there is one.
  Future<bool> look() async {
    if (step == UpdateStep.looking || step == UpdateStep.coming || step == UpdateStep.ready) return version != null;
    error = null;
    _is(UpdateStep.looking);
    final http = _client();
    try {
      final news = await _news(http);
      if (!changes) {
        _looked = DateTime.now();
        await _keep();
      }
      if (news == null) return false;
      final o = await Core.slow({
        'op': 'update_offer',
        'news': news,
        'key': from.key,
        'change': changes,
      }) as Map<String, dynamic>?;
      if (o == null) return false;
      version = o['version'] as String;
      _package = o['package'] as Map<String, dynamic>?;
      byHand = _package == null
          ? tr('There is no package it could replace itself with.')
          : kDebugMode
          ? 'a debug build'
          : await Core.slow({'op': 'update_able'}) as String?;
      return true;
    } catch (e) {
      error = _why(e);
      return false;
    } finally {
      http.close(force: true);
      _is(version == null ? UpdateStep.none : UpdateStep.offered);
    }
  }

  /// Downloads it and makes it ready beside this one.
  Future<void> fetch() async {
    final p = _package;
    if (p == null || step != UpdateStep.offered) return;
    error = null;
    done = 0;
    total = p['size'] as int;
    _is(UpdateStep.coming);
    final http = _client();
    final at = await Directory.systemTemp.createTemp('workbench-update');
    try {
      final file = File('${at.path}/${p['name']}');
      final out = file.openWrite();
      try {
        var shown = DateTime.now();
        final file = 'v$version/${p['name']}';
        final answer = await _ask(http, '${from.server}/releases/$file').onError(
          (_, _) => _ask(http, '$_home/releases/download/$file'),
          test: (_) => from.list != null && _http != null,
        );
        final parts = answer.timeout(const Duration(minutes: 1));
        await out.addStream(
          parts.map((part) {
            done += part.length;
            if (done > total) throw CoreError(tr('The answer is not as expected.'));
            if (DateTime.now().difference(shown).inMilliseconds > 100) {
              shown = DateTime.now();
              if (!_gone) notifyListeners();
            }
            return part;
          }),
        );
      } finally {
        await out.close();
      }
      await Core.slow({'op': 'update_prepare', 'path': file.path, 'package': p});
      _is(UpdateStep.ready);
    } catch (e) {
      // What breaks because it was stopped is not worth telling.
      error = _http == null ? null : _why(e);
      _is(UpdateStep.offered);
    } finally {
      http.close(force: true);
      at.delete(recursive: true).ignore();
    }
  }

  /// The page of the version that is offered.
  void show() => _open(from.page.replaceAll('{0}', version ?? ''));

  void stop() {
    final h = _http;
    _http = null;
    h?.close(force: true);
  }

  /// Ends the app, asking as always where work would be lost; the new
  /// version is put in its place and started.
  Future<void> restart() async {
    if (step != UpdateStep.ready || !await (app.leave?.call() ?? Future.value(false))) return;
    try {
      await Core.slow({'op': 'update_take_over'});
    } on CoreError catch (e) {
      app.fail?.call(e.message);
      return;
    }
    await ServicesBinding.instance.exitApplication(AppExitType.required);
  }

  @override
  void dispose() {
    _gone = true;
    _timer?.cancel();
    stop();
    super.dispose();
  }
}

/// What to do about it, by how far it is.
List<Widget> _ways(Updates u, {required bool whole}) => switch (u.step) {
  UpdateStep.offered => [
    if (whole) OtherButton(tr('What is new'), u.show),
    u.byHand == null ? OtherButton(tr('Update'), u.fetch) : OtherButton(tr('Download'), u.show),
  ],
  UpdateStep.coming => [OtherButton(tr('Stop'), u.stop)],
  UpdateStep.ready => [OtherButton(tr('Restart'), u.restart)],
  _ => const [],
};

String _state(Updates u) => switch (u.step) {
  UpdateStep.coming => tr('Downloading {0}: {1} of {2}', [u.version, size(u.done), size(u.total)]),
  UpdateStep.ready => tr('Version {0} is ready: restart the app to use it.', [u.version]),
  _ when u.changes && u.error == null => tr('{0} {1} can take the place of this one.', [u.from.name, u.version]),
  _ => u.error == null ? tr('Version {0} is out.', [u.version]) : tr('Version {0}: {1}', [u.version, u.error]),
};

/// Over the pages, until it is updated or put off.
class UpdateBar extends StatelessWidget {
  const UpdateBar(this.app, {super.key});
  final AppState app;

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: app.updates,
    builder: (context, _) {
      final u = app.updates;
      if (!u.told) return const SizedBox.shrink();
      final c = Theme.of(context).colorScheme;
      return Material(
        color: c.secondaryContainer,
        child: Padding(
          padding: const EdgeInsets.fromLTRB(16, 4, 8, 4),
          child: Row(
            children: [
              Icon(Icons.system_update_alt, size: 18, color: c.onSecondaryContainer),
              const SizedBox(width: 10),
              Expanded(
                child: Text(
                  _state(u),
                  maxLines: 2,
                  overflow: TextOverflow.ellipsis,
                  style: TextStyle(color: c.onSecondaryContainer),
                ),
              ),
              ..._ways(u, whole: !small(context)),
              if (u.step == UpdateStep.offered)
                IconButton(
                  tooltip: tr('Not now'),
                  onPressed: u.pass,
                  icon: Icon(Icons.close, size: 18, color: c.onSecondaryContainer),
                ),
            ],
          ),
        ),
      );
    },
  );
}

/// Which version this is, whose, and whether there is a newer one.
class AboutSettings extends StatefulWidget {
  const AboutSettings(this.app, {super.key});
  final AppState app;

  @override
  State<AboutSettings> createState() => _AboutSettingsState();
}

class _AboutSettingsState extends State<AboutSettings> {
  late final _about = Core.ask({'op': 'this_version'}) as Map<String, dynamic>;
  bool _asked = false;

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: widget.app.updates,
    builder: (context, _) {
      final u = widget.app.updates;
      final all = tr('nucleus workbench {0}, with the engine of nucleus {1}', [_about['version'], _about['engine']]);
      Widget link(String text, String path) => Align(
        alignment: AlignmentDirectional.centerStart,
        child: TextButton(onPressed: () => browse(path), child: Text(text)),
      );
      return Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          SelectableText('$all\n${_about['system']}'),
          const SizedBox(height: 8),
          Text(tr('Free software under the GNU Affero General Public License 3.0, without any warranty.')),
          const SizedBox(height: 8),
          link(tr('Source code'), ''),
          link(tr('What changed'), '/blob/main/CHANGELOG.md'),
          link(tr('Report a problem'), '/issues'),
          if (hasUpdates) ...[
            const Divider(height: 24),
            SwitchListTile(
              contentPadding: EdgeInsets.zero,
              title: Text(tr('Look for new versions')),
              subtitle: Text(
                tr(
                  'Asks nucleusdb.org once a day, and sends nothing about you or your databases. Nothing is installed unasked.',
                ),
              ),
              value: u.on,
              onChanged: u.setOn,
            ),
            if (u.error case final e? when u.step == UpdateStep.none || u.step == UpdateStep.offered) Wrong(e),
            if (u.version != null) Text(_state(u)),
            if (u.byHand case final why? when u.step == UpdateStep.offered)
              Hint(tr('It has to be installed by hand: {0}', [why])),
            if (u.version == null && _asked && u.step == UpdateStep.none && u.error == null)
              Text(tr('This is the newest version.')),
            if (u.step == UpdateStep.coming)
              Padding(
                padding: const EdgeInsets.symmetric(vertical: 8),
                child: LinearProgressIndicator(value: u.total == 0 ? null : u.done / u.total),
              ),
            Wrap(
              children: [
                if (u.step == UpdateStep.none || u.step == UpdateStep.looking)
                  OtherButton(
                    tr('Look now'),
                    u.step == UpdateStep.looking
                        ? null
                        : () async {
                            await u.look();
                            if (mounted) setState(() => _asked = true);
                          },
                  ),
                ..._ways(u, whole: true),
              ],
            ),
          ],
        ],
      );
    },
  );
}
