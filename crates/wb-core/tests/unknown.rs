// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! A database the workbench has never heard of, by nothing but its JDBC
//! driver, or (SQLite) with a few lines of a profile. `WORKBENCH_TEST_UNKNOWN` has `jar|address` of each, parted by
//! spaces; `{tmp}` in an address is a folder of the test's own.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use wb_core::driver::*;
use wb_core::jdbc::Jdbc;
use wb_core::library::Library;
use wb_core::migrate::{Plan, State, migrate};
use wb_core::nucleus::Nucleus;
use wb_core::params::{Param, Type, fill};
use wb_core::session::*;

fn until(what: &str, mut f: impl FnMut() -> bool) {
    let from = Instant::now();
    while !f() {
        assert!(from.elapsed() < Duration::from_secs(30), "never: {what}");
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn run(c: &Conn, sql: &str) -> (Arc<Run>, RunStatus) {
    let r = c.run(sql, 0);
    until(sql, || r.status().phase.over());
    let s = r.status();
    (r, s)
}

#[test]
fn by_its_driver_alone() {
    let all = std::env::var("WORKBENCH_TEST_UNKNOWN").unwrap_or_default();
    std::thread::scope(|s| {
        for (i, one) in all.split_whitespace().enumerate() {
            s.spawn(move || works(i, one));
        }
    });
}

fn works(i: usize, one: &str) {
    let data = std::env::temp_dir().join(format!("wb-unknown-{}-{i}", std::process::id()));
    let (jar, url) = one.split_once('|').unwrap();
    let url = url.replace("{tmp}", data.to_str().unwrap());
    let library = Library::open(&data).unwrap();
    let id = library.add(&[PathBuf::from(jar)], None).unwrap().id;
    let open = {
        let (data, url) = (data.clone(), url.clone());
        move || {
            let l = Library::open(&data).map_err(Failure::lost)?;
            Ok(Box::new(Jdbc::connect(&l, &id, &url, "", "")?) as Box<dyn Session>)
        }
    };
    let c = Conn::open(Box::new(open.clone()), Limits { spill: std::env::temp_dir(), memory: 16 << 20 });
    until("the connection", || c.status().link != Link::Connecting);
    let s = c.status();
    assert!(matches!(s.link, Link::Ready | Link::Busy), "{url}: {s:?}");
    // Nothing is offered that could not work.
    let caps = s.caps;
    assert!(
        !caps.live && !caps.as_of && !caps.branches && !caps.receives && caps.check.is_none(),
        "{url}: {caps:?}"
    );
    assert!(caps.design.is_none() && caps.admin.is_none() && caps.measure.is_none(), "{url}: {caps:?}");

    for sql in [
        "CREATE TABLE \"Who is\" (id INTEGER PRIMARY KEY, name VARCHAR(50) NOT NULL)",
        "INSERT INTO \"Who is\" VALUES (1, 'it''s; é'), (2, 'two')",
        "CREATE TABLE things (id BIGINT PRIMARY KEY, who INTEGER REFERENCES \"Who is\" (id), n DECIMAL(10,2), \
         d DATE, ts TIMESTAMP, ok BOOLEAN, f DOUBLE)",
        "INSERT INTO things VALUES (1, 2, 12.30, '2024-02-29', '2026-07-02 03:04:05', true, 0.5), \
         (2, NULL, NULL, NULL, NULL, NULL, NULL)",
    ] {
        let (_, s) = run(&c, sql);
        assert_eq!(s.phase, Phase::Done, "{url}: {sql}: {:?}", s.error);
    }
    let (_, s) = run(&c, "SELECT nothing FROM nowhere");
    assert_eq!(s.phase, Phase::Failed, "{url}");
    let (r, s) = run(&c, "SELECT * FROM things ORDER BY id");
    assert_eq!((s.phase, s.count), (Phase::Done, 2), "{url}: {:?}", s.error);
    let set = r.result().unwrap();
    let row: Vec<_> = (0..7).map(|n| set.value(0, n).unwrap().unwrap()).collect();
    eprintln!("{url}: {row:?} {:?}", set.columns.iter().map(|c| &c.type_name).collect::<Vec<_>>());
    assert_eq!(row[..2], ["1", "2"], "{url}");

    // HSQLDB selects from something, always.
    let bare = if url.starts_with("jdbc:hsqldb:") { " FROM (VALUES (0)) v" } else { "" };

    // Values given for parameters, in the words of the standard.
    let given = [
        ("n", Type::Number, "12.3"),
        ("day", Type::Date, "2024-02-29"),
        ("from", Type::Timestamp, "2026-07-02 03:00"),
        ("ok", Type::Boolean, "true"),
        ("word", Type::Text, "DATE '1"),
    ]
    .map(|(name, kind, v)| Param { name: name.into(), kind, value: Some(v.into()), ..Param::default() });
    for (what, wanted) in [
        ("n = :n", 1),
        ("ok = :ok", 1),
        ("d = :day", 1),
        ("ts > :from", 1),
        ("d IS NULL OR :word = :word", 2),
    ] {
        let sql = format!("SELECT id FROM things WHERE {what}");
        let ready = fill(&sql, &caps.syntax, wb_core::design::Kind::Postgres, &given).unwrap();
        let (_, s) = run(&c, &ready);
        assert_eq!((s.phase, s.count), (Phase::Done, wanted), "{url}: {ready}: {:?}", s.error);
    }
    let (r, _) = run(
        &c,
        &fill(&format!("SELECT :word{bare}"), &caps.syntax, wb_core::design::Kind::Postgres, &given).unwrap(),
    );
    assert_eq!(r.result().unwrap().value(0, 0).unwrap().unwrap(), "DATE '1", "{url}");
    if let Some(e) = &caps.explain {
        let (_, s) = run(&c, &format!("{e} SELECT * FROM things"));
        assert!(s.phase == Phase::Done && s.count > 0, "{url}: {:?}", s.error);
    }

    // Its tables and their columns, as its driver tells them.
    until("the catalog", || c.catalog().tables.len() > 1);
    let k = c.catalog();
    let find = |n: &str| {
        k.tables.iter().find(|t| t.name.eq_ignore_ascii_case(n)).unwrap_or_else(|| panic!("{url}: {k:?}"))
    };
    let (who, things) = (find("Who is"), find("things"));
    assert!(who.columns[0].primary_key && !who.columns[1].primary_key, "{url}: {who:?}");
    assert_eq!(things.columns.len(), 7, "{url}");
    assert!(k.tables.len() < 10, "{url}: {:?}", k.tables.iter().map(|t| &t.name).collect::<Vec<_>>());
    // A name from the catalog opens the table.
    for t in [who, things] {
        let sql = format!("SELECT count(*) FROM {}", caps.syntax.path(&t.schema, &t.name));
        let (_, s) = run(&c, &sql);
        assert_eq!(s.phase, Phase::Done, "{url}: {sql}: {:?}", s.error);
    }

    // A long statement stops, and the session goes on.
    let digits: Vec<_> = (0..10).map(|n| format!("SELECT {n} AS d{bare}")).collect();
    let digits = format!("({})", digits.join(" UNION ALL "));
    let many = |n: usize| (0..n).map(|i| format!("{digits} t{i}")).collect::<Vec<_>>().join(", ");
    let (_, s) = run(&c, &format!("SELECT t0.d, 'xxxxxxxxxxxxxxxxxxxxxxxxxxxxxx' AS x FROM {}", many(5)));
    assert_eq!((s.phase, s.count), (Phase::Done, 100_000), "{url}: {:?}", s.error);
    // At any moment: also just as its driver begins with it.
    // HSQLDB's driver does not hear it: there only leaving the connection helps.
    let waits: &[u64] = if bare.is_empty() { &[300, 0, 1, 2, 3, 5, 8, 12, 20] } else { &[] };
    for &wait in waits {
        let r = c.run(&format!("SELECT sum(t0.d * t1.d) FROM {}", many(12)), 0);
        until("its work", || r.status().phase != Phase::Queued);
        std::thread::sleep(Duration::from_millis(wait));
        c.cancel(&r);
        until("the stop", || r.status().phase.over());
        assert_eq!(r.status().phase, Phase::Cancelled, "{url}, {wait} ms: {:?}", r.status().error);
    }
    assert_eq!(run(&c, &format!("SELECT 7{bare}")).1.phase, Phase::Done, "{url}");

    // And its tables can be had elsewhere.
    drop(c);
    if !url.contains(":mem") {
        let mut from = open().unwrap();
        let mut to = Nucleus::local(":memory:", "cache=16MB").unwrap();
        let plan = Plan {
            tables: [who, things].map(|t| (t.schema.clone(), t.name.clone())).to_vec(),
            append: false,
        };
        let r = migrate(&mut *from, &mut to, &plan, &Default::default()).unwrap();
        eprintln!("{url}: {:?}", r.iter().flat_map(|r| &r.notes).collect::<Vec<_>>());
        assert!(r.iter().all(|r| r.state == State::Copied && r.rows == 2), "{url}: {r:?}");
        // It is said that there may have been more.
        assert!(r.iter().all(|r| r.notes.len() == 1 && r.notes[0].contains("not taken")), "{url}: {r:?}");
        assert_eq!(to.catalog().unwrap().foreign_keys.len(), k.foreign_keys.len(), "{url}: {r:?}");
        let e = migrate(&mut to, &mut *from, &Plan { tables: vec![], append: false }, &Default::default());
        assert!(e.unwrap_err().message.contains("not into"));
    }
    let _ = std::fs::remove_dir_all(&data);
}
