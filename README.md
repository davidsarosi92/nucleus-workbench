# nucleus workbench

A database workbench for [nucleus](https://github.com/davidsarosi92/nucleus)
and, through drivers, for other databases. **Early prototype.**

- `crates/wb-core`: connections, drivers, results, SQL. Every connection has
  a thread of its own; nothing the UI asks makes it wait.
- `crates/wb-ffi`: the core's C interface, for the Flutter app.

Results of any size are kept under a fixed memory budget: what does not fit
goes to a temporary file, readable by the user alone and removed with the
result.

```sh
cargo test --workspace
cargo run --release --example large    # 10 million rows, measured
```

## License

GNU Affero General Public License, version 3 only: see [LICENSE](LICENSE).
