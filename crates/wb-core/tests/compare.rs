// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! A schema made like another by the script comparing gives: on nucleus and
//! the databases of `WORKBENCH_TEST_DESIGN` (see `design.rs`).

use std::path::PathBuf;

use arrow_array::RecordBatch;
use arrow_schema::SchemaRef;
use wb_core::compare::{Comparison, compare};
use wb_core::design::{self, Kind, TableDesign};
use wb_core::driver::*;
use wb_core::jdbc::Jdbc;
use wb_core::library::Library;
use wb_core::nucleus::Nucleus;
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

const WANTED: &[&str] = &[
    "CREATE TABLE wbc_city (id INTEGER NOT NULL, name VARCHAR(60) NOT NULL, PRIMARY KEY (id))",
    "CREATE TABLE wbc_person (id INTEGER NOT NULL, name VARCHAR(80) NOT NULL, born DATE, points INTEGER DEFAULT 5, \
       city_id INTEGER, PRIMARY KEY (id), CONSTRAINT wbc_points CHECK (points > 1), \
       CONSTRAINT wbc_lives FOREIGN KEY (city_id) REFERENCES wbc_city (id))",
    "CREATE INDEX wbc_named ON wbc_person (name)",
    "CREATE TABLE wbc_same (id INTEGER NOT NULL, PRIMARY KEY (id))",
];
const THERE: &[&str] = &[
    "CREATE TABLE wbc_old (id INTEGER NOT NULL, PRIMARY KEY (id))",
    "CREATE TABLE wbc_person (id INTEGER NOT NULL, name VARCHAR(40), points INTEGER, old_id INTEGER, PRIMARY KEY (id), \
       CONSTRAINT wbc_points CHECK (points > 0), \
       CONSTRAINT wbc_was FOREIGN KEY (old_id) REFERENCES wbc_old (id))",
    "CREATE INDEX wbc_named ON wbc_person (points)",
    "CREATE TABLE wbc_same (id INTEGER NOT NULL, PRIMARY KEY (id))",
];

fn exec(s: &mut dyn Session, sql: &str) {
    s.run(sql, &mut Nowhere).unwrap_or_else(|e| panic!("{sql}: {}", e.message));
}

fn own(s: &mut dyn Session, kind: Kind) -> Vec<TableDesign> {
    let all = design::read(s, kind).unwrap();
    all.into_iter().filter(|t| t.name.to_lowercase().starts_with("wbc_")).collect()
}

fn clear(s: &mut dyn Session) {
    for t in ["wbc_person", "wbc_city", "wbc_old", "wbc_same"] {
        let _ = s.run(&format!("DROP TABLE {t}"), &mut Nowhere);
    }
}

fn through(s: &mut dyn Session) {
    let caps = s.caps();
    let kind = caps.design.as_ref().unwrap().kind;
    let look = |from: &[TableDesign], to: &[TableDesign], only: Option<&[String]>| -> Comparison {
        compare(kind, &caps.syntax, from, to, only).unwrap_or_else(|e| panic!("{kind:?}: {e}"))
    };
    clear(s);
    WANTED.iter().for_each(|q| exec(s, q));
    let wanted = own(s, kind);
    let nothing = look(&wanted, &wanted, None);
    assert!(nothing.script.statements.is_empty(), "{kind:?}: {nothing:?}");
    clear(s);
    THERE.iter().for_each(|q| exec(s, q));
    exec(s, "INSERT INTO wbc_person (id, name, points) VALUES (1, 'Anna', 7)");
    let there = own(s, kind);

    let c = look(&wanted, &there, None);
    let states: Vec<_> = c.tables.iter().map(|t| (t.name.to_lowercase(), t.state)).collect();
    let expected =
        [("wbc_city", "new"), ("wbc_old", "gone"), ("wbc_person", "changed"), ("wbc_same", "same")];
    assert_eq!(states, expected.map(|(n, s)| (n.to_string(), s)), "{kind:?}");
    let person = &c.tables[2].what;
    assert!(person.len() >= 8, "{kind:?}: {person:?}");
    assert!(c.script.warnings.iter().any(|w| w.contains("dropped with all its rows")), "{kind:?}");

    // Only the new table; and one whose relation would have nowhere to go.
    let name = |i: usize| c.tables[i].name.clone();
    let one = look(&wanted, &there, Some(&[name(0)]));
    assert_eq!(one.script.statements.len(), 1, "{kind:?}: {one:?}");
    let other = look(&wanted, &there, Some(&[name(2)]));
    assert!(other.script.warnings.iter().any(|w| w.contains("left out")), "{kind:?}: {other:?}");

    let r = design::run(s, kind, &c.script.statements, true);
    assert!(r.error.is_none(), "{kind:?}: {r:?}");
    let now = own(s, kind);
    let again = look(&wanted, &now, None);
    assert!(again.tables.iter().all(|t| t.state == "same"), "{kind:?}: {again:?}");
    exec(s, "DELETE FROM wbc_person WHERE id = 1 AND name = 'Anna'");
    clear(s);
}

#[test]
fn nucleus() {
    through(&mut Nucleus::local(":memory:", "cache=16MB").unwrap());
}

#[test]
fn others() {
    std::thread::scope(|scope| {
        for (n, one) in
            std::env::var("WORKBENCH_TEST_DESIGN").unwrap_or_default().split_whitespace().enumerate()
        {
            let p: Vec<String> = one.split('|').map(String::from).collect();
            scope.spawn(move || {
                let dir = std::env::temp_dir().join(format!("wb-compare-{n}-{}", std::process::id()));
                let library = Library::open(&dir).unwrap();
                let driver = library.add(&[PathBuf::from(&p[0])], None).unwrap();
                through(&mut Jdbc::connect(&library, &driver.id, &p[1], &p[2], &p[3]).unwrap());
                let _ = std::fs::remove_dir_all(dir);
            });
        }
    });
}
