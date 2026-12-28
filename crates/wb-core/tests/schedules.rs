// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! What a database runs by the clock: made, changed, renamed, switched,
//! looked at and dropped. On the databases of `WORKBENCH_TEST_DESIGN` (see
//! `design.rs`) that can; a PostgreSQL with `pg_cron` may be given by
//! `WORKBENCH_TEST_CRON`, as one of those.

use std::path::PathBuf;

use arrow_array::RecordBatch;
use arrow_schema::SchemaRef;
use wb_core::design::Kind;
use wb_core::driver::*;
use wb_core::jdbc::Jdbc;
use wb_core::library::Library;
use wb_core::nucleus::Nucleus;
use wb_core::schedules::{self, Change, Finer, Schedule, Wanted, When};
use wb_core::store::ColumnInfo;

struct Nowhere;

impl Sink for Nowhere {
    fn columns(&mut self, _: SchemaRef, _: Vec<ColumnInfo>) -> Result<(), Failure> {
        Ok(())
    }
    fn batch(&mut self, _: RecordBatch) -> Result<Flow, Failure> {
        Ok(Flow::More)
    }
}

fn run(s: &mut dyn Session, sql: &str) {
    s.run(sql, &mut Nowhere).unwrap_or_else(|e| panic!("{sql}: {}", e.message));
}

fn own(s: &mut dyn Session) -> Vec<Schedule> {
    let all = schedules::list(s).unwrap_or_else(|e| panic!("{}", e.message)).schedules;
    all.into_iter().filter(|x| x.name.starts_with("wbs_")).collect()
}

fn through(s: &mut dyn Session) {
    let (kind, syntax) = (s.caps().design.unwrap().kind, s.caps().syntax);
    if schedules::abilities(kind).is_none() {
        assert!(schedules::list(s).is_err());
        return;
    }
    if schedules::list(s).unwrap_or_else(|e| panic!("{kind:?} {}", e.message)).trouble == Some("missing") {
        return;
    }
    for old in own(s) {
        run(s, &schedules::dropped(kind, &syntax, &old).unwrap());
    }
    let mut w = Wanted {
        name: "wbs_a".into(),
        when: if kind == Kind::Postgres {
            When::Cron { line: "*/5 * * * *".into() }
        } else {
            When::Every { count: 2, unit: "month".into(), from: "2024-01-31 03:00:00".into() }
        },
        sql: "DELETE FROM wbs_t WHERE n = 'it''s';".into(),
        on: false,
        comment: String::new(),
        zone: String::new(),
        finer: Finer::default(),
        was: None,
    };
    let make = |s: &mut dyn Session, w: &Wanted| {
        for sql in schedules::made(kind, &syntax, w).unwrap() {
            run(s, &sql);
        }
    };
    make(s, &w);
    let [a] = &own(s)[..] else { panic!("{kind:?}: {:?}", own(s)) };
    assert_eq!((&a.when, &*a.sql, a.on), (&w.when, "DELETE FROM wbs_t WHERE n = 'it''s'", false), "{kind:?}");
    assert_eq!(a.next, "", "{kind:?}: it is off");

    // Changed under its name, then switched, then under another name.
    w.when = if kind == Kind::Postgres {
        When::Every { count: 1, unit: "second".into(), from: String::new() }
    } else {
        When::Every { count: 15, unit: "minute".into(), from: "2024-01-01 00:00:00".into() }
    };
    w.sql = "SELECT 1".into();
    w.on = true;
    w.was = Some(a.clone());
    make(s, &w);
    let [a] = &own(s)[..] else { panic!("{kind:?}") };
    assert_eq!((&a.when, &*a.sql, a.on), (&w.when, "SELECT 1", true), "{kind:?}");
    if kind != Kind::Postgres {
        assert!(matches!(&a.next[14..16], "00" | "15" | "30" | "45"), "{kind:?} {}", a.next);
    }
    run(s, &schedules::switched(kind, &syntax, a, false).unwrap());
    assert!(!own(s)[0].on, "{kind:?}");
    run(s, &schedules::switched(kind, &syntax, a, true).unwrap());
    assert!(own(s)[0].on, "{kind:?}");
    w.name = "wbs_b".into();
    w.was = Some(a.clone());
    if kind != Kind::Postgres {
        w.comment = "what for".into();
    }
    make(s, &w);
    let [b] = &own(s)[..] else { panic!("{kind:?}: {:?}", own(s)) };
    assert_eq!((&*b.name, &*b.comment, b.on), ("wbs_b", &*w.comment, true), "{kind:?}");

    if kind == Kind::Postgres {
        // One that fails is told of, with why.
        w.was = Some(b.clone());
        w.sql = "SELECT 1/0".into();
        make(s, &w);
        let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
        let failed = loop {
            let all = schedules::history(s, Some(&b.id)).unwrap_or_else(|e| panic!("{}", e.message));
            if let Some(f) = all.into_iter().find(|r| r.failed) {
                break f;
            }
            assert!(std::time::Instant::now() < until, "it was never run");
            std::thread::sleep(std::time::Duration::from_millis(300));
        };
        assert!(failed.name == "wbs_b" && failed.message.contains("zero"), "{failed:?}");
        assert!(!own(s)[0].last.is_empty());
    } else {
        let once = When::Once { at: "2035-05-01 10:00:00".into() };
        w = Wanted { when: once.clone(), was: Some(b.clone()), ..w };
        make(s, &w);
        let b = &own(s)[0];
        assert_eq!((&b.when, &*b.next), (&once, "2035-05-01 10:00:00"), "{kind:?}");
        assert!(schedules::history(s, None).is_err());
    }
    let last = own(s).remove(0);
    run(s, &schedules::dropped(kind, &syntax, &last).unwrap());
    assert!(own(s).is_empty(), "{kind:?}");
}

#[test]
fn schedules_are_made_changed_and_looked_at() {
    let all = ["WORKBENCH_TEST_DESIGN", "WORKBENCH_TEST_CRON"].map(|v| std::env::var(v).unwrap_or_default());
    std::thread::scope(|scope| {
        for (n, one) in all.join(" ").split_whitespace().enumerate() {
            let p: Vec<String> = one.split('|').map(String::from).collect();
            scope.spawn(move || {
                let dir = std::env::temp_dir().join(format!("wb-schedules-{n}-{}", std::process::id()));
                let library = Library::open(&dir).unwrap();
                let driver = library.add(&[PathBuf::from(&p[0])], None).unwrap();
                let mut s = Jdbc::connect(&library, &driver.id, &p[1], &p[2], &p[3]).unwrap();
                through(&mut s);
                let _ = std::fs::remove_dir_all(dir);
            });
        }
    });
}

/// A nucleus that has them (0.5.0): `WORKBENCH_TEST_NEWER`.
#[test]
fn nucleus() {
    let Ok(at) = std::env::var("WORKBENCH_TEST_NEWER") else { return };
    let (host, port) = at.rsplit_once(':').unwrap();
    let mut s = Nucleus::connect(
        host,
        port.parse().unwrap(),
        "nucleus",
        Some("nucleus".into()),
        "nucleus",
        Some(false),
        &Certificates::default(),
        None,
    )
    .unwrap();
    let (s, kind) = (&mut s as &mut dyn Session, Kind::Nucleus);
    let syntax = s.caps().syntax;
    let change = |s: &mut dyn Session, c: Change| {
        for sql in schedules::statements(kind, &syntax, &c).unwrap() {
            run(s, &sql);
        }
    };
    for old in own(s) {
        change(s, Change::Drop { schedule: old });
    }
    let mut w = Wanted {
        name: "wbs_a".into(),
        when: When::Cron { line: "30 2 * * mon-fri".into() },
        sql: "SELECT 'it''s';".into(),
        on: false,
        comment: "what for".into(),
        zone: "Europe/Budapest".into(),
        finer: Finer { skip: true, limit: "10 min".into(), ..Finer::default() },
        was: None,
    };
    change(s, Change::Make { wanted: Box::new(w.clone()) });
    let a = own(s).remove(0);
    assert_eq!((&a.when, &*a.sql, a.on, &*a.zone), (&w.when, "SELECT 'it''s'", false, "Europe/Budapest"));
    assert!(
        a.finer.skip && !a.finer.limit.is_empty() && a.comment == "what for" && a.next.is_empty(),
        "{a:?}"
    );
    // As it was told, nothing about it is new.
    let same = Wanted { finer: a.finer.clone(), was: Some(a.clone()), ..w.clone() };
    assert!(schedules::made(kind, &syntax, &same).is_err());
    w = Wanted {
        name: "wbs_b".into(),
        when: When::Every { count: 15, unit: "minute".into(), from: String::new() },
        sql: "SELECT 1/0".into(),
        on: true,
        comment: String::new(),
        finer: Finer::default(),
        was: Some(a),
        ..w
    };
    change(s, Change::Make { wanted: Box::new(w.clone()) });
    let b = own(s).remove(0);
    assert_eq!((&*b.name, &b.when, b.on, &*b.comment, &b.finer), ("wbs_b", &w.when, true, "", &w.finer));
    assert!(!b.next.is_empty());
    // Run by hand it fails, and is told of with why.
    change(s, Change::Run { schedule: b.clone() });
    let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
    let failed = loop {
        let all = schedules::history(s, Some(&b.id)).unwrap_or_else(|e| panic!("{}", e.message));
        if let Some(f) = all.into_iter().find(|r| r.failed) {
            break f;
        }
        assert!(std::time::Instant::now() < until, "it was never run");
        std::thread::sleep(std::time::Duration::from_millis(300));
    };
    assert!(failed.message.contains("22012"), "{failed:?}");
    change(s, Change::Switch { schedule: b.clone(), on: false });
    assert!(!own(s)[0].on);
    change(s, Change::Drop { schedule: b });
    assert!(own(s).is_empty());
}
