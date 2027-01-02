# nucleus workbench — how it is built

> **What this file is:** the current state, for those who change it.  How it
> is used: [docs/guide.md](docs/guide.md).

## Contents

| § | Section |
|---|---------|
| 1 | Repository layout |
| 2 | Rules the code keeps |
| 3 | The core (`wb-core`) |
| 4 | The interface to the app (`wb-ffi`) |
| 5 | The app |
| 6 | Building and testing |
| 7 | Packages and updates |

## 1. Repository layout

| Path | Contents |
|------|----------|
| `crates/wb-core` | connections, drivers, results, SQL: all that is not drawing |
| `crates/wb-core/java` | the host that runs JDBC drivers, a process of its own |
| `crates/wb-ffi` | the core's C interface |
| `crates/wb-cli` | `workbench-cli`, the core from a shell or CI: exports, scripts, backups, comparisons, migrations; no state of its own |
| `crates/wb-mcp` | `workbench-mcp`, for agents that start a program: standard input and output handed to the gate |
| `crates/wb-update` | `workbench-update`, which puts a new version in the app's place once that has ended |
| `app` | the Flutter app; `hook/build.dart` builds the core for its target |
| `app/example` | an app that has the workbench as a package; its test looks whether all is found from there |
| `tools/icons.py` | the icons, from `app/assets/workbench.svg` |
| `tools/ui.py` | the rules of the interface (`CONTRIBUTING.md`): the same buttons, messages and fields everywhere |
| `tools/words.py` | the app's texts, and whether each language in `app/assets/words` has them all |
| `scripts/cla.py` | the check of the licence agreement |
| `packaging` | the packages, the install scripts, the upload to the download server |
| `docs` | the guide, the databases, pictures (made by `looks_test.dart`) |

## 2. Rules the code keeps

- **The UI never waits.**  A call that may take time goes to another
  thread or isolate; the rest only read a state in memory.
- **Memory is bounded.**  A result has a budget; more goes to a file.
- **What a database can do is asked of its driver** (`Caps`), never
  guessed from its name.
- **A write is never repeated** by the app itself, and one whose fate is
  unknown is called that.
- **Secrets** are in the keychain only: not in the store, the log or an
  error.
- **Others change things meanwhile**: a structure is read by many questions
  and is not of one moment.  A question that fails because a table went away
  is asked again (`design::steady`, `asked` in the Java host), and what is
  only half there is left out, not shown half.
- **Everything fits**: a screen that overflows, in any of the sizes of
  `fits_test.dart`, fails the tests.

## 3. The core (`wb-core`)

| Module | |
|---|---|
| `driver` | what a driver is: `Session` (connect, run, stop, catalog) and `Caps` |
| `nucleus` | nucleus, over the network or inside the app |
| `jdbc`, `profiles.json` | other databases through the Java host, rows as Arrow; what is particular to each |
| `library` | the drivers the user added, by their hashes; which Java runs them |
| `fetch`, `sources.json` | Java and drivers downloaded when asked for: from where, and their sums |
| `maven` | Maven Central searched, versions in order, and what a driver needs by its POMs |
| `session` | a thread for each connection, its queue, and the state that is read: phase, last sign of life, transaction |
| `store` | a result under its budget; batches used least go to a spill file |
| `sort` | a result in another order, runs merged from disk |
| `filter`, `edit`, `guard` | rows of a result chosen; changed rows as statements, all or none, and what a new one must have by the query; what writes, what is dangerous |
| `sql`, `colour`, `complete` | tokens and statements by dialect; what each word is, for the editor; suggestions |
| `pretty` | SQL laid out; given back unchanged unless every token is still there |
| `params` | `:name` in a statement, filled in as literals; queries as files; what is offered to be kept |
| `home` | the app's own nucleus: connections, queries, log, settings, the pages left open; the keychain |
| `export`, `format` | CSV, Excel, JSON, `INSERT`s, the clipboard; how values are written |
| `import` | CSV, Excel and JSON read row by row, types guessed, into a table |
| `gate`, `place` | AI agents: an MCP server on `127.0.0.1`, both of its protocol's eras; its tools, the changes that wait for the user; where its port and key are written |
| `known` | what the user noted of a database; which columns are about people, and what of an answer is therefore hidden: when in doubt, more |
| `stats` | what statements cost, from the app's own log |
| `tunnel` | a database behind an SSH server, whose key must be known |
| `script` | literals of each database; backups, whose statements are each told apart by a comment (`-- @ {…}`), so that parts can be loaded; files of any size run |
| `gather` | a result kept as a table of another database: many databases joined in a scratch one |
| `design` | a table as data, and the statements that make or change it, by database |
| `types` | the types a column can have, asked of the database, with those made in it; whether a typed one is among them |
| `objects` | views, functions, procedures, triggers: listed, and told as the script that makes them again |
| `compare` | two schemas’ designs, and the statements that make one like the other; a diagram’s plan the same way, its new names told from lost tables |
| `migrations` | changes of a schema as files in a folder, and which a database has |
| `diagram` | the schema's layout, and its SVG |
| `admin` | a server looked after: each database's questions with answers of the same columns, and the statements for roles and rights |
| `migrate` | tables from one database into another |
| `seed` | rows made up by names, types, relations and rules |
| `quality` | what is out of the ordinary in a table's rows |
| `renaming` | a table or a column renamed in what speaks of it, by the place each name stands at; in doubt it is counted, not changed |
| `rows` | the rows of two tables compared by fingerprints of their keys and values, parted into files; the statements that make one like the other |
| `building` | a query put together by hand, as SQL; how two tables are joined by their keys |
| `find` | a text looked for in every table |

**Results** are Arrow batches.  The UI asks for windows of rows; a window
never touches the disk: rows not in memory are reported missing, drawn as
placeholders and loaded by the result's own thread.

**Stopping** goes to the server over a connection of its own where the
driver can, and names one request, so that it never hits the next one.  A
connection that does not answer can always be left behind (`abandon`).

**Parameters** are literals, not bound values: so they work the same in
`EXPLAIN`, live queries and every driver.  Each is checked against its type
and quoted by its database's rules in one place (`params::fill`).

## 4. The interface to the app (`wb-ffi`)

Control calls are JSON (`{"op": …}`); rows cross as binary windows.
Those that only read a state are asked on the UI's thread; those that may
take time through `Core.slow`, on another isolate.  A panic comes
back as an error, not as the app's end.

## 5. The app

`model.dart` holds the state: `AppState` (connections, pages, queries,
settings) and `Workspace` (one page: its session, text, results).
A page works with one result (`run`) and may show another (`beside`); those
`pinned` outlive the next run.  `pages.dart` writes the open
pages into the settings, without passwords, and opens them at the next
start: they are `asleep` (`Conn::later` in the core) until shown.
`closing.dart` asks before a page or the app goes; a page that holds work
of its own adds itself to `AppState.guards`.  At the end `leave` closes
every session: `Session::leave` says goodbye, `Conn::abandon` breaks off
what does not end.  `main.dart` lays it out, wide or as a phone's parts; `ui.dart` has
the buttons, messages and empty states all pages share (the rules are in
`CONTRIBUTING.md`); the other files are a
panel or a dialog each.  `chart.dart` draws every chart, on the screen, as SVG
and as PNG by the same code; `palette.dart` takes its commands from the menus,
so a new menu item is found there by itself; `watch.dart` asks the alerts'
queries, each over a session of its own: an alert or a scheduled job knows its
`Place` (`place.dart`), not its page, and is written down apart from the pages; `dashboard.dart` does so for
its tiles, and `timed.dart` makes the backups and exports that are due (the
core's `backup` and `export_sql`), deleting only files it made; `report.dart` writes a notebook or a dashboard as
PDF, in an isolate, from the same strokes as the charts' (`chartStrokes`);
`map.dart` draws the places that `places.rs` reads from a result over the
world in `assets/world.bin` (made by `tools/world.py`), and asks OpenStreetMap
for streets only once the user said so; `stepping.dart`
shows what `stepping.rs` recorded: a routine is replaced in a transaction by
itself with a `RAISE NOTICE` before each statement, run, and rolled back;
`extension.dart` is what an app built on this one may add: commands, pages of the
settings, texts, and whether the app goes on when its window is closed; it hears
of what happens by itself (`events.dart`: an alert, a scheduled job), may say how
reports look (`ReportLook`: logo, header, colour) and where versions come from
(`Channel`), and keeps its secrets in the
keychain through `secrets.dart`; on macOS
the window asks over the channel `workbench/window`;
`assets.dart` finds the files that come with the app, also when another app has
the workbench as a package: they are loaded through its `ours`, never through
`rootBundle`;
`rows.dart`
asks for test data (`seed.rs`) and shows what `quality.rs` finds;
`assistant.dart` is the only
one that talks to an AI, over Claude's Messages API, or Ollama's own where that
answers, as it cuts a long text short without a word over the other;
`ollama.dart` offers models and has them downloaded; what it may tell of a
database is written by `known::told` in the core, and what comes back is
planned by the database (`understands`) before it is shown.  `similar.dart` searches vectors, where `Caps::vectors` says so.
`simulate.dart` shows a simulated network, which `wb-core`'s `simulate.rs`
makes: nucleus's servers as processes of their own, every way into one through a
proxy that can cut or slow it.  Their folders are under `simulated` in the app's;
a lock in each tells whether its app still lives, and `sweep` removes those of
one that does not.  Which package of nucleus is downloaded, and its SHA-256, is
in `server.json`: run `tools/server.py` when nucleus is raised.
`drivers.dart` offers drivers and Java; the core downloads them (`fetch.rs`), for
the command line too.  `cargo run --example sources` writes `sources.json` anew,
with the newest Java 21 and drivers: each is downloaded, loaded, and not written if
it lacks a class.  Run it before a release, for Java's security fixes, and look at
what changed: a new version of a driver wants the tests with its server.
`notebook.dart` reads and writes Markdown;
its statements and the alerts' go by the core's `cell`, which runs only what
reads.  `core.dart` is the only one that talks to the core.

## 6. Building and testing

```sh
cargo test --workspace                # nucleus inside; no server needed
cd app
flutter test integration_test/app_test.dart -d macos        # the app over the real core
flutter test integration_test/features_test.dart -d macos
flutter test integration_test/fits_test.dart -d macos       # everything fits, in each size
flutter test integration_test/simulate_test.dart -d macos --dart-define=SIMULATED=fetch   # or nucleus's program
flutter test integration_test/drivers_test.dart -d macos --dart-define=DRIVERS=fetch
```

Tests against servers run when a variable names one; `ci.yml` shows them
all in use:

| Variable | |
|---|---|
| `WORKBENCH_TEST_NUCLEUS` | nucleus's program: the tests start servers of it |
| `WORKBENCH_TEST_SIMULATED` | the same, for simulated networks |
| `WORKBENCH_TEST_JAR`, `WORKBENCH_TEST_JDBC` | PostgreSQL's driver and address |
| `WORKBENCH_TEST_MYSQL` | `jar\|address`, several with spaces between |
| `WORKBENCH_TEST_DESIGN` | `jar\|address\|user\|password`: designing, backups, parameters |
| `WORKBENCH_TEST_OTHERS` | the same, for SQL Server and Oracle |
| `WORKBENCH_TEST_UNKNOWN` | `jar\|address` of databases without a profile |
| `WORKBENCH_TEST_FETCH` | set: Java and drivers are downloaded from where users have them |

`cargo run --release --example large` measures 10 million rows.  Starting the
app with `WORKBENCH_URL=nucleus://user:password@host:port/database` connects
at once.

## 7. Packages and updates

How a release is made is in [docs/releasing.md](docs/releasing.md).

`updates.dart` asks for the newest release's `update.json` once a day, and
downloads its package when told to.  `wb-core`'s `update.rs` decides: whether
the text is ours (`offer`), whether the file is the one named (`genuine`), and
unpacks it beside the app, into `.workbench-update` (`prepare`).  Then the app
starts `workbench-update` from there and ends.  That waits for its standard
input to close, which is when the app is gone; moves what is there aside and
the new in; puts all back if any of it fails; and starts the app, which tells
if it failed and removes what is left (`finish`).

What an installer put there leaves its name in `installed-by`: with `msi` the
helper runs the new installer instead, and with `deb` and `rpm` the app only
says that there is a newer one.  A debug build never replaces itself.

An app built on this one has a `Channel` of its own (`updates.dart`): a server
and the public key its releases are signed with.  One channel, one key: what
the workbench's key signed is refused there, and the other way round.
`Updates.change` puts another edition in this one's place, of the same version
or a newer one, only when the user asks for it.

The app started with `--dart-define=UPDATES=<address>` built in asks another
server.
