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

/// Left with a transaction open: rolled back, and the server told goodbye.
fn leaves_properly(make: impl Fn(bool) -> Conn) {
    let open = || make(false);
    let (c, other) = (open(), open());
    ok(&other, "DROP SCHEMA IF EXISTS wb_left CASCADE");
    // Of its own: other tests read the schemas they share meanwhile.
    ok(&other, "CREATE SCHEMA wb_left");
    ok(&other, "CREATE TABLE wb_left.t (id int)");
    ok(&c, "BEGIN");
    ok(&c, "INSERT INTO wb_left.t VALUES (1)");
    let pid = row(&ok(&c, "SELECT pg_backend_pid()"), 1).remove(0);
    let from = Instant::now();
    c.abandon();
    until("closed", || c.is_gone());
    assert!(from.elapsed() < Duration::from_millis(1200), "{:?}", from.elapsed());
    until("the server's end of it", || {
        row(&ok(&other, &format!("SELECT count(*) FROM pg_stat_activity WHERE pid = {pid}")), 1)[0] == "0"
    });
    assert_eq!(row(&ok(&other, "SELECT count(*) FROM wb_left.t"), 1)[0], "0");
    // Asleep, and told its schema first: it is in it when it connects.
    let later = make(true);
    later.choose_schema("wb_left");
    assert_eq!(later.status().link, Link::Asleep);
    assert_eq!(row(&ok(&later, "SELECT current_schema()"), 1)[0], "wb_left");
    // In the middle of a statement too.
    let long = c_running(&open);
    let from = Instant::now();
    long.abandon();
    until("closed", || long.is_gone());
    assert!(from.elapsed() < Duration::from_secs(3), "{:?}", from.elapsed());
    ok(&other, "DROP SCHEMA wb_left CASCADE");
}

fn c_running(open: &impl Fn() -> Conn) -> Conn {
    let c = open();
    ok(&c, "SELECT 1");
    let r = c.run("SELECT pg_sleep(60)", 0);
    until("it runs", || r.status().phase == Phase::Waiting);
    std::thread::sleep(Duration::from_millis(100));
    c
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
    let (to_url, to_user, to_password) = (url.clone(), user.clone(), password.clone());
    let (at, id) = (data.clone(), d.id.clone());
    leaves_properly(|later| {
        let (at, id, limits) = (at.clone(), id.clone(), limits.clone());
        let (url, user, password) = (url.clone(), user.clone(), password.clone());
        let open: Opener = Box::new(move || {
            let l = Library::open(&at).map_err(Failure::lost)?;
            Ok(Box::new(Jdbc::connect(&l, &id, &url, &user, &password)?))
        });
        if later { Conn::later(open, limits) } else { Conn::open(open, limits) }
    });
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

    // To PostgreSQL and back: the same rows, keys and types.
    {
        use wb_core::migrate::{Plan, State, migrate};
        let mut here = wb_core::nucleus::Nucleus::local(":memory:", "cache=32MB").unwrap();
        let mut back = wb_core::nucleus::Nucleus::local(":memory:", "cache=32MB").unwrap();
        for sql in [
            "CREATE TABLE wb_people (id int PRIMARY KEY, name text NOT NULL)",
            "INSERT INTO wb_people SELECT i, 'Ő''s \\ \"' || i::text FROM generate_series(1, 100000) AS g(i)",
            "CREATE TABLE wb_things (id bigint PRIMARY KEY, who int REFERENCES wb_people (id), n numeric(10,2), \
             at timestamptz, d date, t time, raw bytea, u uuid, ok boolean, tags text[], f float8, i interval)",
            "INSERT INTO wb_things VALUES (1, 7, 12.30, '2026-07-02 03:04:05.5+00', '2024-02-29', '01:02:03', \
             '\\x00ff', '00000000-0000-0000-0000-0000000000ff', true, ARRAY['a,b', 'c', NULL, 'NULL', '', 'x\"y\\z', ' '], 0.1, \
             INTERVAL '-12 mons 2 days -03:04:05.25'), \
             (2, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, 'Infinity', NULL)",
        ] {
            here.client().execute(sql, &[]).unwrap_or_else(|e| panic!("{sql}: {e}"));
        }
        let library = Library::open(&data).unwrap();
        let mut pg = Jdbc::connect(&library, &d.id, &to_url, &to_user, &to_password).unwrap();
        let plan = Plan {
            tables: ["wb_people", "wb_things"].map(|t| (String::new(), t.to_string())).to_vec(),
            append: false,
        };
        let start = Instant::now();
        let r = migrate(&mut here, &mut pg, &plan, &Default::default()).unwrap();
        eprintln!("there in {:?}", start.elapsed());
        assert!(r.iter().all(|r| r.state == State::Copied && r.notes.is_empty()), "{r:?}");
        let start = Instant::now();
        let r = migrate(&mut pg, &mut back, &plan, &Default::default()).unwrap();
        eprintln!("back in {:?}", start.elapsed());
        assert!(r.iter().all(|r| r.state == State::Copied && r.notes.is_empty()), "{r:?}");
        for sql in [
            "SELECT * FROM wb_things ORDER BY id",
            "SELECT count(*), md5(string_agg(id::text || name, ',' ORDER BY id)) FROM wb_people",
            "SELECT table_name, name, nullable, in_primary_key FROM nc_catalog.columns ORDER BY table_name, position",
            "SELECT table_name, columns, referenced_table FROM nc_catalog.foreign_keys",
        ] {
            assert_eq!(here.client().rows(sql, &[]).unwrap(), back.client().rows(sql, &[]).unwrap(), "{sql}");
        }
    }
    ok(&c, "DROP TABLE wb_things, wb_people");

    // A jar changed on the disk is not run.
    let stored = library.files(&d.id).unwrap().1.remove(0);
    std::fs::write(&stored, "other").unwrap();
    assert!(library.files(&d.id).unwrap_err().contains("has changed"));
    drop(c);
    library.remove(&d.id).unwrap();
    assert!(library.list().is_empty());
    std::fs::remove_dir_all(&data).unwrap();
}
