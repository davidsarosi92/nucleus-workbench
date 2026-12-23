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
  a log of what ran;
- nucleus over TLS, with client certificates; its branches, plans, index
  advice, statement statistics and schema as SQL;
- other databases through their makers' JDBC drivers (Java 17+), added as
  `.jar` files;
- results sorted by their heads, exported as CSV, Excel or JSON, copied.

```sh
cargo test --workspace
# With the servers to test against: see .github/workflows/ci.yml
cargo run --release --example large    # 10 million rows, measured
cd app
flutter run -d macos
flutter test integration_test/app_test.dart -d macos    # the app over the real core
```

## License

GNU Affero General Public License, version 3 only: see [LICENSE](LICENSE).
