<!-- SPDX-FileCopyrightText: 2026 Dávid Sárosi
     SPDX-License-Identifier: AGPL-3.0-only -->

# Using nucleus workbench

## Connections

The first page lists your saved connections, favourites first, and the live
sessions.  **New connection…** asks for a nucleus server's address or, once
a driver is added, a JDBC address.  Two need no server:

- **Scratch database**: a nucleus in memory, gone when it is closed.
- **Database in a folder…**: a nucleus kept on this computer.

**On this computer** lists the nucleus servers that run here and have no
connection yet; tap one to log in.  Ports 20030 to 20199 of this computer are
asked whether a nucleus is there, without a login; for others use [**Search a
network**](#the-network).

The button with the drum, beside a connection to nucleus or PostgreSQL, opens
the list of its server's databases.  On a page **Database**, above the tables,
tells which one you are in: tap it for the others.  Each opens on a page of
its own, with the same login.

**Test connection** in the form says whether what you gave works, with the
server that answered and how long it took, or why not; it keeps nothing.
**Connect once** and **Save and connect** open a page only when they are
connected: until then the form stays, with the reason in it.  What cannot be
reached now can still be saved.  Opened from the list, a connection that is
not reached says why, and offers to try again or to edit it.

![A connection tested in its form](screenshots/desktop-form-tested.png)

A saved connection can have a name, a star, and its password in the
system's keychain.  For TLS a certificate authority and a client's
certificate and key can be given.

**Through an SSH server** reaches a database that this computer cannot: the
connection goes to the SSH server first, and the database's host and port
are then as that server sees them (often `127.0.0.1`).  Log in with a
password, a private key's file, or, with neither, the keys of the SSH
agent.  `~/.ssh/config` is not read.

A server that neither `~/.ssh/known_hosts` nor the workbench knows is not
connected to: its key's fingerprint is shown, and you say whether to trust
it.  One whose key has changed is refused.

With a JDBC driver told to check the name in the server's certificate
(`sslmode=verify-full` on PostgreSQL) the name does not match through a
tunnel: use `verify-ca`.  nucleus and SQL Server are checked by the
server's own name.

**Marked as** production, test or development, a connection has a red,
yellow or green line on its tabs and its mark in the status bar.  In
production every statement that changes something is asked about first.

**Only read** refuses statements that change something: the workbench tells
them by their words, and PostgreSQL, MySQL and MariaDB are asked to refuse
too, which also stops a function that writes.  On other databases use a user
who may only read, if it matters.

A page is a session of its own.  Several pages on one connection do not
wait for each other, and closing one ends its session: a running query is
stopped first, and you are asked when a transaction is open or a write is
running.  The live sessions show what each runs and what waits, with a
Stop beside each.

## Leaving, and coming back

**The pages are there again at the next start**: the text in each editor,
saved or not, the cursor, its file or kept query, the values of its
parameters, its schema.  They are written down a moment after each change,
so a crash costs a second of typing at most.  Results are not kept, and
nothing is run again.

- Only the page you see connects; the others when you turn to them.
- A connection that is not saved has no password to come back with: its
  pages wait under **From the last time** on the first page, until you give
  it.
- A scratch database is empty again; the text of its page is there.

The text stays on this computer, in the app's own folder, as you typed it:
a password written into a statement too.  **Settings › Queries › Open the
pages of the last time** turns it off, and removes what was kept.

**Quitting asks first** when something is at work: a statement, an export,
a copy, a backup, an agent's change; and, page by page, when a transaction
is open, a write is running or changed rows are not saved.  A design or a
diagram that is not saved is asked about too.  Then every session is
closed: what runs is stopped, an open transaction is rolled back, and the
server is told goodbye.  One that does not answer is left after three
seconds.

## Running

| | |
|---|---|
| Run | what is selected, statement by statement; with nothing selected the one at the cursor, or all — choose it in the arrow beside Run, or in **Settings › Queries** |
| Run all | every statement, to the first that fails |
| Explain, Run and measure | the plan, drawn; measured, with where the time went |
| Examine | what makes it slow and how to mend it (nucleus) |
| Live | a result that keeps itself up to date (nucleus) |

Several statements give a tab each above the grid — **Result (1)**,
**Result (2)** … — with how it ended and its number of rows; a click shows
it.

**Two at once:** drag a tab onto the left or right half of the grid, or
choose **Show beside** in its menu.  The one clicked last, with the coloured
line, is the one that is sorted, copied and exported.  On a phone they are
one above the other.

**Before and after:** pin a result (the pin beside **Export…**) and run
again: the pinned one stays, and the new one comes beside it.  Unpinned, it
goes with the next run.

**Asked first:** `UPDATE` and `DELETE` without a `WHERE`, `TRUNCATE` and
`DROP`.  **Settings › Queries** turns it off, but not for production.

**A transaction** begins with `BEGIN` (or **Query › Begin a transaction**);
while one is open the status bar says so, with **Commit** and **Rollback**.

**Stop** ends a statement on the server and keeps the session.  In a
transaction a `ROLLBACK` is needed after it, as after any error.  When a
connection broke during a write, the workbench says that it cannot know
whether it was done, and does not send it again.

**Find and replace** (⌘F) looks through the editor's text, **Lay out the
SQL** (⇧⌘L) gives each clause its line and keywords their capitals, for what
is selected or for all.  It changes nothing else: a statement it cannot be
sure of, and the body of a procedure, stays as it is.

**The colours** tell what is what: keywords, what changes or removes
something (red), functions, types, texts, numbers, parameters, comments.
Tables and columns have theirs only when they are there, so a name left
black is one to look at twice: mistyped, or of another schema.  The bracket
at the caret is shown with its other one, and one without another is
underlined.  Very long scripts, over 60 000 letters, are shown plain.

## Queries kept

Write `:name` where a value is to be asked for:

```sql
SELECT * FROM orders WHERE customer_id = :customer AND status IN (:states)
```

A form appears with a field for each.  Its type comes from the column it is
compared with; the button in the field changes it, makes it a list for
`IN (…)`, or `NULL`.  Values are written into the statement as literals of
the database it goes to, quoted as that database wants it, and the log
shows what was sent.  A `:` in a text, a comment or a cast (`::int`) is left
alone.

**Keep as a query…** saves it with a name and tags, for every connection or
only this one.  The **Queries** list beside the tables finds it by any
word of its name, tags or SQL; ▶ runs it at once.

A statement run with three different values is offered to be kept.  That is
found in the log on your computer, nothing is sent anywhere, and
**Settings › Queries** turns it off.

Queries are written into and read from `.sql` files, whose first lines hold
their names, tags and parameters: they can be kept in git.

### Built with the mouse

![A query built from tables, their columns ticked, joined by their relations](screenshots/desktop-query-built.png)

**Build a query…** (the Schema menu, or ⋯) writes the SQL while you choose:

- **Choose tables…**: they are joined by the relations between them.  Where
  there is none, draw a column to the other table's with the mouse, or tap the
  table's head and **Join it by…**.  The same table can be there twice.
- Tap a line to say whose rows stay without a pair: only pairs, every row of
  the one, of the other, or of both.
- Tap the columns you want to see.  Beside the tables each can be counted,
  summed, averaged, or its smallest and largest taken: the rest is grouped by
  itself.  Sort by it, leave it out of the result, or drag it to its place.
- **Add a condition…** tells which rows: all conditions must hold, or one is
  enough.  A value written as `:name` is asked for each time the query runs.

**Run** opens the result on a page of its own, **Open as SQL** the query
alone, to be gone on with by hand.  What was built is there when you come back,
until the connection is closed.  It does not read SQL back: what you change by
hand stays there.

### AI in the editor

Off until you turn it on under **Settings → AI in the editor**.  Then **Ask
AI…** (⌘I, or the stars above the editor) writes a query from what you ask,
in whatever language, and **Ask AI why** under a failed statement says what
is wrong and how it is right.  It answers in the window it was asked in; go on
asking there, and **Put it in the editor** takes the statement over.  It runs
nothing: you read it, and you run it.

What it writes is shown to the database first, which plans it without running
it.  If it does not understand it — a column that is not there, a word it does
not know — the model is told once, by itself, and writes it again; what is
still wrong is said beside the answer.  With small models this mends many of
the mistakes they make.  Where a database cannot plan a statement without
running it, this is left out.

In a [notebook](#notebooks), **Ask AI…** puts your question down as words and
the query under it, to be run and drawn there.

**Who is asked** is up to you:

- **A model on your own computer**, what it is set to at first: free, and
  nothing leaves for the internet.  Turned on, the workbench looks for Ollama,
  LM Studio or llama.cpp on this computer and takes the first model it finds;
  another can be chosen.  If there is none, get [Ollama](https://ollama.com),
  start it, and **Look again**: **Download a model** has it fetch one then —
  one of a few, with its size and which suits the memory of this computer, or
  any other by its name in [Ollama's library](https://ollama.com/library).  The
  download goes on while the settings are closed, and the model is set when it
  is there; stopped, or with the workbench closed, it goes on from where it was
  the next time you ask for it.  Ollama keeps the models: `ollama rm` and the
  name removes one.  With [LM Studio](https://lmstudio.ai) models are
  downloaded in it.

  A small model errs more on involved queries; a large one is slower, and
  wants more memory.  Ollama's models named `…:cloud` run on its servers, not
  here: none is taken by itself, and one you choose is marked.  The address may
  be a server of yours too, then what is sent goes there.  Where Ollama is
  asked, it is given room for all that is sent, or says that the model has too
  little; other programs may leave out what does not fit, so set a context of
  16,000 tokens or more in them.
- **Claude, with your own key**, from [platform.claude.com](https://platform.claude.com).
  What you ask is billed to that account.  The model set at first, Claude
  Opus 5.6, needs an account whose data is retained for 30 days; the model can
  be changed.  Should the model decline a question, another one of
  Anthropic's may be asked in the same request.

**What is sent**: the names of the tables, their columns, types and keys, what
[you noted of them](#what-the-data-means), your question, and — if you leave it
ticked — the statement at the cursor, with the texts, numbers and comments in
it left out; for a failed one its statement and the error, both whole, as why
it failed is often in a value.  Never a row.  **What is sent** in the window shows all of it, to the
letter, before you ask.  The key is in the system's keychain, goes only to the
address it was given for, and over the network only by https.

## Results

A click on a column's head sorts by it: rising, falling, as it came.  What
is sorted is what was read.  A double click on a cell shows the whole
value.  Cells are copied with ⌘C.

**Quick export** and **Copy** follow **Settings › Results › Quick export**.
**Export…** asks for everything each time: the format, encoding, line ends,
separator, quotes — and which columns, dragged into the order you want.
As SQL it writes `INSERT`s in the words of the database you choose, with
the list of columns or without, and a `CREATE TABLE` first if you want one.

### As a chart

The chart button above the grid, or ⌘⇧G, draws the result: bars, a line or
dots, guessed from its columns.  Above it you choose what goes along, which
figures are drawn, what splits them, and whether rows of the same place are
added up, averaged or counted.  The pointer tells the values.  What does not
fit — more than 20 000 rows, more names than there is room for — is said
under the chart, not left out in silence.  It is saved as SVG or PNG; the
rows are a click away as they were.

### On a map

The map button above the grid, or **Show it on a map** in the Result menu,
draws where the rows are.  It takes

- two columns of degrees, named like `latitude` and `longitude` (`lat`, `lng`,
  `shop_lat` and the like as well), or
- one column of places: PostGIS's and MySQL's geometries, `POINT(19 47.5)`,
  GeoJSON, PostgreSQL's points, or `47.5, 19` in a column named after it.

If there are several, choose under **Where**.  **Coloured by** tells the rows
apart by a column.  Points that would cover each other are drawn as one, with
their number: a tap goes nearer.  A tap on a point, a line or an area shows its
row.  What is measured in metres of another system (its SRID is told) is not
drawn: ask for it with `ST_Transform(…, 4326)`.

The outlines of the world, its lakes and towns are in the app: nobody is told
what you look at.  **Show streets** asks OpenStreetMap for pictures of the part
you see, and says so before the first time.  Its servers then know your address
and that part of the world, but nothing of your data.

![Rows on a map, coloured by their kind](screenshots/desktop-map.png)

### Alerts

**Alert when a value changes…** (the Query menu) asks the statement at the
cursor again and again, every five seconds to every hour, and tells when a
value of its first row, or the number of its rows, goes above or below a
limit, is or is not something, or changes at all.  A bar appears over
whatever page you are on, and on macOS and Linux a notification of the
system's; it is in the log too.  It is told once, and again only after it was
over.  A query that cannot be asked any more is told as well.

**Alerts…** (the View menu, or the bell beside the tabs) lists them.  Each
works over a session of its own, on any database, only with statements that
read — a value about people is not told while such are hidden — and **only while the workbench runs**: for what has
to be watched at night use a server's own monitoring.  Closing the page does
not end an alert; only its × in the list does, or removing its connection.
They go on at the next start by themselves.  One whose password was typed and
not saved waits until you connect to its database again.  An alert on a
database in memory ends with its page.

### A dashboard

![Queries on one page: a figure, a chart and rows](screenshots/desktop-dashboard.png)

Several queries on one page, asked again by themselves: **Dashboard** in the
View menu.  **Put it on the dashboard…** (the Query menu) adds the statement
at the cursor under a title.  A single value is shown large, a few rows with a
number in them as a chart, others as rows; the ⋯ of each changes that, moves
it, renames it, or opens it in the editor.  The clock at the top says how often
they are asked, from every ten seconds to every hour, or only when told.

Only statements that read are run, over a session of their own, so what you
run meanwhile does not hold them up.  When one cannot be asked, what it gave
last stays, with the reason under it.  Each connection has one dashboard, kept
on this device with its queries, never with their rows; a scratch database's
is gone with it.

### A report as PDF

**Save as PDF…** in a dashboard's ⋮, or **Save as PDF, with its results…** in
a notebook's, writes what is there to be printed or sent: words, charts as
drawings, and tables that go on from page to page under their headings, up to
1000 rows each.  A table too wide for a standing page turns the paper; one
too wide even for that is told in several, each with its first column.  The
statements themselves are in it only if you tick **With the statements**.

**Make a report regularly…** does the same by itself, every hour, day or week,
with the rows of that moment ([By themselves, at a time](#by-themselves-at-a-time)).
If one of its statements fails there is no report but a failure told, so none
goes out that lacks a part.

What is [about people](#hidden-from-others) is hidden in it if it is hidden on
the screen.  Its letters are Latin, Greek and Cyrillic; others, such as
Chinese or Arabic, are not in the font it carries and are drawn as boxes: use
**Save as a page, with its results…** for those.

### Joined with others

**Join it with others…** (the Results menu, or the two circles above the
grid) makes a table of the result in a scratch database of the built-in
nucleus.  Do it with results of as many databases as you like, or
**Import rows from a file…** there, and one query reads them all: orders from
PostgreSQL with customers from Oracle and a price list from Excel.  The
`JOIN` is begun for you.

The table is a copy, as the result was at that moment, with its filter and
order; a scratch database is in memory and goes with its page.  The table can
be made in any other open database as well: there it stays.

### Notebooks

![Words, a statement and its chart](screenshots/desktop-notebook.png)

**New notebook…** (the File menu; ⋮ in a small window) is a page of words,
statements and what they give, one under the other: a report that can be run
again.  Click on words to write them; a statement has the editor's colours and
suggestions, and runs with ⌘↩ or its arrow, **Run all** runs them from the top
to the first that fails.  What a statement gives is shown as rows, the first
100 of up to 5000 read, or as a chart with the same choices as any other.

Only statements that read run in it, over a session of its own, so running it
again never changes anything.

It is saved as a **Markdown** file, `.md`: the words, the statements in `sql`
blocks, and how each is drawn.  The rows are not in it.  So git shows what
changed, it reads well on GitHub, and any Markdown with `sql` blocks opens as
a notebook.  **Save as a page, with its results…** writes one HTML file, charts
included, for someone without the database; what is
[about people](#hidden-from-others) is left out of it if it is hidden.

### Rows alike

![The nearest rows, and what the index finds of them](screenshots/desktop-alike.png)

A table with a column of vectors (`vector`, `halfvec`) has **Rows alike…** in
its menu, and so has the Query menu: the rows nearest to a row, to a vector, or
— on nucleus, with a [model](https://github.com/davidsarosi92/nucleus) made —
to a text.  It works on nucleus and on PostgreSQL with pgvector.

An HNSW index is quick because it does not look at every row, so it can miss
some.  The page says which index answered, how many of the truly nearest it
found, and what both ways took.  **Measure the index** does that for 20 rows
taken at random at every *reach* (`hnsw.ef_search`): where the line goes flat, a
longer reach only costs time.  A server looks at every row of a small table, of
one `ANALYZE` has not seen, or at a long reach, index or not: the page says so,
and measures only where the index is used.  Without one it offers the statement
that makes it.  The search goes into the editor with **To the editor**.

### Hidden from others

**View › Hide what is about people** shows `••••••` in the columns that are
about people, for when others see your screen; copies and quick exports hide
them too, and nothing can be changed in such a result meanwhile.  **Export…**
has a tick of its own for it.  In a file equal values stay equal
(`‹hidden 3fa2c1›`), so it can still be counted and joined.  Which columns:
[below](#what-the-data-means).

### Finding rows

The funnel over the grid (⇧⌘F) shows only the rows that fit: a text in any
column, or conditions on chosen ones, all of which must hold.  Case and
accents do not matter.  It looks through the rows received; the server is
not asked again.  What is copied and exported is what is shown.

### Following relations

Open a cell — **Open the value** in its right-click menu, ⇧Enter, or hold it on
a phone.  Where
the tables have foreign keys it offers **Its row in …** for the row the
value refers to, and **Rows of … by …** for those that refer to it.  They
come beside the result you came from, which is pinned.

### Changing rows

Double-click a cell, press Enter, or just type over it; Tab and Enter keep
it and go on.  Delete marks a row to be deleted, **Add a row** adds one: a
cell left alone there gets its default.  A long value, and everything on a
phone, is changed in the sheet a cell opens.

**`NULL` and an empty text** are two things: `NULL` is written in the cell in
grey, an empty text leaves it blank.  Right-click a cell, or several that are
selected, for **Set to NULL** (⌘0), **Empty text** (⌘⌫) and **As it was**; in
a new row that is **Back to its default**.  On a phone they are in the cell's
sheet.  A column that cannot be `NULL`, or holds no text, is left as it is and
named.

![A new row by the query's WHERE, and what can be done with a cell](screenshots/desktop-new-row.png)

**A new row starts with what the query asks for**, so that it is among its rows
when it is run again.  A cell filled in so has a corner turned down, and is
changed like any other.  Taken over from the `WHERE` is what is certain:

| In the query | In the new row |
|---|---|
| `city = 'Pécs'`, `city IN ('Pécs')` | `Pécs` |
| `active`, `active = true`; `NOT active` | `true`; `false` |
| `deleted_at IS NULL` | `NULL` |
| `customer_id = :id` | the value given for `:id` |
| several with `AND` | each of them |
| `price > 100`, `LIKE`, `IN` with several, anything with `OR` | left alone |

The primary key is not filled in when the query gives all of it: that row is
there already.  Nor is a column the query does not show.

Nothing is sent until **Look over and save…**, which shows the statements
first.  All of them are done or none.  A row is found again by its primary
key and by what the changed cells had, so one that somebody else changed
meanwhile stops the save instead of being overwritten.  In an open
transaction the changes become part of it.

**Several cells**: draw over them with the mouse, or hold ⇧ with the arrows or
a click.  ⌘C copies them as spreadsheets take them, ⌘V pastes what was copied
from one, from the selected cell on:

- rows past the last one become new rows; an empty cell is `NULL` where that
  can be, and in a new row its default;
- one value, or a block that fits several times, fills all that is selected;
- numbers may be written as `1 234,50`, `1.234,50` or `1,234.50`.  What the
  comma is, is told by the pasted column as a whole.  Where that is not
  certain (`1,234` alone) the number stays as it is, and is refused at saving
  instead of guessed.  Write dates as `2024-12-24`;
- at most 5000 rows at once; for more import a file.

**Drawing on**: pull the small square at the selection's corner.  One value is
repeated; two or more numbers or days with an even step go on by it.

⌘Z in the grid, or **Undo** over it, takes back the last step, a whole paste
at once.  On a phone a cell's sheet has **Paste cells from here**.

This works where each row shown is one row of one table that has a primary
key, and the key is among the columns: not for joins, groups or computed
columns.  A cell that cannot be changed says why when it is opened.

## Tables

- **+** designs a new table, and a table's ⋮ menu changes, empties or drops
  it.  The SQL is in sight before it runs, with a warning where data can be
  lost.
  A column's type is chosen from those the database has, or typed: one it
  does not have is told of under the field.
- **Diagram** draws the schema.  Tables can be dragged, found, and one's
  relations lit; it is saved as SVG or PNG.
  - **Views** have a dashed frame, a colour of their own and an eye; dashed
    lines go to what they read from.  ⋯ leaves out the lines, or the views.
    A click on one offers its rows and its SQL.
  - **Schemas shown…** (⋯, where the database has several) puts others beside
    the one in use, each in a frame with its name.  What is shown, and where
    the tables stand, is kept.
- **Design a diagram…** is paper for a schema that is not there yet, or not
  so: [below](#a-schema-drawn).
- **Views, functions, procedures, triggers…** are under the tables, in a
  line that opens: those the database has (nucleus: views from 0.5.0,
  materialized views, sequences and types).  A click opens one's SQL on a page of its own, so
  written that running it puts it in place of what is there.  Where the
  database cannot replace one, the script drops it first: **Run all** does
  both.  **+** begins a new one.
- **Compare with another schema…** (the Schema menu, or ⋯) shows how this
  schema's tables differ from another's — of this connection, or of another
  open one of the same kind of database — and the statements that would make
  it alike.  You tick the tables; one that would be dropped is not ticked by
  itself.  Views and functions are not compared; rows are
  [table by table](#the-rows-of-two-tables-compared).
- **Migrations…** keeps changes of the schema as files:
  [below](#migrations).
- **As it was…** shows a table at an earlier time, or restores it into a new
  one (a nucleus that keeps its history).
- **Copy tables to another database…** makes them there in that database's
  own words — keys, rows, indexes, defaults, checks, relations, numbering —
  and counts the rows on both sides.  Nothing already there is replaced.
  What the other database has no equal for is named in the report: such an
  index, default or check is left out, never guessed at.  Views, functions
  and triggers are not taken.

### Another name, everywhere

![A table renamed, with the view and the function that speak of it](screenshots/desktop-rename.png)

**Rename everywhere…** in a table's menu gives the table, or one of its
columns, another name, and looks for what speaks of it: views, functions,
procedures, triggers, and the queries kept here for this connection or for
any.  Nothing is changed until you say so.

- What the database changes by itself is only told: views and triggers on
  nucleus and PostgreSQL.  The rest is written with the new name; open one to
  see it as it will be and as it is, and tick those you want.
- Only what surely means it is changed.  A name that may be another table's
  column, or stands in SQL put together as a text, is counted and left for you.
- What a view or a query shows keeps its name (`full_name AS name`), so that
  what reads from it goes on working.
- On nucleus, PostgreSQL and SQL Server all of it is done or none.  On MySQL,
  MariaDB and Oracle a change of a table cannot be taken back: if a step
  fails, you are told how far it got.
- What you noted of the table, and which of its columns are about people, goes
  with the new name.

It looks at the schema in use.  Programs outside the database it cannot see.

### Test data

**Fill with test data…** (a table's menu, or the Schema menu) makes up rows:
names, cities, e-mail addresses, prices and dates by what the columns are
called, and by their types otherwise.  Relations lead to rows that exist, so
of the tables ticked those that others refer to are filled first; unique
columns stay unique, and simple checks and enumerations are kept to.  What it
cannot satisfy is said, and then nothing of it stays, except on Oracle, where
the tables finished before it do.  Rows are added to what is there: nothing
is deleted.  Nobody in them is real, and the e-mail addresses lead nowhere.

It is not offered on a connection that is only to read.

### Is the data right?

![What is out of the ordinary in a table](screenshots/desktop-data-check.png)

**Check the data** in a table's menu reads the whole table and says what is
out of the ordinary, column by column: values missing, texts empty, the same
value in every row, a value there twice where nearly all are there once,
numbers far from the others, one word written in several ways (*Pécs*,
*pécs*), days long past or far ahead, and references to what is not there.
**See them** opens the rows on a page of their own.  It changes nothing, and
what it finds may well be right: it does not know what the data means.  On a
large table it takes as long as reading it does.

### A text in every table

![A text found in the tables of a database](screenshots/desktop-found.png)

**Find in every table…** (the Schema menu, or ⋯) looks for a text where you do
not know which table has it: an e-mail address, a name, an order's number.  It
says which tables have it, in which columns, with one of the values; a click
opens the rows on a page of their own.  Capitals do not matter unless you say
so.  Texts are looked at, and **In numbers and dates too** those as they are
written; views are not, as their rows are those of tables.  It stays in the
schema you work in until you turn that off.

It reads every row, a table at a time, and changes nothing.  On a large
database that takes a while and is work for the server; **Stop** ends it in
the middle of a table, and what was found until then stays.

### The rows of two tables compared

![The rows of two tables that differ](screenshots/desktop-rows.png)

**Compare its rows…** in a table's menu sets it beside another: of another open
connection, whoever made its database, or of the same one.

- A row is known by the primary key of the table you started from, or by the
  columns you choose; if two rows have the same, it says so and stops.
  Columns that **may differ**, such as when a row was written, can be left out.
- Values are compared by what they mean, not by how a database writes them:
  `12.30` and `12.3`, `true` and `1`, midnight and a day without a time are the
  same.  On Oracle an empty text and `NULL` are.
- It lists the rows missing here, those that are different, value by value,
  and those that are only here.  Tick what is to be done.  Rows that would be
  deleted are never ticked by themselves.
- **Open as SQL** puts the statements on a page; **Apply…** runs them: all, or
  none if one of the rows has changed since it was read.

Tables of any size can be compared: they are read once, and little is kept of
them in memory.  The first 10,000 rows that differ are listed; the rest are
counted.  It can be applied to the databases whose tables can be designed here;
others can be read from.

### Migrations

What changed on one database has to reach the others.  **Compare with another
schema…** shows the difference, and **Save as a migration…** there writes it
into a folder, best one that git keeps: `20261225010530_orders.sql`, and with
it, if you like, `20261225010530_orders.down.sql`, the way back.  Any SQL on a
page can be saved as one too.

**Migrations…** (the Schema menu) shows which of the folder's files the
database has, and applies those that wait, in order, to the first that fails.
On nucleus, PostgreSQL and SQL Server each is there whole or not at all; on
MySQL, MariaDB and Oracle what ran before an error stays, and you are told how
much.  Its ⋮ menu has more: apply only this one; **the database has it
already**, for where it was made; take the last one back.

The database keeps the list in a table, `workbench_migrations`, with a hash of
each file: one that was changed after it was applied is marked, so is one
whose file is gone, and one that came in later than others that are applied.
Files other tools wrote are read as well (`.sql`, `.up.sql`, `.down.sql`), but
not which of them those tools have applied.

### What the data means

**What the data means…** (the Schema menu, or a table's ⋮) is a dictionary:
write what a table or a column is — “status 3: cancelled” — and it is there
as you point at it among the tables.  [AI agents](ai-agents.md) are told it,
which makes their queries far better.

There too is which columns are **about people**: names, e-mail addresses,
phone numbers, birthdays and the like, known by the column's name in six
languages.  A click on **About people** has the last word; hold it to leave
it to the name again.

It is kept on this computer, by the database's address, not in the database:
all your connections to it share it, whatever the user.

### A schema drawn

**Design a diagram…** (the Schema menu, or ⋯) opens an empty paper;
**Change it on paper…** on the diagram's page takes the schema's tables onto
one.  The database stays as it is until you apply the plan.

- **Tables**: the button at the top, or a double click on the paper.  Type
  its name, then a field on each line, as `price numeric(12,2)`; an empty
  line ends it.  Once a field has a name, the types are offered under it, to
  be tapped or chosen with the arrow keys: the usual ones, those made in the
  database (an enum with its values), and the rest it has.  Typing narrows
  them; a type the database does not have is not taken.
- **Fields**: a double click on one renames or retypes it.  What refers to it
  follows.
- **Relations**: draw a line with the mouse from one field to another; from
  which end does not matter, the key is found.  By taps, as on a phone: tap a
  field, **Refers to…**, then the other.  From a table, **Refers to…** makes
  the field as well, and **Many to many…** a table between the two, whose
  key is both of theirs; it is a table like any other, to be renamed and
  given fields of its own.
- **What a relation is**: click its line.  Beside the paper (on a phone under
  **Properties…**) are its name, its kind, whether a row can be without it,
  and what happens when the row it refers to is deleted or its key changes.
  - On PostgreSQL and nucleus 0.5.0 also **when it is checked**: at once, or
    when the transaction ends, so that rows referring to each other can come
    in any order; and whether the **existing rows too**.  Off, a relation or a
    check is added to a large table without reading it, and turned on later,
    when the rows are looked at.
  - **One to one** makes its field unique; **Many to many** puts a table
    between the two instead.  At the line's ends a fork is many, a bar one.
  - **Turn it round** makes the other table refer to this one.
  - A field that is needed no more goes with it.  If the database has it
    already you are asked first, for its values are lost with it.  Which rows
    belonged together is not copied to the new field or table.

  ![A relation's properties beside the paper](screenshots/desktop-designer-relation.png)
- **Everything…** opens the whole table: indexes, checks, defaults.  Where the
  database has it (PostgreSQL, nucleus from 0.5.0) an index can be of some
  rows only: **Only rows where** `deleted_at IS NULL`, unique among those.
- **Views**: **View of it…** on a table, or **Add a view…** in the menu.
  Choose what it reads from and the query is written, joined by the
  relations; its fields are what the query shows.  A table let go over a view
  is joined to it too.  Once you have written the query by hand it is yours:
  it is changed in **Its query…** only.  Where the database has both kinds, a
  switch makes it a materialized one.

  ![A view's query, written by what it reads from](screenshots/desktop-designer-view.png)
- **Schemas…**, where a database has several: which of them the diagram is
  about, new ones too.  Each has a frame.  A table's **Schema** button moves
  it to another, and the relations and names follow; a relation may go from
  one schema to another.  A diagram of one schema names none, and can be
  applied to any.

  ![Two schemas on one paper](screenshots/desktop-designer-schemas.png)
- **Take back** (⌘Z) and **Do again** (⇧⌘Z) for every step.
- **Save** writes a small text file (`….diagram.json`) that git can compare.
  On a phone the app keeps it.  It is for one kind of database.
- **Apply…** compares the plan with the database, of this connection or
  another of its kind, and shows the SQL.  A new name is a new name: the rows
  stay.  A table that is not on the diagram stays too, unless you tick it.
  What would lose rows is said before you agree.  Schemas are made first,
  then tables, then views.  PostgreSQL and nucleus do not change a view in
  place, or a column under one: such views are dropped and made again, and
  you are told, for the rights given on them have to be given again.

### Functions and triggers

**Functions and triggers…** (the Schema menu, or ⋯) lists the functions,
procedures and triggers of the schema in use.  Search by name, table or type,
or choose one kind.  A line says what a function is given and gives back, and
when a trigger runs.

- **Run it…** asks for a value for each argument, and shows the SQL that comes
  of them.  What has a default is left to it until you type something; the
  arrow in a field gives `NULL`, or the default again.  The result opens on a
  page of its own, with the values that come back by `OUT` arguments.
- **The switch** turns a trigger off and on, where the database can.  Off
  asks first: it is off for everybody, and what changes meanwhile is not made
  up for.  MySQL and MariaDB have no such switch.  nucleus switches functions
  and procedures too: whatever calls one that is off fails, and says why.
- **New trigger…**: its table, before or after, at what, once a row or a
  statement, and the condition.  You get the SQL, to be looked at and run.  On
  PostgreSQL and nucleus **When it runs…** changes one that is there the same
  way.
- **Step through…** shows how one written in PL/pgSQL works, see below.
- A click opens its SQL, which makes it again in place of the one there when
  you run it.
- On nucleus (from 0.5.0) one may read other systems' tables, and writes none:
  the server refuses it (`0A000`).  Write into a table or a queue of the
  database, and let a program carry it over.

![Functions and triggers](screenshots/desktop-routines.png)

### Step by step

**Step through…** in the ⋮ of a function, a procedure or a trigger written in
PL/pgSQL runs it once and shows its steps: the statement that is next, what
every variable holds there, and what changed since the step before.  For a
trigger write the statement that makes it run.

| | |
| --- | --- |
| → | a step on, into what the statement calls |
| ← | a step back |
| ↓ | over what the statement calls |
| ↑ | out, to what called it |
| a tap on a statement | the next time that it runs |

The functions it calls and the triggers of the tables it writes are gone
through as well, up to 20 of the same schema.  What it says with `RAISE` is
beside the step, and an error at the statement where it happened.

The run is not held up at a statement: it is **recorded, then undone**.  In a
transaction of its own the routine is made to tell of its steps, your statement
is run, and all of it is rolled back.  So

- no lock waits while you think, and going back is as easy as going on;
- nothing it writes stays, but sequences go on, and what it does outside the
  database (another server, a file) is done;
- what it locks is locked for others while it runs, as in any run of it;
- a procedure with a `COMMIT` of its own cannot be recorded;
- 10,000 steps are kept, and 300 letters of a value.

You have to own the routine, or be allowed to replace it.  A connection that
only reads does not record.

![A function step by step, with its variables](screenshots/desktop-steps.png)

### Schedules

**Schedules…** (the Schema menu, or ⋯) is what the database runs by itself,
by the clock, whether the workbench runs or not: nucleus's schedules (from
0.5.0), MySQL's and MariaDB's events, and PostgreSQL's jobs where its `pg_cron`
extension is installed.

- A line says when one runs, when it does next, how it went the last time and
  what it runs.  The switch turns it off and on.
- **New schedule…**: by a cron line, with the common ones to choose from and
  the next five moments it means; every so many days, hours…; or once.  Which
  of these there are depends on the database.
- **What was run** lists the last 200 runs, with why one failed.  MySQL and
  MariaDB do not keep this.
- On nucleus each has a time zone of its own (UTC unless said), may be stopped
  after a time you give, may run on a branch, and makes up for a time the
  server was down, or not.  **Run it now** does not wait for its time.  A run
  marked `unknown` was cut off by the server's end: nobody can say whether it
  was done, so look before you run it again.  All of them are kept on the main
  branch: a page of another shows none.
- A server whose scheduler is switched off is said to be: none of its events
  runs.

The backups and exports the *workbench* makes by the clock are another thing:
they run only while it does.

![Schedules](screenshots/desktop-schedules.png)

## The server

The pulse beside the filter of the tables, or ⌘⇧U.  It asks over a session
of its own, every two seconds while it is open.

- **Load**: sessions, statements, commits, rows, the cache, with the last
  three minutes drawn.  What is worth a look — conflicts, deadlocks,
  sessions that wait — is marked.
- **Sessions**: who is connected, from where, what each runs and for how
  long.  Stop its statement, or end the session: its transaction is undone.
  Where sessions wait for a lock, the one that holds them up is named, with
  a button to end it.
- **Statements**: [what they cost](#what-statements-cost).
- **Databases**: which there are, whose, how big, how many are connected; a
  page in another of them with the same login, without typing a password.
  nucleus has them from 0.5.0; there a new one is closed until its owner lets
  others in, and those you may not enter are not told of.
  A new one is made with its owner, and who may enter: everybody who can log
  in to the server, as PostgreSQL has it, or only those chosen.  That can be
  changed later, as can its name, owner and limit of connections.  To drop
  one its name is typed.  Those you may not enter are marked.  In MySQL and
  MariaDB a database is a schema: they are made and dropped here, and who may
  enter is among a user's rights.
- **Users and roles**: made, changed, dropped; members of roles; rights on
  a table or on all of a schema's, given and taken back.  The SQL is shown
  before it runs, the password in it is not, there or in the log.
- **Below them**, what each database has of its own: tables and their size, indexes not used, locks, the last
  deadlock, settings; of nucleus the audit log, access rules, tokens, row
  security, branches, replication, the cluster.  Tap a head to sort,
  double-click a cell to see it whole.

![A server's databases](screenshots/desktop-databases.png)

![One of them: its owner, its limit, who may enter](screenshots/desktop-database.png)

### What statements cost

![The statements that take the time](screenshots/desktop-statements.png)

**Statements** on the page of the server shows where its time goes:

- **the dearest** as bars: by the time in all, the time of one run, how often
  they run, the rows they read, or how often they fail;
- **many or slow**: each a dot, to the right the more it runs, above the
  slower it is, the larger the more it takes in all;
- **worth a look**: what stands out, in words — one that takes most of the
  time, reads far more rows than it gives, was once far slower than it
  usually is, fails, or runs so often that it may be run row by row;
- **From now on** counts only what runs from that moment, and draws the
  work of each second: press it, do what is slow, and see what it was.

A tap on a statement tells all of it and opens it on a page, to explain or
examine.  The figures are the server's own.  PostgreSQL has them with the
extension `pg_stat_statements`, MySQL and MariaDB with `performance_schema`
on; SQL Server and Oracle know them only of statements they still keep.
What a server does not count is left empty.

**What the statements cost** at the log shows the same of what you ran from
here, on any database, by the workbench's own log.

A deadlock needs no help: the server finds it and gives up one of the
transactions.  nucleus has none: of two that write the same row one fails
with `40001` and can be run again.

What you may see and do is what your user may: most of this wants an
administrator.

## The network

**Server › Network…**, or **Network** on the page of connections: the servers
you have connections to, with their databases, and what is between them.  As a
graph or as a list; both show the same and do the same.  The graph can be saved
as SVG or PNG.

![The network: one nucleus that reads the tables of six other servers](screenshots/desktop-network.png)

- **A sphere** is a server, with the mark of what it is — nucleus's rings,
  PostgreSQL's elephant — or its name, or a plain mark if the workbench does
  not know it; it is coloured once it has answered.
  **The drums** around it are its databases.
- **A green dashed line** is a database that reads the tables of another; the
  arrow is the way the rows go.  A link that belongs to the whole server
  begins at the server.  **A violet line** is a copy, **a violet frame** a
  cluster, **a grey sphere** a server found that you have no connection to.
- The pointer over one tells its address; a click tells the rest beside it.
  What you move stays where you put it.
- **Nucleus servers started with `--announce`** (from 0.5.0) appear by
  themselves while the page is open; nothing is searched for that.  Each is
  asked what it is before it is drawn, without a login: its panel tells
  whether it offers encryption, and its release if its administrator lets it
  be told.  An iPhone or iPad does not hear them: search, or add by hand.
- **Search a network** asks each address of a range whether a nucleus is there.
  The ports are 20035 unless you say others: single ones, ranges
  (`20130-20150`), or `201*` for 20100-20199.  The fewer, the sooner it ends.
  Nobody is logged in and no password is sent.  Search only networks that are
  yours to search.  Servers of other makers come here when you save a
  connection to them.
- Nobody is logged in anywhere by opening the page: only what has a page open
  already is asked.  **Ask all** connects to the others.

### One database linked to another

Pull one onto the other, or choose two in the list, or use **Link with…**.
Nothing is done yet: a form opens with who reads and whose tables, and with
the SQL that will run.

![Linking two databases](screenshots/desktop-network-link.png)

| Who sees them | Whose tables | How | Writing |
|---|---|---|---|
| nucleus | nucleus | attached or imported foreign tables | no |
| nucleus (0.5.0) | PostgreSQL, MySQL, MariaDB, SQL Server, ClickHouse, Trino | the same | imported: as its login may; attached: as you choose (0.5.1); ClickHouse new rows only |
| nucleus (0.5.0) | Oracle, Db2 | the same, through `nucleus-odbc` | imported: as its login may; attached: as you choose (0.5.1) |
| PostgreSQL | PostgreSQL | `postgres_fdw` | as you choose |
| PostgreSQL | MySQL, MariaDB | `mysql_fdw` | as its login may |
| PostgreSQL | SQL Server | `tds_fdw` | no |
| PostgreSQL | Oracle | `oracle_fdw` | as you choose |
| MySQL, MariaDB | MySQL, MariaDB | `FEDERATED` tables | as its login may |
| SQL Server | SQL Server, Oracle | a linked server | as its login may |
| Oracle | Oracle | a database link | as its login may |
| Db2 | Db2 | nicknames | as its login may |
| DuckDB | PostgreSQL, MySQL, MariaDB | `ATTACH` | as you choose |
| ClickHouse | PostgreSQL, MySQL, MariaDB | a database of that engine | as its login may |
| Trino | PostgreSQL, MySQL, MariaDB, SQL Server, Oracle, ClickHouse | a catalog | as its login may |

What each needs first:

- **nucleus**: before 0.5.0 it reads other nucleus and PostgreSQL servers
  only, and writes to none.  To another machine the link is encrypted and the
  certificate checked; one that no public authority issued can be given in the
  form, as the authority's certificate or as the fingerprint of the server's
  own.  If the link does not work, the form tells where it got stuck: the
  name, the network, the encryption or the login.  The panel of a link tells
  how it is secured.  Attached tables are only read unless you turn **Only
  reading** off (from 0.5.1).  They have no rights of their own then: whoever may
  use the link may write what its login may.  Where rights are to be given table
  by table, import them.
- **nucleus to Oracle and Db2**: `nucleus-odbc`, a program that comes with
  nucleus's releases, and the vendor's ODBC driver, which you install under the
  vendor's terms.  Run it beside nucleus or beside the other database, with
  that database named in its settings:

  ```
  listen = 127.0.0.1:20050
  [erp]
  connection = DRIVER={Oracle 23 ODBC driver};DBQ=//db.internal:1521/ERP
  ```

  The form asks where the bridge is and what it calls the database (`erp`).
  TLS is to the bridge; from there on it is the driver's own.  Only links made
  in this workbench are drawn: nucleus does not tell what is behind a bridge.
- **PostgreSQL**: the extension on the server's machine; only `postgres_fdw`
  comes with it.
- **MySQL**: `federated` under `[mysqld]` in `my.cnf`.  **MariaDB**:
  `INSTALL SONAME 'ha_federatedx'`.  The workbench looks first: without the
  engine they may make empty tables of their own.  The tables are made one by
  one, as the other's are now, so a connection to both is needed.
- **SQL Server**: to Oracle, Oracle's OLE DB provider on its Windows machine;
  one that runs on Linux can be linked to SQL Servers only.  A linked server is open to every login when it is made; the
  workbench closes that and lets only yours use it.
- **Db2**: `FEDERATED YES` in the instance's configuration, and a connection
  to both.
- **DuckDB**: a page open on the file.  The link lasts as long as the page.
  Its extension is downloaded by DuckDB the first time.
- **Trino**: `catalog.management=dynamic`.  It writes the statement into its log
  **with the password**, and shows it on its web page: use a login that can do
  little.

Give a login that can only read, unless you mean to write.  Where the form has
no switch for encryption, the link's is set on the machines, not here.

Trino does not tell where a catalog leads, so only those made in this
workbench are drawn.  Two nucleus servers can also be made a copy or a cluster;
that needs commands on their machines, which are written out for you.

**Try it** in the panel of a link asks the server that reads whether it reaches
the other now; nucleus (0.5.0) also tells where it got stuck.  PostgreSQL,
MySQL, MariaDB, Db2 and DuckDB have no way to ask that: read a table instead.

### Suggest links

**Suggest links…** in the page's menu begins with what you want:

![What links are suggested for](screenshots/desktop-network-suggest.png)

- **To see everything from one place**: the database that can see the most of
  the others is proposed, with all it does not see yet.  Take out what you do
  not need; then each link has its form, one after another, as its login is
  needed.
- **To go on when a server is lost** (nucleus): the others follow the one whose
  data is kept, and one of them takes over by itself.  That takes three to
  vote; with two servers a witness on a third machine is added, which has no
  data.  Copies are made a moment later than the original: what was written
  in the last moment before a loss may be missing from them.  A server with
  several databases cannot be copied yet.
- **To have more room than one machine has** (nucleus): a cluster, which begins
  empty and with one database.  How to move one into it is in nucleus's
  `docs/cluster.md`.

**Try the ways between them** asks each server whether it reaches the others,
which your own machine reaching them does not tell.  It needs nucleus 0.5.0
and an administrator's login.

**Show the commands** writes out what to run on each machine; nothing is run
from here.  Words in capitals are yours to fill in.  Between machines nucleus
speaks only encrypted, so each needs a certificate that names its address, is
good for a server and a client, and comes from one authority.  The copies log
in as `replicator`, a user that is no administrator but can read everything:
keep its password as you would an administrator's.  While a copy is being
filled, the panel of the server it is made from tells how much was sent.

### Check that servers work together

**Check them…** in the panel of a server of a cluster, or of one with copies,
asks all of them you have a connection to: whether each answers and hears the
others, and whether every range of a cluster has its leader and its copies.
With **Write a row and read it elsewhere** a row is written through one and read
through each of the others, in a table made for it that is dropped afterwards;
in servers of your own it is done only when you tick it.

**Take out of the cluster…** has a node hand what it keeps to the others and
leave.  Its panel tells how many ranges it is still needed for; once it is gone,
its server can be stopped.  What is kept on three nodes moves only where there
is another to take it: with three, add one first.

### A simulated network

**Simulated network…** in the page's menu starts real nucleus servers on your
own machine, to try what a cluster or a copy does before you need one:

![A simulated cluster whose third server is stopped](screenshots/desktop-simulated.png)

| | |
|---|---|
| **A cluster** | one database over three to seven servers |
| **One server and its copies** | one is written, the others follow; one of them takes over when it is lost |
| **Servers by themselves** | two to seven, with small tables to link and join |

They stand in the graph and in the list beside your own, marked **simulated**,
and are linked, checked and opened like any other.  They have folders of their
own in the workbench's, are reached from your machine only, and are removed with
all that is in them when you end them or the workbench ends; after a crash, when
it starts next.  A page open in one is not kept for the next time unless there
is something in its editor.

**The server program** is not in the workbench's package.  If there is a
nucleus on your machine, it is used; you can choose another.  Otherwise nucleus
is downloaded when you first start a network (about 30 MB, from
`download.nucleusdb.org`), and is used only if it is exactly the one this
version of the workbench knows.

**Break it** stops a server as a power cut would, pauses it, cuts it off the
network or slows it down; **Put right** takes that back.  These are there for
simulated servers only.  A node of a cluster that is cut off hears nobody, but
what it says still goes out.

**The trial** moves money between a hundred accounts through all servers and
reads the total, which may never change, while the servers are broken one after
another.  It tells:

![What a trial came to](screenshots/desktop-simulated-trial.png)

- whether anything was lost that had been answered as done, and whether the
  total was right each time;
- for each fault, how long nothing could be written;
- how many transfers were refused, and how many were broken off without an
  answer: of those the program that asked does not know whether they were done.

Choose no fault, and it goes on until you stop it, while you break the servers
by hand.  Copies follow a moment later: what the lost server had not handed on
yet is lost with it, and the trial tells so.

On phones there is none: they start no servers.

**Drop the link…** in its panel takes the link and what was seen through it; the
other server's tables stay.

## Rows from files

**File › Import rows from a file…**, or the ⋮ of a table, reads CSV (and
tab-separated text), Excel (`.xlsx`) and JSON — an array, or a value a line.
The workbench finds out the separator, the encoding, whether the first row
has names, whether numbers have a decimal comma, and the type of each
column from the first 100 000 rows; all of it can be changed.

The rows go into a new table, with the types and the key you choose, or
into one that is there: columns of the same name are put together, and you
can match the others.  **Delete the rows it has first** replaces them.

All rows go in or none.  A value that does not fit is told with its line
and column.  In CSV nothing between two separators is `NULL`, and `""` is an
empty text.  In Excel a cell with an error such as `#N/A` is `NULL`.

## Files and backups

**Open an SQL file…**, **Save** and **Save as…** work on the page's text; a
dot on the tab marks what is not saved.

**Make a backup…** writes tables into one SQL file, with their keys, indexes
and relations.  You choose:

- **From**: the page's schema, which the file then does not name, so that it
  can be loaded into any; or, on PostgreSQL, MySQL and MariaDB, the whole
  database or some of its schemas.  Tables are ticked one by one.
- **What**: structure and rows, only the structure, or only the rows.
- **The file makes each table**: with a plain `CREATE`, only if it is not
  there, or again after dropping it.  This is written into the file in the
  database's own words, for whoever runs it with another program.  A table
  that is kept still gets the file's rows: those with the same keys fail.
- **Compressed**: a `.sql.gz`.

**Load a backup or run a file…** looks into the file first.  Of a backup made
here you tick the tables and choose structure, rows or both.  It says which
tables are there already, and how they differ from the backup's.  For those
you choose:

| | |
|---|---|
| Load nothing | the default |
| Leave them as they are | only the others are loaded |
| Add the rows to theirs | no row there is changed; one with a key that is there makes it fail |
| Drop them and make them again | you are shown what would be lost, and asked again |

Any other SQL file, a dump of another program among them, is run whole, of
any size, without opening it.  **Go on after errors** runs each statement by
itself and tells at the end which failed.  Files of `pg_dump` need its
`--inserts`.

On nucleus, PostgreSQL and SQL Server a file is loaded whole or not at all,
unless it is to go on after errors; on the others what came before an error
stays, and so does a dropped table's loss.

Good to know:

- A backup is **not encrypted**, compressed or not.
- Views, functions and triggers are in it only as far as nucleus has them;
  the workbench says what was left out, relations to tables you did not tick
  among it.
- Only the rows, into tables that refer to each other in a ring: on nucleus,
  PostgreSQL and SQL Server such relations are taken off and put back,
  checked; on MySQL and MariaDB they are not checked while loading; on Oracle
  it fails.
- On nucleus a file that makes tables only if they are not there cannot say
  so of types: run twice by another program it stops at them.
- For a server's real backups use its own tools as well.

### By themselves, at a time

![Backups and exports on a schedule](screenshots/desktop-scheduled.png)

**Scheduled backups, exports and reports…** (the File menu) makes a backup of
the schema, a file of what a query gives, or a [report](#a-report-as-pdf) of
the dashboard or a notebook, every hour, day or week.  Each file
is named by what you call it and the time, so none is written over; of those
it made itself it can keep the last few and delete the older ones, and it
never deletes any other file.  Each is told in the log, and a failure on the
screen too.

They are made **while the workbench runs**, whether their page is open or not,
until you remove them from the list or remove their connection.  What was due
while it did not run is made up for once at the next start; where the password
was typed and not saved, once you connect there again.  For backups
that must not depend on that, use the server's own.  A backup is plain text:
choose a folder that only those may read who may read the data.

## Keys

⌘ on macOS, Ctrl elsewhere.

| | |
|---|---|
| ⌘Enter | Run |
| ⌘I | ask AI, if it is turned on |
| ⌘K | find anything: a table, a query, a page, a connection, or what a menu does |
| ⌘⇧R | Run all |
| Ctrl Space | suggestions |
| ⌘N, ⌘T, ⌘W | new connection, another page, close the page |
| ⌘O, ⌘S, ⌘⇧S | open, save, save as |
| ⌘B | keep as a query |
| ⌘D | the diagram |
| ⌘⇧U | the server |
| ⌘E, ⌘⇧E | quick export, Export… |
| ⌘F | find and replace in the editor |
| ⌘⇧L | lay out the SQL |
| ⌘⇧F | find in the result |
| ⌘⇧G | the result as a chart |
| ⇧Enter | the cell's whole value, and where it leads |
| Enter or F2, Delete, Esc | in the grid: change the cell, delete the row, leave it as it was |
| ⇧ arrows, ⌘C, ⌘V, ⌘Z | in the grid: select, copy, paste cells, take back |
| ⌘0, ⌘⌫ | in the grid: `NULL`, an empty text |
| ⌘, | settings |

## Where things are

Connections, queries, the log and settings are in a nucleus database in the
app's own folder, readable by you alone; passwords are only in the
keychain.

| | |
|---|---|
| macOS | `~/Library/Application Support/nucleus-workbench` |
| Linux | `~/.local/share/nucleus-workbench` (or under `XDG_DATA_HOME`) |
| Windows | `%LOCALAPPDATA%\nucleus-workbench` |

`WORKBENCH_DATA` names another folder.  Nothing is sent to anyone but the
databases you connect to.

## Languages

**Settings → Appearance → Language**: English unless you choose German,
Spanish, French, Italian or Hungarian; it changes at once.  What a database
or its driver says is shown as it says it, and so are the workbench's own
messages about SQL, connections and files that failed: these are English.

## Versions and updates

**Settings → About**, or **⋯ → About and updates…**, says which version this
is and which nucleus is inside.

Once a day the workbench asks its download server whether there is a newer
version (GitHub, if that does not answer).  It sends nothing about you or your
databases; the server's log keeps the addresses that asked for 30 days, to
count downloads.  **Look for new versions** turns it off, and **Look now** asks
at once.

Otherwise it asks the internet for something only when you do: a driver or a
model to download, an AI elsewhere, or [streets on a map](#on-a-map).

When there is one, a line above the pages says so:

![A newer version offered above the pages](screenshots/desktop-update.png)

- **Update** fetches it, checks that it is the project's own, and makes it
  ready while you go on working;
- **Restart** puts it in place.  Pages come back as they were; what would be
  lost is asked about first, as when quitting;
- **Not now** puts that version off.  It is still in the settings.

If it cannot be put in place, the version you had stays and says why.  An app
installed from a `.deb` or `.rpm`, or where you may not write, tells of the new
version but does not replace itself: **Download** opens its page.  On phones
the store updates it.
