// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! How fast 100 000 rows go into each database of `WORKBENCH_TEST_DESIGN`.

use std::path::PathBuf;
use std::time::Instant;

use wb_core::driver::Session;
use wb_core::migrate::{Plan, migrate};

fn main() {
    let mut from = wb_core::nucleus::Nucleus::local(":memory:", "cache=64MB").unwrap();
    for sql in [
        "CREATE TABLE pour (id int PRIMARY KEY, name text, n numeric(10,2), at timestamp)",
        "INSERT INTO pour SELECT i, 'name ' || i::text, 1.25, '2026-01-02 03:04:05' FROM generate_series(1, 100000) AS g(i)",
    ] {
        from.client().execute(sql, &[]).unwrap();
    }
    for one in std::env::var("WORKBENCH_TEST_DESIGN").unwrap_or_default().split_whitespace() {
        let p: Vec<&str> = one.split('|').collect();
        let data = std::env::temp_dir().join(format!("wb-pour-{}", std::process::id()));
        let library = wb_core::library::Library::open(&data).unwrap();
        let id = library.add(&[PathBuf::from(p[0])], None).unwrap().id;
        let mut to = wb_core::jdbc::Jdbc::connect(&library, &id, p[1], p[2], p[3]).unwrap();
        for t in ["pour", "POUR"] {
            let _ = to.run(&format!("DROP TABLE {t}"), &mut Nowhere);
        }
        let plan = Plan { tables: vec![(String::new(), "pour".into())], append: false };
        let start = Instant::now();
        let r = migrate(&mut from, &mut to, &plan, &Default::default()).unwrap();
        println!("{}: {:?}, {:?} {:?}", to.server(), start.elapsed(), r[0].state, r[0].notes);
        let _ = to.run("DROP TABLE pour", &mut Nowhere);
        std::fs::remove_dir_all(&data).unwrap();
    }
}

struct Nowhere;
impl wb_core::driver::Sink for Nowhere {
    fn columns(
        &mut self,
        _: arrow_schema::SchemaRef,
        _: Vec<wb_core::store::ColumnInfo>,
    ) -> Result<(), wb_core::driver::Failure> {
        Ok(())
    }
    fn batch(
        &mut self,
        _: arrow_array::RecordBatch,
    ) -> Result<wb_core::driver::Flow, wb_core::driver::Failure> {
        Ok(wb_core::driver::Flow::More)
    }
}
