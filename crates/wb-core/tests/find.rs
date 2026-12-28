// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! A text found in the tables of each database. `WORKBENCH_TEST_DESIGN` as in
//! `design.rs`; nucleus is here anyway.

use std::path::PathBuf;
use std::sync::atomic::Ordering::Relaxed;
use std::time::{Duration, Instant};

use wb_core::design::Kind;
use wb_core::driver::*;
use wb_core::find::{Ask, Hit, find};
use wb_core::jdbc::Jdbc;
use wb_core::library::Library;
use wb_core::nucleus::Nucleus;
use wb_core::sort::Progress;
use wb_core::store::ColumnInfo;

struct Nowhere;
impl Sink for Nowhere {
    fn columns(&mut self, _: arrow_schema::SchemaRef, _: Vec<ColumnInfo>) -> Result<(), Failure> {
        Ok(())
    }
    fn batch(&mut self, _: arrow_array::RecordBatch) -> Result<Flow, Failure> {
        Ok(Flow::More)
    }
}

fn run(s: &mut dyn Session, sql: &str) {
    s.run(sql, &mut Nowhere).unwrap_or_else(|e| panic!("{sql}: {e:?}"));
}

#[test]
fn everywhere() {
    let all = std::env::var("WORKBENCH_TEST_DESIGN").unwrap_or_default();
    std::thread::scope(|s| {
        s.spawn(|| works(&mut Nucleus::shared(":memory:find", "cache=16MB", None).unwrap()));
        for (i, one) in all.split_whitespace().enumerate() {
            let p: Vec<String> = one.split('|').map(Into::into).collect();
            s.spawn(move || {
                let data = std::env::temp_dir().join(format!("wb-find-{}-{i}", std::process::id()));
                let library = Library::open(&data).unwrap();
                let id = library.add(&[PathBuf::from(&p[0])], None).unwrap().id;
                works(&mut Jdbc::connect(&library, &id, &p[1], &p[2], &p[3]).unwrap());
                let _ = std::fs::remove_dir_all(&data);
            });
        }
    });
}

fn works(s: &mut dyn Session) {
    let kind = s.caps().design.expect("it has a designer").kind;
    let text = match kind {
        Kind::Sqlserver => "nvarchar(200)",
        Kind::Oracle => "varchar2(200)",
        _ => "varchar(200)",
    };
    for t in ["wbf_a", "wbf_b"] {
        let _ = s.run(&format!("DROP TABLE {t}"), &mut Nowhere);
    }
    run(s, &format!("CREATE TABLE wbf_a (id int PRIMARY KEY, name {text}, note {text})"));
    run(s, &format!("CREATE TABLE wbf_b (id int PRIMARY KEY, mail {text}, n numeric(12,2))"));
    run(s, "INSERT INTO wbf_a VALUES (1, 'Zqx Anna', 'writes to ZQX@example.com')");
    run(s, "INSERT INTO wbf_a VALUES (2, '100%_zq', NULL)");
    for i in 1..=120 {
        run(s, &format!("INSERT INTO wbf_b VALUES ({i}, 'zqx{i}@example.com', 77123.45)"));
    }
    let ours = |s: &mut dyn Session, a: Ask| -> Vec<Hit> {
        let mut f = find(s, &a, &Progress::default()).unwrap_or_else(|e| panic!("{kind:?}: {e:?}"));
        assert!(!f.failed.iter().any(|(t, _)| t.to_lowercase().contains("wbf_")), "{kind:?}: {:?}", f.failed);
        f.hits.retain(|h| h.table.to_lowercase().starts_with("wbf_"));
        f.hits
    };
    let of = |t: &str| Ask { text: t.into(), ..Ask::default() };
    let h = ours(s, of("zqx"));
    assert_eq!(h.len(), 2, "{kind:?}: {h:?}");
    assert_eq!((h[0].rows, h[0].more, h[0].places.len()), (1, false, 2), "{kind:?}: {h:?}");
    assert_eq!((h[1].rows, h[1].more, h[1].places.len()), (100, true, 1), "{kind:?}: {h:?}");
    run(s, &h[0].sql);
    assert_eq!(ours(s, Ask { case: true, ..of("ZQX") }).len(), 1, "{kind:?}");
    assert_eq!(ours(s, Ask { whole: true, ..of("zqx anna") }).len(), 1, "{kind:?}");
    assert_eq!(ours(s, of("0%_z")).len(), 1, "{kind:?}");
    assert_eq!(ours(s, of("%zqx")).len(), 0, "{kind:?}");
    assert_eq!(ours(s, of("77123.4")).len(), 0, "{kind:?}");
    assert_eq!(ours(s, Ask { all: true, ..of("77123.4") }).len(), 1, "{kind:?}");
    for t in ["wbf_a", "wbf_b"] {
        run(s, &format!("DROP TABLE {t}"));
    }
}

#[test]
fn stopped_within_a_table() {
    let mut s = Nucleus::shared(":memory:find_stop", "cache=64MB", None).unwrap();
    run(&mut s, "CREATE TABLE much (id int PRIMARY KEY, t text)");
    run(&mut s, "INSERT INTO much SELECT i, repeat(i::text, 40) FROM generate_series(1, 300000) AS g(i)");
    let p = Progress::default();
    let ask = Ask { text: "nowhere".into(), ..Ask::default() };
    let whole = Instant::now();
    find(&mut s, &ask, &p).unwrap();
    let whole = whole.elapsed();
    std::thread::scope(|t| {
        t.spawn(|| {
            std::thread::sleep(Duration::from_millis(20));
            p.stop.store(true, Relaxed);
        });
        let r = find(&mut s, &ask, &p).unwrap();
        assert!(r.stopped, "{whole:?}");
    });
    run(&mut s, "SELECT 1");
}
