<!-- SPDX-FileCopyrightText: 2026 Dávid Sárosi
     SPDX-License-Identifier: AGPL-3.0-only -->

# Databases

What the app offers on a connection depends on what its database can do:
a button that could not work is not there.

## nucleus

Built in, over nucleus's own protocol (`ncp`), with TLS and client
certificates; or as an engine inside the app, for a scratch database or a
folder.  Stopping a statement at once needs a server newer than 0.4.7;
on an older one Stop takes effect once rows arrive.  Tables as they were
need a server run with `--history`.  What other sessions run is shown, and
can be stopped, on a server that tells it (0.4.8 and newer); on an older one
only who is connected.

## Others, through JDBC

Under **Settings › Databases › Drivers** add the `.jar` its maker gives
(with the jars it needs, if any).  It is copied into the app's folder under
its SHA-256, and a file changed since is not run.  A driver is a program: it
runs with your rights, in a process of its own, so that its failure is not
the app's.  Java 17 or newer has to be on the computer.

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

The **Server** page is tested on every change on nucleus, PostgreSQL, MySQL
and MariaDB.  For SQL Server and Oracle it is written after their makers'
documentation and **not tried yet**.  SQL Server has no way to stop another
session's statement, only to end the session.

A database with no profile works in a general way: its queries run and its
tables are listed as far as its driver tells, but plans, designing and
backups are not offered.

## Teaching it another

`crates/wb-core/src/profiles.json` has an entry for each, found by how its
JDBC address begins:

| Key | |
|---|---|
| `url`, `name`, `example` | how the address begins, what it is called, an example to show |
| `syntax` | its quotes, whether `\` escapes, whether `#` begins a comment, whether it has blocks of statements, the words it lacks |
| `explain`, `measure` | what goes before a statement to see its plan, and to run and measure it |
| `system_schemas` | what is the database's own and not shown |
| `reads_in_transaction`, `row_by_row` | what its driver needs to send rows as they come instead of all at once |
| `session`, `kill` | how a statement is ended from another session, where the driver cannot |
| `fixed_schema`, `own_schema_only` | what its schemas allow |
| `types`, `properties` | types whose names mislead; settings for its driver |
| `design` | whose rules its tables are made by (`design.rs`); leave it out if none fits |

Test it as `crates/wb-core/tests/others.rs` does, and say in the pull
request which version you tried.
