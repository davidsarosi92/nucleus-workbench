# Changelog — nucleus workbench

The app and its crates share one version (`Cargo.toml`, `app/pubspec.yaml`).
0.8.1 was not released: what it had is in 0.8.2.

## 0.9.0 — 2027-01-02

- **Drivers without looking for files**: **Add driver…** knows twenty databases by
  name, and searches Maven Central for any other, with its versions and what it
  needs.  Each file, its size, where it is from and the licence are shown before
  anything is downloaded.  Your own `.jar` files go as before.
- **Java is downloaded too, if the computer has none**, into the app's own folder
  (Eclipse Temurin 21).  The settings show which Java is used.
- Java and the known drivers are of exact versions whose SHA-256 the app knows.
  Where they come from can be set in a `sources.json` in the app's folder, for a
  company's mirror ([how](docs/databases.md#where-downloads-come-from)).
- **Databases the workbench does not know** do better: names are quoted as their
  driver says (in H2 a name in small letters was not found before), drivers that
  lack much of JDBC are got along with, those that declare themselves nowhere are
  found, and a missing `.jar` is told by the class that lacks.
- `workbench-cli driver` lists the drivers and adds one, by name, from Maven or from
  files.  `--driver` can be repeated for the files one driver needs.

## 0.8.2 — 2027-01-01

- **A simulated network** (Network › Simulated network…): three to seven real
  nucleus servers on your own machine, as a cluster or as one and its copies, or
  two and more by themselves to be linked.  They stand in the graph and the list
  like any other.  Stop one, pause it, cut it off or slow it down, by hand or in
  a trial that moves money meanwhile and tells how long writes stood still and
  whether anything was lost.  The server is downloaded when it is first needed,
  or is your own.
- **Check them…**: whether the servers of a cluster, or a server and its copies,
  answer and hear each other, and whether a row written through one is read
  through the others.
- **Take out of the cluster…** has a node hand over what it keeps, and leave.
- The network's graph can be saved as SVG too.
- **nucleus 0.5.8 is the engine inside.**  A long list in `IN`, `= ANY` and
  `<> ALL` is looked up rather than compared one by one: 16,000 `uuid`s among
  200,000 rows took 5 s, and take 40 ms.  A column's type change with
  `CONCURRENTLY` whose function fails leaves the table as it was.
- nucleus 0.5.8 puts right a loss of data in clusters made with
  `--timestamps hlc`, which the trial of a simulated network found
  (nucleus gh #90).  The engine inside is no cluster and is not concerned;
  **upgrade every node of such a cluster**, which a new workbench does not do.
- nucleus 0.5.7 had put right a missing check of rights in servers
  (GHSA-32v3-m4qv-h6hg).  The engine inside has one user and is not concerned;
  **a nucleus server that more than one role logs in to should be upgraded**,
  which a new workbench does not do.

## 0.8.0 — 2026-12-30

- **nucleus 0.5.4 is the engine inside.**  `GET DIAGNOSTICS … = PG_CONTEXT` tells
  the whole stack of calls in it, not only the innermost function.
- **Alerts and scheduled backups, exports and reports go on when their page is
  closed**, and at the next start without it, until you remove them or their
  connection.  Before, closing the page ended them.  Those you have are taken
  over.  Each connects by itself, an alert as soon as the app starts; one whose
  password was typed and not saved waits until you connect.
- A query run three times in quick succession with other values was sometimes not
  offered to be kept.
- A scheduled backup, export or report that failed in an unforeseen way was
  "being made now" for ever, and never tried again.
- **The app can be a package of another Flutter app**: its words, marks, map,
  fonts and tour are found from there too (`app/example`).  Extensions add
  commands, settings and texts to it, and may keep it running when its window is
  closed; they are told when an alert rings and when a scheduled job is done or
  fails.  They may give reports a logo, a header and a colour, and keep secrets
  in the system's keychain.  Such an app may have its versions from a place of
  its own, known by a key of its own.
- The Windows installer replaces an app of its own version too.

## 0.7.0 — 2026-12-29

- **nucleus 0.5.2 is the engine inside.**  A full disk no longer takes a scratch
  database, a folder or the app's own store with it: the write that found no
  room fails, reading goes on.  The app's own store keeps 16 MB of log, where it
  could grow to 1 GB.
- **Search a network** takes ranges of ports: `20130-20150`, or `201*` for
  20100-20199.  Left empty, it is nucleus's own, 20035.  Until now it was 16
  ports at most, each written out.
- **The database you are in** is above the tables, where the server has several
  (nucleus from 0.5.0, PostgreSQL): tap it for the others, each opened on a
  page of its own with the same login.  The button beside it, and one beside a
  saved connection, open the list of them all.
- **On this computer**: the first page shows the nucleus servers that run here
  and have no connection yet.  Ports 20030-20199 of this computer are asked,
  without a login; not on phones.
- `ALTER DATABASE` and `CHECKPOINT` (nucleus from 0.5.2, PostgreSQL, SQL Server)
  are among the words the editor offers.
- **Build a query…** with the mouse: tables joined by their relations or by
  drawing one column to another, columns ticked, summed, sorted and asked for;
  the SQL is written meanwhile.
- **The rows of two tables compared**, of one database or of two, whoever made
  them, and one made like the other: **Compare its rows…** in a table's menu.
- **Reports as PDF** of a notebook or a dashboard, with charts as drawings and
  tables that go on from page to page; also regularly, by themselves.
- **A result on a map**, by its latitude and longitude or its points, lines
  and areas (PostGIS, MySQL, WKT, GeoJSON).  The world is drawn by the app
  itself; streets come from OpenStreetMap, only if you ask for them.
- **Step through…** a function, a procedure or a trigger written in PL/pgSQL,
  on nucleus (from 0.5.0) and PostgreSQL: each statement with what the
  variables held, forwards and backwards, into what it calls.  The run is
  recorded and undone, so nothing waits and nothing stays.
- **A command line**: `workbench-cli` exports, runs scripts, backs up and
  restores, compares two databases or their rows, and applies migrations, for
  scripts and CI (docs/command-line.md).
- **Rename everywhere…**: a table or a column gets another name in the
  functions, views, triggers and kept queries that speak of it as well; what
  cannot be told for sure is pointed at, not touched.
- **Find in every table…**: which tables have a text, in which columns, and
  the rows.
- On SQL Server the page of users and roles, the check of a table's dates, and
  test data for a column that is one of a few texts did not work.

## 0.6.1 — 2026-12-28

- **nucleus 0.5.1 is the engine inside.**  A folder that was being written when
  the machine lost its power, after an earlier crash, could be left so that it
  did not open: that is put right in it.
- **Attached tables can be written**, on nucleus from 0.5.1: **Only reading** in
  the form of a link, on unless you turn it off.  Until now only imported ones
  could be.  The panel of a link tells which it is.
- On a server of 0.5.1 a transaction that changes the schema is no longer ended
  by somebody logging in meanwhile (`40001`).

## 0.6.0 — 2026-12-28

- **nucleus 0.5.0 is the engine inside**, for scratch databases and folders.
  A folder stays readable by older releases until something new to 0.5.0 is
  made in it: a view, a schema, a function, a trigger, a schedule, a second
  database.
- **Views in the diagram**: told from tables by their frame, colour and an
  eye, with dashed lines to what they read from.  Both can be left out.  The
  list of tables marks them too.
- **Several schemas in one diagram**, each in a frame of its own, with the
  relations between them (**Schemas shown…**).
- **Views in the designer**: choose what one reads from, or let a table go
  over it, and its query is written, joined by the relations.
- **Several schemas in the designer**, new ones too: tables move between them,
  and relations go from one to another.  Applying makes the schemas first,
  then the tables, then the views.  A diagram file with views or schemas is
  not read by 0.5.2 and older.
- **nucleus's schemas**, with a server that has them (0.5.0): one to work in is
  chosen in the bar, diagrams and plans take several, a table moves from one
  to another, and a backup of one goes into any other.  Older servers work as
  before.
- **When a relation is checked** — at once or when the transaction ends — and
  whether it and a check hold for the rows already there (`DEFERRABLE`,
  `NOT VALID`), in the table's form and in the designer: on PostgreSQL, and
  on nucleus from 0.5.0.  A backup and a comparison of schemas keep them: in a
  backup of a PostgreSQL they were lost.
- **Indexes of some of the rows** (`WHERE`) made and changed in the table's
  form, on PostgreSQL and on nucleus from 0.5.0.  Copied to a database that
  has none they are left out and named, as is told of the others.
- `FOR UPDATE SKIP LOCKED`, `NOWAIT` and the like are coloured as what they are.
- **Views of nucleus's** (from 0.5.0) in the list, in completion, in the
  diagram and in the designer.  A backup has them; loaded over tables that are
  there, it makes them anew with the tables they read.
- A view of nucleus's gets new column names when its query is changed in the
  designer: it held on to the old ones.
- **A server's databases** (The server › Databases), of PostgreSQL, MySQL and
  MariaDB: a page in another one with the same login, a new one with its
  owner and who may enter, renamed, limited, closed to others, dropped by
  typing its name.
- nucleus's last administrator who can log in cannot be dropped or demoted on
  the page of users: the server would be open to its default login again.
- **Functions and triggers** on a page of their own (the Schema menu): what
  each is given and gives back, when a trigger runs, a switch to turn it off
  and on, a form to run a function or procedure, and one to make a trigger.
  PostgreSQL's event triggers are there too.  nucleus's are there from 0.5.0,
  where functions and procedures can be switched off as well.
- **Schedules**: what the database runs by the clock, on a page of its own.
  MySQL's and MariaDB's events and PostgreSQL's `pg_cron` jobs are listed with
  when they run next and how they went, made and changed by a form, switched
  off and on.  nucleus's too (from 0.5.0), each with its own time zone, time
  limit and branch, and run at once when asked.
- **The network** (the Server menu, and the page of connections): servers as
  spheres with their databases around them, or as a list; links, copies and
  clusters drawn between them.  Nucleus servers are searched for on a network
  without logging in, and those that announce themselves (nucleus 0.5.0)
  appear by themselves.  Two pulled together are linked, after what would be
  done is shown.
- **nucleus's databases** (0.5.0) on the page of the server, as PostgreSQL's:
  made, changed, dropped, and who may enter.  A login refused because an
  administrator came from another machine leads to the SSH settings.
- **One database made to see another's tables**, each system in its own way:
  nucleus, PostgreSQL, MySQL, MariaDB, SQL Server, Oracle, Db2, DuckDB,
  ClickHouse and Trino; which of them to which is in the guide.  nucleus
  reaches Oracle and Db2 through its bridge to ODBC drivers; it writes the
  tables it has imported, and only reads those attached.  What fails
  halfway is taken back.  A link can be tried again at any time.
- **Links suggested** (the network's menu): by what they are wanted for —
  everything seen from one place, going on when a server is lost, more room
  than one machine has — with what stands in the way.  nucleus servers
  (0.5.0) are asked whether they reach each other, and the commands for each
  machine are written out, with encryption and a login of their own.
- A statement whose rows have no columns (`SELECT FROM t`) no longer fails on
  nucleus: its rows are counted.
- A driver added again while it was in use was written over, and what ran from
  it could fail: it is left as it is.
- A page opened beside another is in its schema even when it connects before
  its list of schemas is read.
- A relation knows the schema of both its ends: with tables of the same name
  in two schemas it was drawn, completed in `JOIN`s and followed to the wrong
  one.
- A table named with its schema (`crm.customer`) completes that one's columns,
  where another schema has a table of that name.
- A theme, a language or export settings chosen while the app was still
  starting could be undone by what it was just reading.

## 0.5.2 — 2026-12-25

- A new row starts with what the query's `WHERE` asks for: `city = 'Pécs'`
  fills the city in.  Such a cell is marked, and changed like any other.
- A cell's right-click menu: open, copy, paste, **Set to NULL** (⌘0), **Empty
  text** (⌘⌫) and **As it was**, for all the cells that are selected.  On a
  phone they are in the cell's sheet.
- `ORDER` has a keyword's colour in the editor, as the others.
- A table that is dropped and made again while the tables are read through JDBC
  is not listed without its columns any more.

## 0.5.1 — 2026-12-25

- **Test connection** in the form of a connection: whether what was given
  works, and why not.
- A connection that is not reached opens no page any more: the form, or the
  list, says why, and offers to try again.
- Types are chosen from those the database has, its own enums and domains
  among them, when a table is designed or drawn; one it does not have is
  told of at once.
- **Stop** works at any moment through JDBC: one that came just as the driver
  began with the statement could be lost, and the statement went on.
- The tables are read right while others make and drop some: PostgreSQL
  could fail with “could not open relation”, SQLite and others could miss
  keys and relations of tables that had not changed, or show a table without
  its columns.

## 0.5.0 — 2026-12-25

The first release, a preview.  In it:

- connections to nucleus (server, folder, scratch) and, through JDBC
  drivers, to PostgreSQL, MySQL, MariaDB, SQL Server and Oracle; saved,
  named, favourite; TLS with client certificates; the live sessions;
- an editor with completion; what is selected run, or the statement at the
  cursor, or all, each with a result of its own; two results in view, one
  pinned beside the next; SQL files;
- any other database by its JDBC driver alone, in a general way;
- SQL in colours that tell what is what: the tables and columns that are
  there, functions, types, and what changes something;
- the pages open are there again at the next start, their text saved or
  not; quitting asks when something is at work, and closes every session
  properly;
- find and replace in the editor, and SQL laid out;
- views, functions, procedures, triggers and what else a database has:
  listed, opened as SQL, made and dropped;
- the rows a value refers to, and those that refer to it, one click away;
- two schemas compared, and the statements that make them alike; migrations as
  files for git, applied, noted and taken back;
- queries kept, with parameters asked for in a form, and offered when a
  statement comes back with other values;
- results of any size under a memory budget; sorting, filtering; rows
  changed, added and deleted in the grid, looked over as SQL before they are
  saved; cells pasted from a spreadsheet, drawn on by the corner, and taken
  back; export as CSV, Excel,
  JSON and `INSERT`s, with the columns chosen and ordered;
- buttons, messages and errors that are alike on every page: the main button
  at the bottom right, red only where something is lost, what is wrong said
  where it is wrong;
- tables designed; the schema as a diagram, saved as SVG or PNG; a schema
  drawn on paper, kept as a file, and applied to a database, with each
  relation's name, kind, direction and rules beside it;
- the server looked after: load, sessions, locks, users, roles and rights,
  and each database's own statistics;
- where a server's time goes: its statements by what they cost, drawn, with
  what stands out said in words, or only from now on; the same of your own;
- anything found by a few letters (⌘K): tables, queries, connections, what the
  menus do;
- a result as a chart, saved as SVG or PNG;
- results of several databases, and files, joined in one query;
- rows alike by their vectors, and what an HNSW index finds of the truly
  nearest;
- notebooks: words, statements and what they give on one page, as Markdown;
- alerts when a value of a query crosses a limit;
- a dashboard of queries that are asked again by themselves;
- tables filled with test data that keeps to their relations and rules, and
  checked for what is out of the ordinary in their rows;
- backups and exports every hour, day or week while the workbench runs;
- a query written from a question, and a failed one explained, by a model on
  your own computer, free and downloaded through Ollama from the settings, or by
  Claude with your own key; off until turned on; what it writes is planned by
  the database first, and corrected once; in notebooks too;
- a dictionary of what tables and columns mean, and which are about people:
  those are hidden from agents, and on the screen and in exports if wanted;
- AI agents let in through an MCP server of the workbench's own: they read
  what you let them, and ask you for changes;
- tables copied between any two of the six databases, with their indexes,
  defaults, checks, relations and numbering;
- databases reached through an SSH server;
- rows imported from CSV, Excel and JSON files, into a new table or one
  that is there;
- backups of tables, schemas or a whole database, compressed if wanted, loaded
  whole or in part, with a choice for tables that are there already;
- of nucleus: live queries, branches, tables as they were, plans drawn,
  queries examined, a guided tour;
- connections marked as production, test or development, or as ones that
  only read; a question before what is hard to undo; buttons to end a
  transaction;
- a log, a status bar, settings, light and dark, a layout for phones;
- the app in English, German, Spanish, French, Italian and Hungarian;
- packages for macOS, Windows and Linux, and scripts that install them; the
  app tells of a newer version, checks that it is ours, and replaces itself
  when you say so.
