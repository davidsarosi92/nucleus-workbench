// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! A database unlike nucleus and PostgreSQL: MySQL's and MariaDB's quotes,
//! comments, schemas and types. `WORKBENCH_TEST_MYSQL` has a driver's jar
//! and an address (user root, password wb), parted by a bar; more of them
//! by spaces. Without it there is nothing to test.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use wb_core::driver::*;
use wb_core::jdbc::Jdbc;
use wb_core::library::Library;
use wb_core::migrate::{Plan, State, migrate};
use wb_core::session::*;
use wb_core::sql::statements_in;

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

fn cell(r: &Run, column: usize) -> String {
    r.result().unwrap().value(0, column).unwrap().unwrap_or("NULL".into())
}

#[test]
fn mysql_and_mariadb() {
    let Ok(all) = std::env::var("WORKBENCH_TEST_MYSQL") else {
        eprintln!("skipped: WORKBENCH_TEST_MYSQL is not set");
        return;
    };
    std::thread::scope(|s| {
        for (i, one) in all.split_whitespace().enumerate() {
            let (jar, url) = one.split_once('|').unwrap();
            // A database of its own: other tests have tables of these names.
            let url = format!("{url}_types?createDatabaseIfNotExist=true");
            s.spawn(move || works(i, jar, &url));
        }
    });
}

fn works(i: usize, jar: &str, url: &str) {
    let data = std::env::temp_dir().join(format!("wb-mysql-{}-{i}", std::process::id()));
    let library = Library::open(&data).unwrap();
    let id = library.add(&[PathBuf::from(jar)], None).unwrap().id;
    let open = {
        let (data, id, url) = (data.clone(), id.clone(), url.to_string());
        move || {
            let l = Library::open(&data).map_err(Failure::lost)?;
            Ok(Box::new(Jdbc::connect(&l, &id, &url, "root", "wb")?) as Box<dyn Session>)
        }
    };
    let limits = Limits { spill: std::env::temp_dir(), memory: 16 << 20 };
    let c = Conn::open(Box::new(open.clone()), limits);
    until("the connection", || c.status().link != Link::Connecting);
    let caps = c.status().caps;
    // None of nucleus's own; tables can be copied in.
    assert!(!caps.live && !caps.as_of && !caps.branches && caps.receives && caps.check.is_none(), "{caps:?}");
    assert!(caps.views.is_empty());
    let syntax = caps.syntax;

    // A script in its own way of writing, names that need its quotes.
    let script = "
        DROP TABLE IF EXISTS `order`, `Vevő`; # a comment; with a semicolon
        CREATE TABLE `Vevő` (id int unsigned PRIMARY KEY, name varchar(50) NOT NULL);
        INSERT INTO `Vevő` VALUES (1, 'it\\'s; one'), (2, 'back\\\\slash');
        CREATE TABLE `order` (
          id bigint PRIMARY KEY, who int unsigned, total decimal(10,2), `at` datetime(3), d date, t time, y year,
          ok boolean, small tinyint, big bigint unsigned, f double, r float, raw blob, doc json,
          kind enum('a','b'), body longtext, FOREIGN KEY (who) REFERENCES `Vevő` (id));
        INSERT INTO `order` VALUES (1, 2, 12.30, '2026-07-02 03:04:05.678', '2024-02-29', '01:02:03', 2024,
          true, -5, 18446744073709551615, 0.1, 0.5, x'00ff', '{\"k\": [1]}', 'b', 'é\\n\"q\"'),
          (2, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL)";
    let all = statements_in(script, &syntax);
    assert_eq!(all.len(), 5);
    for s in all {
        ok(&c, &script[s]);
    }
    until("the catalog", || c.catalog().foreign_keys.len() == 1);
    let k = c.catalog();
    assert_eq!((k.schema.as_str(), k.tables.len()), ("shop_types", 2), "{:?}", k.tables);
    assert!(
        !k.schemas.iter().any(|s| ["mysql", "sys", "information_schema"].contains(&&s[..])),
        "{:?}",
        k.schemas
    );
    let table = k.tables.iter().find(|t| t.name == "order").unwrap();
    let path = syntax.path(&table.schema, &table.name);
    assert_eq!(path, "`order`");
    let r = ok(&c, &format!("SELECT * FROM {path} ORDER BY id"));
    assert_eq!(r.status().count, 2);
    assert_eq!(
        (cell(&r, 2), cell(&r, 6), cell(&r, 9)),
        ("12.30".into(), "2024".into(), "18446744073709551615".into())
    );

    // How it says a plan.
    for how in [&caps.explain, &caps.measure].into_iter().flatten() {
        ok(&c, &format!("{how} SELECT * FROM {path} WHERE total > 5"));
    }
    ok(&c, "BEGIN");
    assert_eq!(c.status().txn, Txn::Open);
    ok(&c, "DELETE FROM `order`");
    ok(&c, "ROLLBACK");
    assert_eq!(cell(&ok(&c, "SELECT count(*) FROM `order`"), 0), "2");
    let r = c.run("SELECT sleep(50)", 0);
    until("it runs", || r.status().phase == Phase::Waiting);
    std::thread::sleep(Duration::from_millis(200));
    let from = Instant::now();
    c.cancel(&r);
    until("the stop", || r.status().phase.over());
    assert!(from.elapsed() < Duration::from_secs(5));
    // Each is still given its own answer, after a large one left too.
    for n in 5..9 {
        assert_eq!(cell(&ok(&c, &format!("SELECT {n}")), 0), n.to_string());
    }
    let many = "WITH RECURSIVE n AS (SELECT 1 i UNION ALL SELECT i + 1 FROM n WHERE i < 900) SELECT a.i FROM n a, n b, n c";
    let from = Instant::now();
    let r = c.run(many, 50_000);
    assert_eq!((wait(&r).phase, r.status().count), (Phase::Done, 50_000), "{:?}", r.status().error);
    let r = c.run(many, 0);
    until("rows", || r.status().phase == Phase::Receiving);
    c.cancel(&r);
    until("the stop", || r.status().phase.over());
    assert!(from.elapsed() < Duration::from_secs(5), "{:?}", from.elapsed());
    for n in 5..9 {
        assert_eq!(cell(&ok(&c, &format!("SELECT {n}")), 0), n.to_string());
    }

    // Into nucleus: the same values.
    let mut from = open().unwrap();
    let mut to = wb_core::nucleus::Nucleus::local(":memory:", "cache=16MB").unwrap();
    let plan =
        Plan { tables: k.tables.iter().map(|t| (t.schema.clone(), t.name.clone())).collect(), append: false };
    let r = migrate(&mut *from, &mut to, &plan, &Default::default()).unwrap();
    eprintln!("{url}: {r:?}");
    assert!(r.iter().all(|r| r.state == State::Copied && r.rows == 2), "{r:?}");
    let v = to.client().rows(
        "SELECT id, who, total, at, d, t, small, big, raw, kind, body, ok FROM \"order\" ORDER BY id",
        &[],
    );
    let v: Vec<String> = v.unwrap()[0].iter().map(ToString::to_string).collect();
    assert_eq!(
        v,
        [
            "1",
            "2",
            "12.30",
            "2026-07-02 03:04:05.678",
            "2024-02-29",
            "01:02:03",
            "-5",
            "18446744073709551615",
            "\\x00ff",
            "b",
            "é\n\"q\"",
            "t"
        ]
    );
    let names = to.client().rows("SELECT name FROM \"Vevő\" ORDER BY id", &[]).unwrap();
    assert_eq!(names.iter().map(|r| r[0].to_string()).collect::<Vec<_>>(), ["it's; one", "back\\slash"]);
    assert_eq!(to.catalog().unwrap().foreign_keys.len(), 1);
    // Back again nothing is touched: the tables are there.
    let r = migrate(&mut to, &mut *from, &plan, &Default::default()).unwrap();
    assert!(r.iter().all(|r| r.state == State::Skipped), "{r:?}");

    ok(&c, "DROP TABLE `order`, `Vevő`");
    drop((c, from));
    std::fs::remove_dir_all(&data).unwrap();
}
