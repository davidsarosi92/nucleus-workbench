// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! Connections against the embedded engine, and against drivers that
//! hang, fail and panic.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use wb_core::driver::*;
use wb_core::session::*;

fn limits() -> Limits {
    Limits { spill: std::env::temp_dir(), memory: 4 << 20 }
}

fn local() -> Conn {
    let t = Target::Local { path: ":memory:".into(), database: None };
    Conn::open(Box::new(move || wb_core::connect(&t, &std::env::temp_dir())), limits())
}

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

#[test]
fn values_and_types() {
    let c = local();
    let r = ok(
        &c,
        "SELECT 1::int, 2.50::numeric, true, 'é'::text, NULL::int, DATE '2024-02-29', \
         TIMESTAMP '2024-02-29 12:30:00.5', ARRAY[1,2], '\\x01ff'::bytea, -1.5::float8, \
         '00000000-0000-0000-0000-0000000000ff'::uuid, TIME '01:02:03'",
    );
    let set = r.result().unwrap();
    let v: Vec<_> = (0..12).map(|i| set.value(0, i).unwrap()).collect();
    let v: Vec<_> = v.iter().map(|v| v.as_deref().unwrap_or("NULL")).collect();
    assert_eq!(
        v,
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
            "00000000-0000-0000-0000-0000000000ff",
            "01:02:03"
        ]
    );
}

#[test]
fn a_large_result_stays_in_its_budget() {
    let c = local();
    let r = ok(&c, "SELECT i, 'row ' || i::text AS t FROM generate_series(1, 1000000) AS g(i)");
    let u = r.status().usage.unwrap();
    assert_eq!(u.rows, 1_000_000);
    assert!(u.memory <= 4 << 20, "{u:?}");
    assert_eq!(r.result().unwrap().value(999_999, 1).unwrap().unwrap(), "row 1000000");
}

#[test]
fn errors_limits_and_transactions() {
    let c = local();
    let s = wait(&c.run("SELECT * FROM nowhere", 0));
    assert_eq!((s.phase, s.error.unwrap().code.as_str()), (Phase::Failed, "42P01"));
    let s = wait(&c.run("SELECT * FROM generate_series(1, 1000000)", 100));
    assert_eq!((s.phase, s.count, s.truncated), (Phase::Done, 100, true));
    assert_eq!(s.usage.unwrap().rows, 100);
    ok(&c, "BEGIN");
    assert_eq!(c.status().txn, Txn::Open);
    ok(&c, "ROLLBACK");
    assert_eq!(c.status().txn, Txn::Idle);
}

#[test]
fn the_catalog_follows_the_schema() {
    let c = local();
    ok(&c, "CREATE TABLE a (id int PRIMARY KEY, n text NOT NULL)");
    ok(&c, "CREATE TABLE b (id int PRIMARY KEY, a_id int REFERENCES a(id))");
    until("the catalog", || c.catalog().foreign_keys.len() == 1);
    let k = c.catalog();
    assert_eq!(k.tables.len(), 2);
    let a = &k.tables[0];
    assert!(a.columns[0].primary_key && !a.columns[1].nullable, "{a:?}");
    let f = &k.foreign_keys[0];
    assert_eq!((&*f.table, &*f.columns[0], &*f.references), ("b", "a_id", "a"));
    assert_eq!(f.referenced_columns, ["id"]);
}

#[test]
fn cancelling_stops_a_stream() {
    let c = local();
    let r = c.run("SELECT * FROM generate_series(1, 100000000)", 0);
    until("rows", || r.status().phase == Phase::Receiving);
    c.cancel(&r);
    let s = wait(&r);
    assert_eq!(s.phase, Phase::Cancelled);
    assert!(s.usage.unwrap().rows < 100_000_000);
    ok(&c, "SELECT 1"); // still usable
}

/// Statements that send nothing for long: stopped in the middle, at once, or
/// before they are sent, and never the one after.
#[test]
fn cancelling_stops_a_statement_without_rows() {
    let c = local();
    ok(&c, "CREATE TABLE t (id int PRIMARY KEY)");
    let long = "SELECT count(*) FROM generate_series(1, 100000000000)";
    for wait_ms in [300, 0, 1, 5, 20] {
        let r = c.run(long, 0);
        std::thread::sleep(Duration::from_millis(wait_ms));
        let from = Instant::now();
        c.cancel(&r);
        let next = c.run("INSERT INTO t SELECT coalesce(max(id), 0) + 1 FROM t", 0);
        assert_eq!(wait(&r).phase, Phase::Cancelled);
        assert!(from.elapsed() < Duration::from_secs(5), "{:?}", from.elapsed());
        assert_eq!(wait(&next).phase, Phase::Done);
    }
    // In a transaction it fails, as after any error.
    ok(&c, "BEGIN");
    let r = c.run(long, 0);
    std::thread::sleep(Duration::from_millis(50));
    c.cancel(&r);
    assert_eq!(wait(&r).phase, Phase::Cancelled);
    assert_eq!(c.status().txn, Txn::Failed);
    ok(&c, "ROLLBACK");
}

/// A driver that waits until broken, or panics.
struct Stuck(Arc<AtomicBool>);

impl Session for Stuck {
    fn run(&mut self, sql: &str, _: &mut dyn Sink) -> Result<Done, Failure> {
        if sql == "PANIC" {
            panic!("a bug");
        }
        while !self.0.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(1));
        }
        Err(Failure::lost("broken"))
    }
    fn catalog(&mut self) -> Result<Catalog, Failure> {
        Ok(Catalog::default())
    }
    fn txn(&self) -> Txn {
        Txn::Idle
    }
    fn caps(&self) -> Caps {
        Caps::default()
    }
    fn server(&self) -> String {
        "stuck".into()
    }
    fn breaker(&self) -> Option<Signal> {
        let b = Arc::clone(&self.0);
        Some(Arc::new(move || b.store(true, Ordering::Relaxed)))
    }
}

#[test]
fn a_stuck_driver_is_seen_and_left_without_waiting() {
    let broken = Arc::new(AtomicBool::new(false));
    let b = Arc::clone(&broken);
    let c = Conn::open(Box::new(move || Ok(Box::new(Stuck(Arc::clone(&b))))), limits());
    let r = c.run("UPDATE t SET x = 1", 0);
    let queued = c.run("SELECT 1", 0);
    until("stalled", || c.status().stalled);
    assert_eq!(c.status().doing, "running a statement");
    let from = Instant::now();
    c.cancel(&r);
    c.cancel(&queued);
    assert_eq!(queued.status().phase, Phase::Cancelled);
    assert!(r.status().cancelling);
    c.abandon();
    let e = r.status().error.unwrap();
    assert!(from.elapsed() < Duration::from_millis(200), "the caller waited");
    assert!(e.message.contains("whether its changes were made is not known"), "{e:?}");
    until("the break", || broken.load(Ordering::Relaxed));
    assert_eq!(c.run("SELECT 1", 0).status().phase, Phase::Failed);
}

#[test]
fn a_driver_that_panics_loses_its_connection_only() {
    let c = Conn::open(Box::new(|| Ok(Box::new(Stuck(Arc::default())))), limits());
    let s = wait(&c.run("PANIC", 0));
    assert!(s.error.unwrap().message.contains("a bug"));
    assert_eq!(c.status().link, Link::Lost);
}

#[test]
fn a_live_query_follows_another_session() {
    let open = || {
        let limits = Limits { spill: std::env::temp_dir(), memory: 4 << 20 };
        let opener = || {
            let t = Target::Local { path: ":memory:live".into(), database: None };
            wb_core::connect(&t, &std::env::temp_dir())
        };
        Conn::open(Box::new(opener), limits)
    };
    let (watcher, writer) = (open(), open());
    ok(&writer, "CREATE TABLE t (id int PRIMARY KEY, n numeric)");
    ok(&writer, "INSERT INTO t VALUES (1, 1.5)");
    let live = watcher.live("SELECT id, n FROM t WHERE n > 1;");
    until("the first result", || live.status().phase == Phase::Live);
    assert_eq!(live.status().changes, (1, 1, 0));
    ok(&writer, "INSERT INTO t VALUES (2, 7), (3, 0)");
    until("a change", || live.status().changes == (2, 1, 0));
    ok(&writer, "UPDATE t SET n = n + 1 WHERE id = 1");
    until("another", || live.status().changes == (3, 1, 1));
    let set = live.result().unwrap();
    assert_eq!((set.usage().rows, set.value(1, 1).unwrap().as_deref()), (2, Some("2.5")));
    watcher.cancel(&live);
    assert_eq!(wait(&live).phase, Phase::Done);
    // The connection is free again, and what cannot be live says why.
    ok(&watcher, "SELECT 1");
    assert_eq!(wait(&watcher.live("SELECT * FROM nowhere")).error.unwrap().code, "42P01");
    ok(&writer, "CREATE BRANCH side");
    let t = Target::Local { path: ":memory:live".into(), database: Some("side".into()) };
    assert_eq!(wb_core::connect(&t, &std::env::temp_dir()).unwrap().catalog().unwrap().branch, "side");
}

#[test]
fn asleep_until_needed_and_closed_when_left() {
    let opened = Arc::new(AtomicBool::new(false));
    let o = Arc::clone(&opened);
    let c = Conn::later(
        Box::new(move || {
            o.store(true, Ordering::Relaxed);
            let t = Target::Local { path: ":memory:".into(), database: None };
            wb_core::connect(&t, &std::env::temp_dir())
        }),
        limits(),
    );
    // One that is not there does not keep it from connecting.
    c.choose_schema("nowhere_at_all");
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!((c.status().link, opened.load(Ordering::Relaxed)), (Link::Asleep, false));
    c.refresh();
    until("connected", || c.status().link == Link::Ready && c.status().catalog_version > 0);
    ok(&c, "SELECT 1");
    assert!(!c.is_gone());
    c.abandon();
    until("closed", || c.is_gone());

    // Never connected: nothing to wait for.
    let c = Conn::later(Box::new(|| Err(Failure::lost("no"))), limits());
    c.abandon();
    assert!(c.is_gone());
}
