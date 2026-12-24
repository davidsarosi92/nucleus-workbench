<img src="app/assets/workbench.svg" width="72" alt="">

# nucleus workbench

A database workbench for [nucleus](https://github.com/davidsarosi92/nucleus)
and, through drivers, for other databases. **Early prototype.**

- `crates/wb-core`: connections, drivers, results, SQL. Every connection has
  a thread of its own; nothing the UI asks makes it wait.
- `crates/wb-ffi`: the core's C interface, for the Flutter app.
- `app`: the app (Flutter). Its build hook builds the core for the target.

Results of any size are kept under a fixed memory budget: what does not fit
goes to a temporary file, readable by the user alone and removed with the
result.

What it does so far:

- several connections and pages at once, each with a session of its own;
  connections saved, named, favourite (passwords in the system's keychain);
  a log of what ran; the live sessions with what each runs, to stop or
  disconnect; nothing uncommitted is closed unasked;
- nucleus over TLS, with client certificates; its branches, plans, index
  advice, statement statistics and schema as SQL;
- other databases through their makers' JDBC drivers (Java 17+), added as
  `.jar` files;
- each database offered only what it can do: its own quotes, comments,
  blocks and plans are in `crates/wb-core/src/profiles.json`. Tested with
  nucleus, PostgreSQL, MySQL, MariaDB, SQL Server and Oracle (the last two
  by hand, not in CI); Redshift's profile is not tried yet;
- tables designed: columns, keys, indexes, relations, checks and comments,
  made and changed in all six; the statements are in sight before they run;
- the schema as a diagram that arranges itself, saved as SVG or PNG;
- live queries: a result that keeps itself up to date; tables shown and
  restored as they were (nucleus with `--history`);
- plans drawn, with where the time went; queries examined, with fixes; a
  guided tour of nucleus on a scratch database;
- tables copied between databases with their keys, into nucleus and
  PostgreSQL so far: counted on both sides, nothing there replaced;
- light and dark;
- results sorted by their heads, exported as CSV, Excel, JSON or `INSERT`s
  in the words of the database they are for, copied;
- SQL files opened, changed and saved; a schema with its rows backed up into
  one, and files of any size run: all of it or nothing, where the database can.

```sh
cargo test --workspace
# With the servers to test against: see .github/workflows/ci.yml
cargo run --release --example large    # 10 million rows, measured
cd app
flutter run -d macos
flutter test integration_test/app_test.dart -d macos    # the app over the real core
```

The icons are drawn from `app/assets/workbench.svg` by `tools/icons.py`.

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md): a contribution needs its authors'
[licence agreement](CLA.md), signed by a comment on the first pull request.
Vulnerabilities are reported privately: [SECURITY.md](SECURITY.md).

## License

GNU Affero General Public License, version 3 only: see [LICENSE](LICENSE).

The marks of PostgreSQL, MySQL, MariaDB and SQLite in `app/assets/logos` are
from [Simple Icons](https://simpleicons.org) (CC0). They are their owners'
trademarks and only tell which database a connection leads to.
