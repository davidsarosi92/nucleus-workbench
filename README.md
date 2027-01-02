<img src="app/assets/workbench.svg" width="72" alt="">

# nucleus workbench

**A fast database workbench for desktop and phone.**  Queries, results of
any size, tables designed and drawn, data moved and kept — for
[nucleus](https://github.com/davidsarosi92/nucleus), whose own abilities
it brings out, and for PostgreSQL, MySQL, MariaDB, SQL Server and Oracle
through their makers' drivers.

[![CI](https://github.com/davidsarosi92/nucleus-workbench/actions/workflows/ci.yml/badge.svg)](https://github.com/davidsarosi92/nucleus-workbench/actions/workflows/ci.yml)
[![Licence: AGPL-3.0-only](https://img.shields.io/badge/licence-AGPL--3.0--only-blue)](LICENSE)

![A query on a server, its result below](docs/screenshots/desktop-server.png)

> **An early preview.**  Try it on data you have a copy of.

## Install

macOS and Linux:

```sh
curl -fsSL https://download.workbench.nucleusdb.org/install.sh | sh
```

Windows, in PowerShell:

```powershell
irm https://download.workbench.nucleusdb.org/install.ps1 | iex
```

Neither needs an administrator.  Or download a package from
[the releases](https://github.com/davidsarosi92/nucleus-workbench/releases):
`.dmg` for macOS, `.msi` for Windows, `.deb` or `.rpm` for Linux.

The packages are not signed by Apple or Microsoft yet, so what a browser
downloaded is warned of at its first start.  On macOS: **System Settings →
Privacy & Security → Open Anyway**; on Windows: **More info → Run anyway**.

It tells when there is a newer version, and replaces itself when you say so.
Each update is checked against a key built into the app.

## Highlights

- **Never frozen.**  Every connection works on a thread of its own, and so
  does every page.  The status bar says what is under way, since when, and
  where it is stuck if it is; Stop and Disconnect are always at hand.
- **Results of any size** in a fixed amount of memory: 10 million rows
  scroll, sort and export.
- **An editor that knows the schema**: names and whole `JOIN … ON`
  conditions from the foreign keys; find and replace; SQL laid out.  What
  is selected runs, or the statement at the cursor, or all — each with a
  result of its own, two of them side by side, one pinned to compare the
  next with.
- **Views, functions, procedures and triggers** opened, changed, made, run
  by a form and switched off; **schedules** kept beside them; a row's relations
  followed.
- **Two schemas compared**, and one made like the other, at once or as
  **migrations** kept in git, with each database knowing which it has; **the
  rows of two tables compared**, of different makers' databases too; **a text
  found in every table**; a table or a column **renamed with the views,
  functions and queries that speak of it**.
- **Queries built with the mouse**: tables joined by their relations, columns
  ticked, summed and sorted, the SQL written meanwhile.
- **Queries kept**, with `:name` where a value is to be asked for: a form
  by the column's type.  A statement that comes back with other values is
  offered to be kept.  They are shared as plain `.sql` files.
- **Tables designed** — columns, keys, indexes, relations, checks, types chosen
  from those the database has — with the SQL in sight before it runs, and
  **the schema drawn** as a diagram that arranges itself, with its views and
  other schemas, saved as SVG or PNG.
  **Or drawn first**: tables, fields, relations, views and schemas put on
  paper with the mouse or by taps, each with its properties beside it, kept as a file, and applied
  when they are right.
- **Rows changed in place**: type over a cell, set it to `NULL`, add or delete
  rows — a new one starts with what the query's `WHERE` asks for — look at
  the SQL, and all of it is saved or none.  Results are filtered and
  searched without asking the server again.
- **Data moved**: CSV, Excel and JSON files imported, the types found out;
  exports as CSV, Excel, JSON and `INSERT`s with the
  columns you choose; tables copied between
  any two of the databases below, with what stands on them; backups.
- **The server looked after**: its load as it changes, who is connected and
  what they run, who holds up whom and the way out, users, roles and
  rights, its databases, a tap away, and who may enter them, what runs by the clock.  **What its statements cost**, drawn, with what stands out said in
  words.
- **Results as charts**, in a click, saved as SVG or PNG.
- **Results on a map**: points, lines and areas, drawn without telling anybody
  what you look at; streets from OpenStreetMap if you ask for them.
- **Functions step by step**: PL/pgSQL functions, procedures and triggers,
  with their variables, forwards and backwards; nothing they write stays.
- **One query over several databases**: results and files become tables of a
  scratch nucleus, joined there.
- **Your databases as one network**: which server reads whose tables, which is
  a copy of which, as a graph or a list.  Pull one onto another to **link
  them**, whoever made them, encrypted and with the SQL shown first; nucleus
  servers near you appear by themselves.
- **A network to break**: a cluster of real nucleus servers on your own machine,
  stopped, cut off and slowed down while it is at work, and a report of what
  that did.
- **Vectors**: the rows most alike, and how many of the truly nearest an index
  finds at each setting — nucleus and pgvector.
- **Notebooks**: words, statements, rows and charts on one page, kept as
  Markdown that git can compare.
- **Dashboards**: queries as figures, charts and rows on one page, asked again
  by themselves.
- **Test data** by the names, types, relations and rules of your tables, and a
  **data check** that says what is out of the ordinary in them.
- **Reports as PDF** of a notebook or a dashboard, once or by themselves.
- **Backups, exports and reports on a schedule**, while the workbench runs.
- **Alerts**: a query asked again and again tells when a value crosses a
  limit.
- **Anything found by a few letters**: ⌘K.
- **A query from a question**, or why one failed: asked of a model on your own
  computer, free and downloaded from the settings, or of Claude with your own
  key.  Off until you turn it on; told of the tables, never of a row.
- **A command line** for scripts and CI: [`workbench-cli`](docs/command-line.md)
  exports, backs up, compares two databases and applies migrations.
- **AI agents let in, on your terms**: Claude Code, Cursor and others reach
  the connections you choose [through the workbench](docs/ai-agents.md).  They see
  no password; what would change something waits for you, with its SQL and
  the rows it finds.  **Names, e-mail addresses and the like are hidden from
  them**, and they are told what you wrote of your tables.  On nucleus they
  work on a branch of their own.
- **Nucleus's own**: live queries, tables as they were, branches, plans
  drawn, queries examined with fixes proposed, and a guided tour.
- **Safe**: passwords in the system's keychain, TLS with client
  certificates, databases behind an SSH server; production asked about
  before each change, connections that only read; nothing uncommitted closed unasked, a write that broke off
  never repeated by itself; your pages there again at the next start.
- **One app everywhere**: macOS, Linux, Windows, and a layout for phones.
  Light and dark.  In English, German, Spanish, French, Italian and
  Hungarian.

| | |
|---|---|
| ![A schema drawn before it is made, with what a relation is](docs/screenshots/desktop-designer-relation.png) | ![A schema's diagram](docs/screenshots/desktop-diagram-large.png) |
| ![One nucleus that reads the tables of six other servers](docs/screenshots/desktop-network.png) | ![Linking two databases](docs/screenshots/desktop-network-link.png) |
| ![A schema's diagram, one table's relations](docs/screenshots/desktop-diagram-chosen.png) | ![A saved query and its values](docs/screenshots/desktop-query.png) |
| ![A server's load, one session waiting for another](docs/screenshots/desktop-load.png) | ![Its sessions](docs/screenshots/desktop-who-waits.png) |
| ![An AI agent's change waiting for a decision](docs/screenshots/desktop-agents.png) | ![Two schemas compared](docs/screenshots/desktop-compare.png) |
| ![What the statements cost](docs/screenshots/desktop-statements.png) | ![A notebook: words, a statement and its chart](docs/screenshots/desktop-notebook.png) |
| ![Rows alike, and what the index finds](docs/screenshots/desktop-alike.png) | ![A query asked for in words](docs/screenshots/desktop-ask-ai.png) |
| ![A query built with the mouse](docs/screenshots/desktop-query-built.png) | ![A function, step by step](docs/screenshots/desktop-steps.png) |
| ![A result on a map](docs/screenshots/desktop-map.png) | ![The rows of two tables compared](docs/screenshots/desktop-rows.png) |
| ![A plan drawn](docs/screenshots/desktop-plan.png) | ![Dark](docs/screenshots/desktop-dark-server.png) |

## Databases

| | Queries, export, backup | Tables designed | Server looked after | Copied into | Live, branches, past, examine |
|---|---|---|---|---|---|
| nucleus | yes | yes | yes | yes | yes |
| PostgreSQL | yes | yes | yes | yes | – |
| MySQL, MariaDB | yes | yes | yes | yes | – |
| SQL Server, Oracle | yes, tested by hand | yes, tested by hand | yes, tested by hand | yes, tested by hand | – |
| [others with a JDBC driver](docs/databases.md#a-database-it-does-not-know) | queries, export | – | – | – | – |

nucleus is built in, as a client and as an engine: a scratch database or
one in a folder needs no server.  For the others you choose a driver once:
twenty databases are known by name, any other is looked for in Maven Central,
or you add the maker's `.jar`.  It is downloaded when you say so, and Java with
it if the computer has none.  More:
[docs/databases.md](docs/databases.md).

## Where it runs

| | |
|---|---|
| macOS, Linux, Windows | tested on every change |
| iOS, Android | the app's main test passes in the iPhone simulator (iOS 18) and the Android emulator (15), not tried on real devices yet; nucleus only, as JDBC drivers cannot run there |

## Build it yourself

You need [Flutter](https://docs.flutter.dev/get-started/install) (its
version is in [`ci.yml`](.github/workflows/ci.yml)) and
[Rust](https://rustup.rs); a JDK builds the part that runs JDBC drivers.

```sh
git clone https://github.com/davidsarosi92/nucleus-workbench
cd nucleus-workbench/app
flutter run --release -d macos        # or linux, windows
```

The first build compiles the core and the database engine with it, which
takes some minutes.  Then choose **Scratch database** and open the **Tour
of nucleus**, or connect to a server.

## How fast

10 million rows, made by `generate_series`, from the built-in nucleus, on an Apple M2 Pro
(`cargo run --release --example large`):

| | |
|---|---|
| First rows | 22 ms |
| All read | 10.5 s |
| The core's memory, engine included | about 190 MB |
| Sorted by a column | 1.5–2.6 s |
| Written as CSV or JSON; as Excel | about 5 s; 39 s |

## Documentation

- [docs/guide.md](docs/guide.md): using it, with the keys
- [docs/command-line.md](docs/command-line.md): the same from a shell or CI
- [docs/ai-agents.md](docs/ai-agents.md): AI agents let in, and what to know
- [docs/databases.md](docs/databases.md): what each database can do, drivers,
  teaching it another
- [DOCS.md](DOCS.md): how it is built, for those who change it
- [CHANGELOG.md](CHANGELOG.md): what is new

## Contributing

Bugs and ideas are welcome as
[issues](https://github.com/davidsarosi92/nucleus-workbench/issues).
Code: see [CONTRIBUTING.md](CONTRIBUTING.md) — a contribution needs its
authors' [licence agreement](CLA.md), signed by a comment on the first pull
request.  How we treat each other: [CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md).
Vulnerabilities are reported privately: [SECURITY.md](SECURITY.md).

## Licence

Copyright © 2026 Dávid Sárosi.  GNU Affero General Public License, version
3 only: see [LICENSE](LICENSE).  What came from elsewhere is in
[THIRD_PARTY.md](THIRD_PARTY.md); the databases' marks are their owners'
trademarks and only tell which database a connection leads to.
