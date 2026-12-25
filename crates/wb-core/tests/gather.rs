// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! Results of every database (`WORKBENCH_TEST_DESIGN`, as in `design.rs`)
//! kept as tables of one scratch nucleus, joined there, and taken back.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use arrow_array::RecordBatch;
use arrow_schema::SchemaRef;
use wb_core::driver::*;
use wb_core::gather::keep;
use wb_core::jdbc::Jdbc;
use wb_core::library::Library;
use wb_core::nucleus::Nucleus;
use wb_core::store::{ColumnInfo, ResultSet};

#[derive(Default)]
struct Into(Option<Arc<ResultSet>>);

impl Sink for Into {
    fn columns(&mut self, s: SchemaRef, c: Vec<ColumnInfo>) -> Result<(), Failure> {
        let at = std::env::temp_dir().join(format!("wb-gather-{}-{:p}", std::process::id(), self));
        self.0 = Some(ResultSet::new(s, c, 1 << 20, at));
        Ok(())
    }
    fn batch(&mut self, b: RecordBatch) -> Result<Flow, Failure> {
        self.0.as_ref().unwrap().push(b).map_err(|e| Failure::new(e.to_string()))?;
        Ok(Flow::More)
    }
}

fn result(s: &mut dyn Session, sql: &str) -> Arc<ResultSet> {
    let mut to = Into::default();
    s.run(sql, &mut to).unwrap_or_else(|e| panic!("{sql}: {}", e.message));
    to.0.unwrap()
}

fn one(s: &mut dyn Session, sql: &str) -> String {
    let set = result(s, sql);
    let b = set.batch(0).unwrap().unwrap();
    let mut out = String::new();
    for (i, a) in b.columns().iter().enumerate() {
        if i > 0 {
            out.push('|');
        }
        wb_core::format::cell(&mut out, a, 0, usize::MAX);
    }
    out
}

const VALUES: &str = "1 AS id, 'Ő, \"é\" ''x''' AS name, CAST(12.50 AS DECIMAL(10,2)) AS price, \
                      CAST(NULL AS DECIMAL(5,1)) AS none, CAST('2026-01-02' AS DATE) AS day";

#[test]
fn many_databases_in_one_query() {
    let all = std::env::var("WORKBENCH_TEST_DESIGN").unwrap_or_default();
    let scratch = Mutex::new(Nucleus::shared(":memory:gather", "cache=16MB", None).unwrap());
    let none = Default::default();
    let mut tables = vec![];
    let mut here = Nucleus::local(":memory:", "cache=8MB").unwrap();
    let mut others: Vec<Box<dyn Session>> = vec![];
    for (i, o) in all.split_whitespace().enumerate() {
        let p: Vec<&str> = o.split('|').collect();
        let data = std::env::temp_dir().join(format!("wb-gather-lib-{}-{i}", std::process::id()));
        let library = Library::open(&data).unwrap();
        let id = library.add(&[PathBuf::from(p[0])], None).unwrap().id;
        others.push(Box::new(Jdbc::connect(&library, &id, p[1], p[2], p[3]).unwrap()));
    }
    let mut to = scratch.lock().unwrap();
    let mut sessions: Vec<&mut dyn Session> = vec![&mut here];
    sessions.extend(others.iter_mut().map(|s| &mut **s as &mut dyn Session));
    for (i, s) in sessions.iter_mut().enumerate() {
        let from = if s.server().contains("Oracle") { " FROM dual" } else { "" };
        let set = result(*s, &format!("SELECT {VALUES}{from}"));
        let k = keep(&set, &mut *to, &format!("From {i}"), &none)
            .unwrap_or_else(|e| panic!("{}: {}", s.server(), e.message));
        assert_eq!((k.rows, k.notes.len()), (1, 0), "{}: {k:?}", s.server());
        tables.push(k.table);
    }
    // All of them alike, whoever gave them.
    for t in &tables {
        let got = one(
            &mut *to,
            &format!(
                "SELECT a.name, b.price + 1, b.none IS NULL, b.day FROM \"From 0\" a JOIN \"{t}\" b USING (id)"
            ),
        );
        assert!(got.starts_with("Ő, \"é\" 'x'|13.50|t"), "{t}: {got}");
        assert!(got.contains("2026-01-02"), "{t}: {got}");
    }
    // Into each of the others too, and twice the same is refused.
    let set = result(
        &mut *to,
        "SELECT i AS id, 'n' || i::text AS \"Név\", i AS id FROM generate_series(1, 20000) AS g(i)",
    );
    for s in &mut sessions {
        let _ = result_or_none(*s, "DROP TABLE wb_gathered");
        let k =
            keep(&set, *s, "wb_gathered", &none).unwrap_or_else(|e| panic!("{}: {}", s.server(), e.message));
        assert_eq!((k.rows, k.notes.len()), (20_000, 1), "{}: {k:?}", s.server());
        assert!(keep(&set, *s, "wb_gathered", &none).is_err());
        assert_eq!(s.txn(), Txn::Idle, "{}", s.server());
        assert!(
            one(*s, "SELECT count(*), sum(id_2) FROM wb_gathered").starts_with("20000|200010000"),
            "{}",
            s.server()
        );
        let _ = result_or_none(*s, "DROP TABLE wb_gathered");
    }
}

fn result_or_none(s: &mut dyn Session, sql: &str) -> Option<()> {
    s.run(sql, &mut Into::default()).ok().map(|_| ())
}
