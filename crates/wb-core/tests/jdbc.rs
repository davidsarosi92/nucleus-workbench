// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! PostgreSQL's own JDBC driver, added as a user adds it. Needs
//! `WORKBENCH_TEST_JAR`, `WORKBENCH_TEST_JDBC` (an address), and
//! `WORKBENCH_TEST_USER` and `_PASSWORD` when the server asks for them;
//! without the first two there is nothing to test.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use wb_core::driver::*;
use wb_core::jdbc::Jdbc;
use wb_core::library::Library;
use wb_core::session::*;

fn until(what: &str, mut f: impl FnMut() -> bool) {
    let from = Instant::now();
    while !f() {
        assert!(from.elapsed() < Duration::from_secs(60), "never: {what}");
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn wait(r: &Arc<Run>) -> RunStatus {
    until("the run's end", || r.status().phase.over());
    r.status()
}

fn ok(c: &Conn, sql: &str) -> Arc<Run> {
    let r = c.run(sql, 0);
    let s = wait(&r);
    assert_eq!(s.phase, Phase::Done, "{sql}: {:?}", s.error);
    r
}

fn row(r: &Run, columns: usize) -> Vec<String> {
    let set = r.result().unwrap();
    (0..columns).map(|c| set.value(0, c).unwrap().unwrap_or("NULL".into())).collect()
}

#[test]
fn postgresqls_driver() {
    let var = |k: &str| std::env::var(k).ok();
    let (Some(jar), Some(url)) = (var("WORKBENCH_TEST_JAR"), var("WORKBENCH_TEST_JDBC")) else {
        eprintln!("skipped: WORKBENCH_TEST_JAR and WORKBENCH_TEST_JDBC are not set");
        return;
    };
    let data = std::env::temp_dir().join(format!("wb-jdbc-{}", std::process::id()));
    let library = Library::open(&data).unwrap();
    let not = data.join("not.jar");
    std::fs::write(&not, "no jar").unwrap();
    assert!(library.add(&[not], None).is_err());
    let d = library.add(&[PathBuf::from(&jar)], None).unwrap();
    assert_eq!(d.class, "org.postgresql.Driver");
    assert!(!d.version.is_empty(), "{d:?}");
    assert_eq!(library.add(&[PathBuf::from(&jar)], None).unwrap().id, d.id, "one driver, added twice");
    assert_eq!(library.list().len(), 1);

    let (user, password) =
        (var("WORKBENCH_TEST_USER").unwrap_or_default(), var("WORKBENCH_TEST_PASSWORD").unwrap_or_default());
    let limits = Limits { spill: std::env::temp_dir(), memory: 16 << 20 };
    let (at, id) = (data.clone(), d.id.clone());
    let c = Conn::open(
        Box::new(move || {
            let l = Library::open(&at).map_err(Failure::lost)?;
            Ok(Box::new(Jdbc::connect(&l, &id, &url, &user, &password)?))
        }),
        limits,
    );
    let r = ok(
        &c,
        "SELECT 1::int, 2.50::numeric, true, 'é'::text, NULL::int, DATE '2024-02-29', \
         TIMESTAMP '2024-02-29 12:30:00.5', ARRAY[1,2], '\\x01ff'::bytea, -1.5::float8, \
         'NaN'::numeric, 9007199254740993::bigint, B'1010', 0.1::real",
    );
    assert_eq!(
        row(&r, 14),
        [
            "1",
            "2.50",
            "true",
            "é",
            "NULL",
            "2024-02-29",
            "2024-02-29 12:30:00.5",
            "{1,2}",
            "\\x01ff",
            "-1.5",
            "NaN",
            "9007199254740993",
            "1010",
            "0.1"
        ]
    );
    assert!(c.status().server.starts_with("PostgreSQL"), "{:?}", c.status());

    ok(&c, "DROP TABLE IF EXISTS wb_b, wb_a");
    ok(&c, "CREATE TABLE wb_a (x int, y int, n text NOT NULL, PRIMARY KEY (x, y))");
    ok(
        &c,
        "CREATE TABLE wb_b (id int PRIMARY KEY, ax int, ay int, FOREIGN KEY (ax, ay) REFERENCES wb_a (x, y))",
    );
    until("the catalog", || c.catalog().foreign_keys.iter().any(|k| k.table == "wb_b"));
    let k = c.catalog();
    let f = k.foreign_keys.iter().find(|k| k.table == "wb_b").unwrap();
    assert_eq!(
        (&f.columns[..], &f.referenced_columns[..]),
        (&["ax".to_string(), "ay".into()][..], &["x".to_string(), "y".into()][..])
    );
    let a = k.tables.iter().find(|t| t.name == "wb_a").unwrap();
    assert!(a.schema.is_empty() && a.columns[0].primary_key && !a.columns[2].nullable, "{a:?}");
    assert!(!k.tables.iter().any(|t| t.name == "pg_class"));

    // Another schema: its tables are named with it, until it is chosen.
    assert_eq!(k.schema, "public");
    ok(&c, "DROP SCHEMA IF EXISTS wb_s CASCADE");
    ok(&c, "CREATE SCHEMA wb_s");
    ok(&c, "CREATE TABLE wb_s.wb_c (id int)");
    let find = |name: &str| c.catalog().tables.iter().find(|t| t.name == name).map(|t| t.schema.clone());
    until("the new table", || find("wb_c").as_deref() == Some("wb_s"));
    assert!(c.catalog().schemas.contains(&"wb_s".to_string()));
    c.choose_schema("wb_s");
    until("the schema", || c.catalog().schema == "wb_s");
    assert_eq!((find("wb_c").as_deref(), find("wb_a").as_deref()), (Some(""), Some("public")));
    ok(&c, "SELECT * FROM wb_c");
    c.choose_schema("public");
    until("the first schema", || c.catalog().schema == "public");
    ok(&c, "DROP SCHEMA wb_s CASCADE");

    // Transactions are the user's.
    ok(&c, "BEGIN");
    assert_eq!(c.status().txn, Txn::Open);
    assert_eq!(wait(&c.run("INSERT INTO wb_a VALUES (1, 1, 'one')", 0)).count, 1);
    ok(&c, "SELECT * FROM wb_a");
    ok(&c, "ROLLBACK");
    assert_eq!(row(&ok(&c, "SELECT count(*) FROM wb_a"), 1), ["0"]);
    ok(&c, "BEGIN");
    let s = wait(&c.run("SELECT * FROM nowhere", 0));
    assert_eq!(s.error.unwrap().code, "42P01");
    assert_eq!(c.status().txn, Txn::Failed);
    ok(&c, "ROLLBACK");
    assert_eq!(c.status().txn, Txn::Idle);

    // Many rows, in little memory here and there.
    let r = ok(
        &c,
        "SELECT i AS id, 'Customer ' || i AS name, i * 1.5 AS total, now() + i * interval '1 s' AS at \
         FROM generate_series(1, 1000000) AS g(i)",
    );
    let s = r.status();
    eprintln!("a million rows: first in {:?} ms, all in {} ms, {:?}", s.first_row_ms, s.elapsed_ms, s.usage);
    assert_eq!(s.count, 1_000_000);
    assert!(s.usage.unwrap().memory <= 16 << 20);
    assert_eq!(r.result().unwrap().value(999_999, 1).unwrap().unwrap(), "Customer 1000000");

    // Stopped by the server itself: no row has come.
    let r = c.run("SELECT pg_sleep(50)", 0);
    until("it runs", || r.status().phase == Phase::Waiting);
    std::thread::sleep(Duration::from_millis(200));
    let from = Instant::now();
    c.cancel(&r);
    assert_eq!(wait(&r).phase, Phase::Cancelled);
    assert!(from.elapsed() < Duration::from_secs(5));
    let r = c.run("SELECT * FROM generate_series(1, 5000000)", 0);
    until("rows", || r.status().phase == Phase::Receiving);
    c.cancel(&r);
    assert_eq!(wait(&r).phase, Phase::Cancelled);
    ok(&c, "SELECT 1"); // and none after it
    ok(&c, "DROP TABLE wb_b, wb_a");

    // A jar changed on the disk is not run.
    let stored = library.files(&d.id).unwrap().1.remove(0);
    std::fs::write(&stored, "other").unwrap();
    assert!(library.files(&d.id).unwrap_err().contains("has changed"));
    drop(c);
    library.remove(&d.id).unwrap();
    assert!(library.list().is_empty());
    std::fs::remove_dir_all(&data).unwrap();
}
