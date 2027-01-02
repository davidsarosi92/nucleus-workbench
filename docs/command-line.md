# The command line

`workbench-cli` is the workbench without its window: exports, scripts,
backups, comparisons and migrations from a shell, a scheduler or CI.  One
program, which needs neither the app nor a display; other databases than
nucleus are reached through their JDBC drivers, which need Java 17: `workbench-cli driver
<name>` downloads both.

It is beside the packages of every release, for
[Linux](https://download.workbench.nucleusdb.org/latest/workbench-cli-linux-x86_64.tar.gz),
[macOS](https://download.workbench.nucleusdb.org/latest/workbench-cli-macos-universal.tar.gz) and
[Windows](https://download.workbench.nucleusdb.org/latest/workbench-cli-windows-x86_64.zip),
from 0.7.0 on.  From source: `cargo build --release -p wb-cli`.

```sh
workbench-cli export shop "SELECT * FROM orders WHERE placed > '2026-01-01'" -o orders.xlsx
workbench-cli backup shop -o shop.sql.gz
workbench-cli compare staging shop -o like-staging.sql
workbench-cli rows staging shop prices
workbench-cli migrate shop migrations --apply
```

`workbench-cli --help` lists every command and option.

## Which database

- **The name of a saved connection**, with all that is set there.  The
  workbench has to be closed meanwhile: what it keeps is one program's at a
  time.
- **An address**: `nucleus://user@host:20035/shop`, or `jdbc:…` with
  `--driver <file.jar>` the first time; repeated for the files it needs.  Or
  have the driver downloaded before: `workbench-cli driver PostgreSQL`, or as
  Maven names it, `workbench-cli driver group:artifact:version`.  Java comes with
  it where there is none.
- **A folder** of a nucleus without a server: `./data`.
- **`env:NAME`**: any of these, in a variable.

No password goes into an argument, where others on the machine could see it:
it is read from `WORKBENCH_PASSWORD` (and `WORKBENCH_USER` for `jdbc:`), or is
in the address that `env:` names, its special characters as `%40`.  Where two
databases are compared, `WORKBENCH_PASSWORD_TO` and `WORKBENCH_USER_TO` are
the second's, if it has others.

## In CI

It ends with **0** if all is well, **1** if the two databases differ or a
migration waits, **2** if it could not be done.  What is asked for goes to the
output, all else to the error output; `--json` tells it for a program.

```yaml
- name: The database is as the migrations make it
  env:
    SHOP: ${{ secrets.SHOP_URL }}      # nucleus://ci:…@db.example.com/shop
  run: |
    curl -fsSL https://download.workbench.nucleusdb.org/latest/workbench-cli-linux-x86_64.tar.gz | tar xz
    cli=$(ls -d workbench-cli-*)/workbench-cli
    mkdir made && $cli migrate ./made migrations --apply
    $cli compare ./made env:SHOP
```

## What it takes care of

- `export`, `backup`, `compare`, `rows` and `migrate` without `--apply` only
  read, and the server is told so where it can hold them to it.
- A connection saved as **read only** is not written to, and one marked as
  **production** only with `--yes`.
- `compare` and `rows` change nothing: `-o` writes the script that would, to
  be looked at and `run`.
- Where a saved connection has columns marked as private, `export` hides them
  unless `--show-private` is given.
- A script, a backup and a migration are loaded wholly or not at all, where
  the database can.
