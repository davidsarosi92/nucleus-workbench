// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! Others make and drop tables while the structure is read: what stays is
//! read whole every time, and nothing fails.  `WORKBENCH_TEST_DESIGN` and
//! `WORKBENCH_TEST_UNKNOWN` have `jar|address|user|password` of each
//! database, parted by spaces; nucleus is here anyway.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use wb_core::design::{self, Kind};
use wb_core::driver::*;
use wb_core::jdbc::Jdbc;
use wb_core::library::Library;
use wb_core::nucleus::Nucleus;

struct Nowhere;
impl Sink for Nowhere {
    fn columns(
        &mut self,
        _: arrow_schema::SchemaRef,
        _: Vec<wb_core::store::ColumnInfo>,
    ) -> Result<(), Failure> {
        Ok(())
    }
    fn batch(&mut self, _: arrow_array::RecordBatch) -> Result<Flow, Failure> {
        Ok(Flow::More)
    }
}

type Open<'a> = dyn Fn() -> Box<dyn Session> + Sync + 'a;

/// What was not as it should be, and how often.
fn watched(what: &str, open: &Open) -> BTreeMap<String, usize> {
    let mut a = open();
    let drop_kept = |s: &mut dyn Session| {
        for t in ["wbm_z", "wbm_a"] {
            let _ = s.run(&format!("DROP TABLE {t}"), &mut Nowhere);
        }
    };
    drop_kept(&mut *a);
    for sql in [
        "CREATE TABLE wbm_a (id int NOT NULL PRIMARY KEY, n int)",
        "CREATE TABLE wbm_z (id int NOT NULL PRIMARY KEY, a int, FOREIGN KEY (a) REFERENCES wbm_a (id))",
    ] {
        a.run(sql, &mut Nowhere).unwrap_or_else(|e| panic!("{what}: {e:?}"));
    }
    let (stop, made) = (AtomicBool::new(false), AtomicUsize::new(0));
    let mut wrong = BTreeMap::new();
    let mut reads = 0;
    std::thread::scope(|scope| {
        for w in 0..2 {
            let (stop, made) = (&stop, &made);
            scope.spawn(move || {
                let mut s = open();
                while !stop.load(Ordering::SeqCst) {
                    for i in 0..4 {
                        let t = format!("wbm_m{w}{i}");
                        let _ = s.run(&format!("CREATE TABLE {t} (id int NOT NULL PRIMARY KEY, a int, CHECK (a > 0), FOREIGN KEY (a) REFERENCES wbm_a (id))"), &mut Nowhere);
                        let _ = s.run(&format!("CREATE INDEX {t}_i ON {t} (a)"), &mut Nowhere);
                    }
                    for i in 0..4 {
                        if s.run(&format!("DROP TABLE wbm_m{w}{i}"), &mut Nowhere).is_ok() {
                            made.fetch_add(1, Ordering::SeqCst);
                        }
                    }
                }
            });
        }
        let kind = a.caps().design.map(|r| r.kind);
        let mut tell = |x: String| *wrong.entry(x).or_insert(0) += 1;
        let until = Instant::now() + Duration::from_secs(6);
        while Instant::now() < until {
            reads += 1;
            match a.catalog() {
                Err(e) => tell(format!("catalog: {} {}", e.code, e.message)),
                Ok(c) => {
                    let of = |n: &str| c.tables.iter().find(|t| t.name.eq_ignore_ascii_case(n));
                    for n in ["wbm_a", "wbm_z"] {
                        match of(n) {
                            None => tell(format!("catalog: no {n}")),
                            Some(t) if t.columns.len() != 2 => tell(format!("catalog: {n} without columns")),
                            Some(t) if !t.columns[0].primary_key => {
                                tell(format!("catalog: {n} without its key"))
                            }
                            _ => {}
                        }
                    }
                    if !c.foreign_keys.iter().any(|k| k.table.eq_ignore_ascii_case("wbm_z")) {
                        tell("catalog: wbm_z without its relation".into());
                    }
                    if c.tables.iter().any(|t| t.columns.is_empty()) {
                        tell("catalog: one gone half way".into());
                    }
                }
            }
            let Some(kind): Option<Kind> = kind else { continue };
            match design::read(&mut *a, kind) {
                Err(e) => tell(format!("design: {} {}", e.code, e.message)),
                Ok(all) => {
                    let whole = |t: &design::TableDesign| t.columns.len() == 2 && t.key.len() == 1;
                    for (n, keys) in [("wbm_a", 0), ("wbm_z", 1)] {
                        if !all.iter().any(|t| {
                            t.name.eq_ignore_ascii_case(n) && whole(t) && t.foreign_keys.len() == keys
                        }) {
                            tell(format!("design: {n} not whole"));
                        }
                    }
                    if all.iter().any(|t| t.columns.is_empty()) {
                        tell("design: one gone half way".into());
                    }
                }
            }
        }
        stop.store(true, Ordering::SeqCst);
    });
    drop_kept(&mut *a);
    let made = made.into_inner();
    eprintln!("{what}: {reads} reads while {made} tables were made and dropped: {wrong:#?}");
    assert!(reads > 0 && made > 0, "{what}: {reads} reads, {made} tables");
    wrong
}

#[test]
fn others_change_it() {
    let of = |v: &str| std::env::var(v).unwrap_or_default();
    let all = format!("{} {}", of("WORKBENCH_TEST_DESIGN"), of("WORKBENCH_TEST_UNKNOWN"));
    let wrong: Vec<_> = std::thread::scope(|s| {
        let mut run = vec![s.spawn(|| {
            let open = || {
                Box::new(Nucleus::shared(":memory:meanwhile", "cache=16MB", None).unwrap())
                    as Box<dyn Session>
            };
            ("nucleus".to_string(), watched("nucleus", &open))
        })];
        for (i, one) in all.split_whitespace().enumerate() {
            run.push(s.spawn(move || {
                let data = std::env::temp_dir().join(format!("wb-meanwhile-{}-{i}", std::process::id()));
                std::fs::create_dir_all(&data).unwrap();
                let one = one.replace("{tmp}", &data.to_string_lossy());
                // One program at a time has these files.
                if ["jdbc:h2:", "jdbc:duckdb:", "jdbc:hsqldb:"].iter().any(|u| one.contains(u)) {
                    return (String::new(), BTreeMap::new());
                }
                let mut p: Vec<&str> = one.split('|').collect();
                p.resize(4, "");
                let library = Library::open(&data).unwrap();
                let id = library.add(&[PathBuf::from(p[0])], None).unwrap().id;
                let what: String = p[1].split(':').nth(1).unwrap_or(p[1]).into();
                let open = || {
                    Box::new(
                        Jdbc::connect(&library, &id, p[1], p[2], p[3])
                            .unwrap_or_else(|e| panic!("{}: {e:?}", p[1])),
                    ) as Box<dyn Session>
                };
                let r = watched(&what, &open);
                drop(library);
                let _ = std::fs::remove_dir_all(&data);
                (what, r)
            }));
        }
        run.into_iter().map(|h| h.join().unwrap()).collect()
    });
    let wrong: Vec<_> = wrong.into_iter().filter(|(_, w)| !w.is_empty()).collect();
    assert!(wrong.is_empty(), "{wrong:#?}");
}
