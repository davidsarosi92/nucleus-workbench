// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

import 'dart:io';

import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import 'core.dart';
import 'editor.dart';
import 'grid.dart';
import 'model.dart';
import 'status_bar.dart';

void main() => runApp(const WorkbenchApp());

class WorkbenchApp extends StatelessWidget {
  const WorkbenchApp({super.key});

  @override
  Widget build(BuildContext context) {
    ThemeData theme(Brightness b) => ThemeData(
      colorScheme: ColorScheme.fromSeed(seedColor: const Color(0xFF2F6FDE), brightness: b),
      visualDensity: VisualDensity.compact,
    );
    return MaterialApp(
      title: 'nucleus workbench',
      debugShowCheckedModeBanner: false,
      theme: theme(Brightness.light),
      darkTheme: theme(Brightness.dark),
      home: const Home(),
    );
  }
}

class Home extends StatefulWidget {
  const Home({super.key});

  @override
  State<Home> createState() => HomeState();
}

class HomeState extends State<Home> {
  final workspace = Workspace();
  final sql = SqlController();
  int _tab = 1;
  double _split = 0.4;

  @override
  void initState() {
    super.initState();
    // For development: WORKBENCH_URL=nucleus://user:password@host:port/database
    final url = Uri.tryParse(Platform.environment['WORKBENCH_URL'] ?? '');
    if (url != null && url.scheme == 'nucleus' && url.host.isNotEmpty) {
      final [user, ...rest] = url.userInfo.split(':').map(Uri.decodeComponent).toList();
      workspace.connect('$user@${url.host}:${url.port}', {
        'driver': 'nucleus',
        'host': url.host,
        'port': url.hasPort ? url.port : 20035,
        'user': user,
        'password': rest.join(':'),
        'database': url.pathSegments.firstOrNull ?? 'nucleus',
      });
    }
  }

  @override
  void dispose() {
    workspace.dispose();
    sql.dispose();
    super.dispose();
  }

  /// Shows a phone's tab: tables, query or result.
  void show(int tab) => setState(() => _tab = tab);

  /// Runs the selection, else the statement at the caret.
  void run() {
    final s = sql.selection;
    var text = '';
    if (s.isValid && !s.isCollapsed) {
      text = s.textInside(sql.text);
    } else if (Core.statementAt(sql.text, s.isValid ? s.extentOffset : sql.text.length) case final at?) {
      text = sql.text.substring(at.start, at.end);
    }
    workspace.execute(text);
    if (workspace.running) setState(() => _tab = 2);
  }

  Future<void> _open(int row, int column) async {
    final run = workspace.run;
    if (run == null) return;
    final value = Core.value(run, row, column);
    await showModalBottomSheet<void>(
      context: context,
      showDragHandle: true,
      isScrollControlled: true,
      builder: (context) => FutureBuilder(
        future: value,
        builder: (context, s) => ConstrainedBox(
          constraints: BoxConstraints(maxHeight: MediaQuery.sizeOf(context).height * 0.7),
          child: ListView(
            shrinkWrap: true,
            padding: const EdgeInsets.fromLTRB(20, 0, 20, 24),
            children: [
              Row(
                children: [
                  Expanded(
                    child: Text(
                      '${workspace.columns[column].name} · ${workspace.columns[column].type}',
                      style: Theme.of(context).textTheme.titleMedium,
                    ),
                  ),
                  if (s.data != null)
                    TextButton.icon(
                      icon: const Icon(Icons.copy, size: 16),
                      label: const Text('Copy'),
                      onPressed: () => Clipboard.setData(ClipboardData(text: s.data!)),
                    ),
                ],
              ),
              if (s.hasError)
                Text('${s.error}')
              else if (s.connectionState != ConnectionState.done)
                const LinearProgressIndicator()
              else
                SelectableText(s.data ?? 'NULL'),
            ],
          ),
        ),
      ),
    );
  }

  Widget _tables(bool touch) => workspace.tables.isEmpty
      ? const Center(child: Text('No tables yet'))
      : ListView.builder(
          itemCount: workspace.tables.length,
          itemBuilder: (_, i) {
            final t = workspace.tables[i];
            return ExpansionTile(
              dense: !touch,
              leading: const Icon(Icons.table_chart_outlined, size: 18),
              title: Text(t.name),
              trailing: IconButton(
                tooltip: 'Show rows',
                icon: const Icon(Icons.play_arrow, size: 18),
                onPressed: () {
                  final plain = RegExp(r'^[a-z_][a-z0-9_]*$').hasMatch(t.name);
                  final name = plain ? t.name : '"${t.name.replaceAll('"', '""')}"';
                  workspace.execute('SELECT * FROM $name');
                  setState(() => _tab = 2);
                },
              ),
              children: [
                for (final c in t.columns)
                  ListTile(
                    dense: true,
                    contentPadding: const EdgeInsets.only(left: 40, right: 16),
                    leading: Icon(c.key ? Icons.key : Icons.remove, size: 14),
                    title: Text(c.name),
                    trailing: Text(c.type, style: Theme.of(context).textTheme.bodySmall),
                  ),
              ],
            );
          },
        );

  Widget _result(bool touch) {
    final c = Theme.of(context).colorScheme;
    if (workspace.error case final e?) {
      return ListView(
        padding: const EdgeInsets.all(16),
        children: [
          SelectableText('${e['message']}', style: TextStyle(color: c.error)),
          if (e['hint'] != null) Padding(padding: const EdgeInsets.only(top: 8), child: SelectableText('${e['hint']}')),
          if (e['code'] != '') Padding(padding: const EdgeInsets.only(top: 8), child: Text('SQLSTATE ${e['code']}')),
        ],
      );
    }
    final run = workspace.run;
    if (run == null || workspace.columns.isEmpty) {
      return Center(child: Text(workspace.running ? 'Waiting for rows' : 'Results appear here'));
    }
    final all = [for (var i = 0; i < workspace.columns.length; i++) i];
    return DataGrid(
      columns: workspace.columns,
      rows: workspace.rows,
      touch: touch,
      read: (first, n) => Core.window(run, first, n, all),
      onOpen: _open,
    );
  }

  Widget _editor(bool touch) => SqlEditor(controller: sql, conn: workspace.conn, onRun: run, touch: touch);

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: workspace,
    builder: (context, _) {
      final touch = MediaQuery.sizeOf(context).width < 700;
      if (workspace.conn == null) return ConnectPage(onConnect: workspace.connect);
      return Scaffold(
        appBar: AppBar(
          toolbarHeight: touch ? 52 : 42,
          title: Text(workspace.title, style: const TextStyle(fontSize: 15)),
          actions: [
            FilledButton.icon(
              onPressed: workspace.running ? null : run,
              icon: const Icon(Icons.play_arrow, size: 18),
              label: const Text('Run'),
            ),
            IconButton(
              tooltip: 'Disconnect',
              onPressed: workspace.disconnect,
              icon: const Icon(Icons.logout, size: 18),
            ),
          ],
        ),
        body: Column(
          children: [
            Expanded(child: touch ? _phone() : _desktop()),
            StatusBar(workspace),
          ],
        ),
        bottomNavigationBar: touch
            ? NavigationBar(
                height: 60,
                selectedIndex: _tab,
                onDestinationSelected: (i) => setState(() => _tab = i),
                destinations: const [
                  NavigationDestination(icon: Icon(Icons.table_chart_outlined), label: 'Tables'),
                  NavigationDestination(icon: Icon(Icons.edit_note), label: 'Query'),
                  NavigationDestination(icon: Icon(Icons.grid_on), label: 'Result'),
                ],
              )
            : null,
      );
    },
  );

  Widget _phone() => IndexedStack(index: _tab, children: [_tables(true), _editor(true), _result(true)]);

  Widget _desktop() => Row(
    children: [
      SizedBox(width: 250, child: _tables(false)),
      const VerticalDivider(width: 1),
      Expanded(
        child: LayoutBuilder(
          builder: (context, box) => Column(
            children: [
              SizedBox(height: box.maxHeight * _split, child: _editor(false)),
              MouseRegion(
                cursor: SystemMouseCursors.resizeRow,
                child: GestureDetector(
                  behavior: HitTestBehavior.opaque,
                  onVerticalDragUpdate: (d) =>
                      setState(() => _split = (_split + d.delta.dy / box.maxHeight).clamp(0.15, 0.85)),
                  child: const SizedBox(height: 7, child: Center(child: Divider(height: 1))),
                ),
              ),
              Expanded(child: _result(false)),
            ],
          ),
        ),
      ),
    ],
  );
}

class ConnectPage extends StatefulWidget {
  const ConnectPage({super.key, required this.onConnect});
  final void Function(String title, Map<String, Object?> target) onConnect;

  @override
  State<ConnectPage> createState() => _ConnectPageState();
}

class _ConnectPageState extends State<ConnectPage> {
  final _host = TextEditingController(text: '127.0.0.1');
  final _port = TextEditingController(text: '20035');
  final _user = TextEditingController(text: 'nucleus');
  final _password = TextEditingController();
  final _database = TextEditingController(text: 'nucleus');

  @override
  void dispose() {
    for (final c in [_host, _port, _user, _password, _database]) {
      c.dispose();
    }
    super.dispose();
  }

  void _connect() {
    final port = int.tryParse(_port.text);
    if (port == null || port < 1 || port > 65535) {
      ScaffoldMessenger.of(context).showSnackBar(const SnackBar(content: Text('The port is a number up to 65535.')));
      return;
    }
    widget.onConnect('${_user.text}@${_host.text}', {
      'driver': 'nucleus',
      'host': _host.text.trim(),
      'port': port,
      'user': _user.text,
      'password': _password.text,
      'database': _database.text,
    });
  }

  @override
  Widget build(BuildContext context) {
    Widget field(TextEditingController c, String label, {bool secret = false}) => Padding(
      padding: const EdgeInsets.only(bottom: 12),
      child: TextField(
        controller: c,
        obscureText: secret,
        autocorrect: false,
        enableSuggestions: false,
        onSubmitted: (_) => _connect(),
        decoration: InputDecoration(labelText: label, border: const OutlineInputBorder()),
      ),
    );
    return Scaffold(
      body: SafeArea(
        child: Center(
          child: SingleChildScrollView(
            padding: const EdgeInsets.all(24),
            child: ConstrainedBox(
              constraints: const BoxConstraints(maxWidth: 380),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  Text('Connect to nucleus', style: Theme.of(context).textTheme.headlineSmall),
                  const SizedBox(height: 20),
                  field(_host, 'Host'),
                  field(_port, 'Port'),
                  field(_user, 'User'),
                  field(_password, 'Password', secret: true),
                  field(_database, 'Database or branch'),
                  FilledButton(onPressed: _connect, child: const Text('Connect')),
                  const SizedBox(height: 8),
                  TextButton(
                    onPressed: () => widget.onConnect('Scratch database', {'driver': 'local', 'path': ':memory:'}),
                    child: const Text('Open a scratch database in memory'),
                  ),
                ],
              ),
            ),
          ),
        ),
      ),
    );
  }
}
