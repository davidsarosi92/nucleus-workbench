// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! SQL Server and Oracle by their profiles: types, blocks, stopping, large
//! results, the catalog, copying out of them. `WORKBENCH_TEST_OTHERS` has
//! `jar|address|user|password` of each, parted by spaces.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use wb_core::driver::*;
use wb_core::jdbc::Jdbc;
use wb_core::library::Library;
use wb_core::migrate::{Plan, State, migrate};
use wb_core::nucleus::Nucleus;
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

fn row(r: &Run) -> Vec<String> {
    let set = r.result().unwrap();
    (0..set.columns.len()).map(|c| set.value(0, c).unwrap().unwrap_or("NULL".into())).collect()
}

#[test]
fn sql_server_and_oracle() {
    let all = std::env::var("WORKBENCH_TEST_OTHERS").unwrap_or_default();
    for (i, one) in all.split_whitespace().enumerate() {
        let p: Vec<String> = one.split('|').map(Into::into).collect();
        works(i, &p, p[1].starts_with("jdbc:oracle"));
    }
}

fn works(i: usize, p: &[String], oracle: bool) {
    let data = std::env::temp_dir().join(format!("wb-others-{}-{i}", std::process::id()));
    let library = Library::open(&data).unwrap();
    let id = library.add(&[PathBuf::from(&p[0])], None).unwrap().id;
    let open = {
        let (data, p) = (data.clone(), p.to_vec());
        move || {
            let l = Library::open(&data).map_err(Failure::lost)?;
            Ok(Box::new(Jdbc::connect(&l, &id, &p[1], &p[2], &p[3])?) as Box<dyn Session>)
        }
    };
    let c = Conn::open(Box::new(open.clone()), Limits { spill: std::env::temp_dir(), memory: 16 << 20 });
    until("the connection", || c.status().link != Link::Connecting);
    assert!(matches!(c.status().link, Link::Ready | Link::Busy), "{:?}", c.status());
    let caps = c.status().caps;
    assert!(!caps.live && !caps.as_of && !caps.branches && caps.check.is_none(), "{caps:?}");
    let script = if oracle {
        r#"DROP TABLE IF EXISTS "Tétel 1";
CREATE TABLE "Tétel 1" (id NUMBER(10) PRIMARY KEY, n NUMBER(10,2), t VARCHAR2(50), d DATE, ts TIMESTAMP(3), c CLOB, r RAW(4), f BINARY_DOUBLE);
BEGIN
  INSERT INTO "Tétel 1" VALUES (1, 12.30, 'it''s; é', DATE '2024-02-29', TIMESTAMP '2026-07-02 03:04:05.678', 'long', HEXTORAW('00FF'), 0.1);
  INSERT INTO "Tétel 1" (id) VALUES (2);
END;
/
"#
    } else {
        r#"DROP TABLE IF EXISTS [Tétel 1];
GO
CREATE TABLE [Tétel 1] (id int PRIMARY KEY, n decimal(10,2), t nvarchar(50), d date, ts datetime2(3), c nvarchar(max), r varbinary(4), f float);
GO
BEGIN
  INSERT INTO [Tétel 1] VALUES (1, 12.30, N'it''s; é', '2024-02-29', '2026-07-02 03:04:05.678', N'long', 0x00FF, 0.1);
  INSERT INTO [Tétel 1] (id) VALUES (2);
END
GO
"#
    };
    let all = statements_in(script, &caps.syntax);
    assert_eq!(all.len(), 3, "{:?}", all.iter().map(|r| &script[r.clone()]).collect::<Vec<_>>());
    for s in all {
        ok(&c, &script[s]);
    }
    until("the catalog", || c.catalog().tables.iter().any(|t| t.name == "Tétel 1"));
    let k = c.catalog();
    let names: Vec<_> = k.tables.iter().map(|t| format!("{}.{}", t.schema, t.name)).collect();
    assert!(k.tables.len() < 40, "{names:?}");
    let t = k.tables.iter().find(|t| t.name == "Tétel 1").unwrap();
    assert!(t.columns[0].primary_key && !t.columns[1].primary_key, "{t:?}");
    let path = caps.syntax.path(&t.schema, &t.name);
    let r = ok(&c, &format!("SELECT * FROM {path} ORDER BY id"));
    assert_eq!(r.status().count, 2);
    let got = row(&r);
    let day = if oracle { "2024-02-29 00:00:00" } else { "2024-02-29" };
    assert_eq!(
        got[..6],
        ["1", if oracle { "12.3" } else { "12.30" }, "it's; é", day, "2026-07-02 03:04:05.678", "long"],
        "{got:?}"
    );
    assert_eq!(got[6..], ["\\x00ff", "0.1"], "{got:?}");

    // Large, in a bounded memory.
    let many = if oracle {
        "SELECT LEVEL AS n, RPAD('x', 100, 'x') AS t FROM dual CONNECT BY LEVEL <= 300000"
    } else {
        "SELECT TOP 300000 ROW_NUMBER() OVER (ORDER BY (SELECT 1)) AS n, REPLICATE('x', 100) AS t \
         FROM sys.all_columns a CROSS JOIN sys.all_columns b"
    };
    let s = wait(&ok(&c, many));
    assert_eq!(s.count, 300_000);
    assert!(s.usage.as_ref().unwrap().memory <= 20 << 20, "{:?}", s.usage);

    // Stopped at work, and the session goes on.
    let slow = if oracle {
        "SELECT count(*) FROM (SELECT LEVEL l FROM dual CONNECT BY LEVEL <= 30000) a \
         CROSS JOIN (SELECT LEVEL m FROM dual CONNECT BY LEVEL <= 30000) b WHERE MOD(a.l * b.m, 7) = 9"
    } else {
        "WAITFOR DELAY '00:00:50'"
    };
    let r = c.run(slow, 0);
    until("it is at work", || r.status().phase != Phase::Queued);
    std::thread::sleep(Duration::from_millis(500));
    let from = Instant::now();
    c.cancel(&r);
    let s = wait(&r);
    assert!(from.elapsed() < Duration::from_secs(10), "{:?}", from.elapsed());
    assert_eq!(s.phase, Phase::Cancelled, "{:?}", s.error);
    assert_eq!(row(&ok(&c, if oracle { "SELECT 7 FROM dual" } else { "SELECT 7" })), ["7"]);

    // Into nucleus.
    let mut from = open().unwrap();
    let mut to = Nucleus::shared(&format!(":memory:others{i}"), "cache=16MB", None).unwrap();
    let plan = Plan { tables: vec![(t.schema.clone(), t.name.clone())], append: false };
    let reports = migrate(&mut *from, &mut to, &plan, &Default::default()).unwrap();
    assert_eq!((&reports[0].state, reports[0].rows), (&State::Copied, 2), "{reports:?}");
    ok(&c, &format!("DROP TABLE {path}"));
    eprintln!("{}: all of it works", c.status().server);
}
