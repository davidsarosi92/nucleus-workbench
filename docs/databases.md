<!-- SPDX-FileCopyrightText: 2026 Dávid Sárosi
     SPDX-License-Identifier: AGPL-3.0-only -->

# Databases

What the app offers on a connection depends on what its database can do:
a button that could not work is not there.

## nucleus

Built in, over nucleus's own protocol (`ncp`), with TLS and client
certificates; or as an engine inside the app, for a scratch database or a
folder.  Made for nucleus 0.5.8, whose engine is the one inside.  Older
servers can be connected to; what they do not have is not shown.  Before 0.4.9 the server does not itself refuse
to write on a connection set to only read, so there only the workbench's own
check does; before 0.4.8 Stop takes effect only once rows arrive, and of other
sessions only who is connected is shown, not what they run.  Tables as they were need a server run with `--history`.

## Others, through JDBC

**Add driver…**, in the form of a connection or under **Settings › Databases ›
Drivers**, has three ways:

- **Known**: PostgreSQL, MySQL, MariaDB, SQL Server, Oracle, SQLite, DuckDB, H2,
  ClickHouse, Redshift, Snowflake, Databricks, Trino, Firebird, Db2, SAP HANA,
  SingleStore, Vertica, HSQLDB and Derby.  Each was downloaded with what it needs
  and loaded before it was put on the list; which of them were tried with a
  server is in the table below.
- **Search Maven Central** for any other, and choose its version.  What it needs
  is found out and comes with it; what cannot be found is told.  Anyone can
  publish there: look at the group's name before you take one.
- **From files…**: the `.jar` its maker gives, with the jars it needs, all chosen
  at once.

![Choosing a driver](screenshots/desktop-drivers.png)

Before anything is downloaded you see each file, where it is from, its size and
the driver's licence.  A driver is copied into the app's folder under its
SHA-256, and a file changed since is not run.  It is a program: it runs with
your rights, in a process of its own, so that its failure is not the app's.

Drivers run in Java 17 or newer.  Where there is none, it is downloaded with the
first driver, into the app's own folder; the settings show which one is used,
and download or remove the app's.

### Where downloads come from

Nothing is downloaded before you say so, and only from these:

| | From | How it is known to be the right one |
|---|---|---|
| Java | a release of Eclipse Temurin on GitHub, of one exact version | its SHA-256 is in the app |
| known drivers | Maven Central, of one exact version | the SHA-256 of every file is in the app |
| others | Maven Central, where a version once published is not changed | the sum Maven Central itself gives |

The addresses are in
[`sources.json`](../crates/wb-core/src/sources.json).  A file of the same name in
the app's folder goes before it, for a mirror of your company or a repository of
its own (`~/Library/Application Support/nucleus-workbench`,
`~/.local/share/nucleus-workbench`, `%LOCALAPPDATA%\nucleus-workbench`).  It needs
only what is to be different:

```json
{
  "maven": ["https://maven.example.com/central", "https://maven.example.com/own"],
  "drivers": [
    { "name": "Ours", "address": "jdbc:ours:", "example": "jdbc:ours://host/db", "maven": "com.example:ours-jdbc" }
  ]
}
```

- `maven`: the repositories, asked one after another; known drivers are taken
  from them too, and still have to be the files the app knows.
- `search`: the indexes that are searched.
- `java`: `version`, and under `files` for each system (`macos-aarch64`,
  `linux-x86_64`, `windows-x86_64`…) its `urls`, `size` and `sha256`.
- `drivers`: beside the known ones; one of the same name takes its place.

A company's proxy is taken from `HTTPS_PROXY`, and the certificates the system
trusts are trusted.

### Databases tried

| Database | Driver tried | Notes |
|---|---|---|
| PostgreSQL | `org.postgresql:postgresql` | tested on every change |
| MySQL | `com.mysql:mysql-connector-j` | tested on every change |
| MariaDB | `org.mariadb.jdbc:mariadb-java-client` | tested on every change |
| SQL Server | `com.microsoft.sqlserver:mssql-jdbc` | tested by hand; one schema a session, so names carry it |
| Oracle | `com.oracle.database.jdbc:ojdbc11` | tested by hand; only the current schema's tables are listed |
| Redshift | Amazon's | a profile is there, not tried |

Changing a table is done whole or not at all on nucleus, PostgreSQL and SQL
Server.  MySQL, MariaDB and Oracle commit each step by themselves: after an
error the app says how far it came.

A server's **databases** are listed, made and dropped on PostgreSQL, MySQL
and MariaDB, tested on every change.  Owner, limit of connections, a new name
and who may enter are PostgreSQL's; another database is opened there as
another connection with the same login.  SQL Server's and Oracle's are not
looked after yet.

The **Server** page is tested on every change on nucleus, PostgreSQL, MySQL
and MariaDB, and by hand on SQL Server 2022 and Oracle 26ai.  On Oracle it
needs an account that may read the dictionary (`SELECT ANY DICTIONARY`), as
its own tools do.  SQL Server has no way to stop another
session's statement, only to end the session.

What each has beside its tables, listed under them:

| | Views | Materialized | Functions, procedures | Triggers | Others |
|---|---|---|---|---|---|
| nucleus | from 0.5.0 | yes | from 0.5.0 | from 0.5.0 | sequences, types; event triggers from 0.5.0 |
| PostgreSQL | yes | yes | yes | yes | event triggers |
| MySQL, MariaDB | yes | | yes | yes | events |
| SQL Server | yes | | yes | yes | |
| Oracle | yes | yes | yes | yes | packages |

A trigger can be switched off on nucleus, PostgreSQL, SQL Server and Oracle.  Running
a function or procedure by a form, the switch and making a trigger by choices
are tested on every change on nucleus, PostgreSQL, MySQL and MariaDB; on SQL
Server and Oracle they are not tried yet.

**Schedules** are nucleus's own (from 0.5.0), MySQL's and MariaDB's events, and
PostgreSQL's `pg_cron` jobs of the database in use.  SQL Server's Agent and Oracle's scheduler are
not shown yet.

## Linking them

One database can be made to see the tables of another where they are; the
[guide](guide.md#one-database-linked-to-another) lists the pairs.  Db2,
ClickHouse, DuckDB and Trino are known here by what they call themselves,
though they have no designer.  What each can do is in one place,
`about` in `crates/wb-core/src/links.rs`.

`crates/wb-core/tests/links.rs` links every pair of the servers it is given,
reads and writes through the link, finds it again and drops it.  All pairs of
the guide but SQL Server's to Oracle and nucleus's to Oracle and Db2 have
passed it on real servers (December 2026); nucleus's bridge to ODBC drivers
was tried with SQLite's.

## Copying tables between them

Any two can be used, tested as the list above says.  What differs:

- **Texts**: MySQL, MariaDB, SQL Server and Oracle take no text of any
  length into a key or an index: there it gets 255 characters, and a longer
  value stops the copy of its table.
- **Moments with a zone** are kept in UTC, without the zone, in MySQL and
  MariaDB.
- **Oracle** has no empty text and keeps NULL: the report counts them, and a
  column that takes no NULL refuses them.  It takes no binary value over
  2000 bytes this way yet.
- **SQL Server** holds two missing values to be alike in a unique index: the
  index made there leaves out the rows without a value, which means the same.
- **Arrays** and other types only one database has are kept as text.
- MySQL, MariaDB and Oracle commit when a table is made: if its rows do not
  arrive, the copy drops the table it has made.
- SQL Server and Oracle are the slow ones to write to: some ten thousand
  rows a second, against a hundred thousand for the others.

## A database it does not know

Any database with a JDBC driver can be opened: find it in Maven Central or add
its `.jar`, and give the address its documentation names.  What is particular to one database is kept
in that database's profile and never applied to another, so an unknown one
is not asked for things it may not have.  Every change is tested on **H2, DuckDB
and HSQLDB**, which have no profile at all, on a driver made for the test that
can do next to nothing, and on **SQLite**, whose profile is
four lines: it adds plans, and that SQLite writes a day as a text.

| Works by the driver alone | Not offered |
|---|---|
| connecting, several pages, the log | tables designed |
| queries, Stop, results of any size, sorting | the server page |
| results filtered; SQL laid out | views and functions listed, schemas compared |
| tables, views, columns and keys in the list, in completion and in the diagram, its schemas beside each other | plans (type its own `EXPLAIN` and run it) |
| export, as `INSERT`s for a database you choose too | backups |
| queries kept, with parameters | being copied into, files imported |
| its tables copied into any of the six above | live queries, branches, tables as they were |

What to know about it:

- What its driver cannot tell is missing, and the rest is there.  DuckDB's
  tells no relations, so none are offered in `JOIN`s, drawn or copied.
- What a view reads from is taken from its text, where the database keeps that
  in `information_schema.views` or, as SQLite, in `sqlite_master`.  Else views
  are drawn without lines.
- Copied from it are columns, the primary key, rows, and relations if they
  are told; the report says that indexes, defaults and checks are not taken.
- Days and times given for parameters are written as `DATE '2024-02-29'` and
  `TIMESTAMP '…'`, `true` as `TRUE`: standard SQL again.  Where one is not
  understood, give the value as a text.
- How names are quoted, and which need it, is asked of the driver.  Where it
  does not say, they are quoted as `"this"` unless in small letters: standard
  SQL.
- A driver that lacks a file says which class is missing when it is needed: add it
  again with that `.jar`, or through Maven Central, which names what it needs.
- Some drivers hand over a whole result at once.  Then a large one takes the
  driver's process memory (at most 512 MB); the app itself goes on.  Such a
  driver often has a setting for it, which a profile can hold.
- **Stop** asks the driver, and a few do not listen (HSQLDB's).  Then leave the
  connection: that ends its process, whatever it does.
- On a phone no driver can be added.

A few lines make it better known: see *Teaching it another* below.  Without
`design` a profile already gives its quoting, its plans and its settings.

## Teaching it another

`crates/wb-core/src/profiles.json` has an entry for each, found by how its
JDBC address begins:

| Key | |
|---|---|
| `url`, `name`, `example` | how the address begins, what it is called, an example to show |
| `syntax` | its quotes, whether `\` escapes, whether `#` begins a comment, whether it has blocks of statements, whether days are plain texts (`text_dates`), the words it lacks |
| `explain`, `measure` | what goes before a statement to see its plan, and to run and measure it |
| `vectors` | it orders rows by their vectors as pgvector does |
| `system_schemas` | what is the database's own and not shown |
| `reads_in_transaction`, `row_by_row` | what its driver needs to send rows as they come instead of all at once |
| `session`, `kill` | how a statement is ended from another session, where the driver cannot |
| `fixed_schema`, `own_schema_only` | what its schemas allow |
| `types`, `properties` | types whose names mislead; settings for its driver |
| `design` | whose rules its tables are made by (`design.rs`); leave it out if none fits |

Test it as `crates/wb-core/tests/unknown.rs` does, or `others.rs` with a design, and say in the pull
request which version you tried.
