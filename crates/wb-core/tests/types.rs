// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! The types each database tells of: the usual ones are among them, one made
//! in it too, and what is not one is not. `WORKBENCH_TEST_DESIGN` as in
//! `design.rs`.

use std::path::PathBuf;

use wb_core::design::Kind;
use wb_core::driver::*;
use wb_core::jdbc::Jdbc;
use wb_core::library::Library;
use wb_core::nucleus::Nucleus;
use wb_core::types::{is_one, read};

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

#[test]
fn everywhere() {
    let all = std::env::var("WORKBENCH_TEST_DESIGN").unwrap_or_default();
    std::thread::scope(|s| {
        s.spawn(|| told(&mut Nucleus::shared(":memory:types", "cache=16MB", None).unwrap()));
        for (i, one) in all.split_whitespace().enumerate() {
            let p: Vec<String> = one.split('|').map(Into::into).collect();
            s.spawn(move || {
                let data = std::env::temp_dir().join(format!("wb-types-{}-{i}", std::process::id()));
                let library = Library::open(&data).unwrap();
                let id = library.add(&[PathBuf::from(&p[0])], None).unwrap().id;
                told(&mut Jdbc::connect(&library, &id, &p[1], &p[2], &p[3]).unwrap());
                _ = std::fs::remove_dir_all(data);
            });
        }
    });
}

fn told(s: &mut dyn Session) {
    let kind = s.caps().design.unwrap().kind;
    let all = read(s, kind).unwrap();
    // What the workbench offers, and what each of them says of itself.
    for t in kind.rules().types {
        assert!(is_one(&all, t), "{kind:?} has {t}: {all:?}");
    }
    for t in &all {
        assert!(is_one(&all, &t.name), "{kind:?}: {t:?}");
    }
    for t in ["strng", "intger", "", "varchar255"] {
        assert!(!is_one(&all, t), "{kind:?} has no {t}");
    }
    // A column of each that needs no length can be made of it.
    if kind == Kind::Mysql || kind == Kind::Mariadb {
        for t in all.iter().filter(|t| !["enum", "set", "varchar", "varbinary"].contains(&&*t.name)) {
            s.run("DROP TABLE IF EXISTS wbt_one", &mut Nowhere).unwrap();
            if let Err(e) = s.run(&format!("CREATE TABLE wbt_one (c {})", t.name), &mut Nowhere) {
                panic!("{kind:?} {}: {}", t.name, e.message);
            }
        }
        s.run("DROP TABLE IF EXISTS wbt_one", &mut Nowhere).unwrap();
    }
    if matches!(kind, Kind::Nucleus | Kind::Postgres) {
        _ = s.run("DROP TYPE wbt_mood", &mut Nowhere);
        s.run("CREATE TYPE wbt_mood AS ENUM ('sad', 'so so')", &mut Nowhere).unwrap();
        let all = read(s, kind).unwrap();
        let mood = all.iter().find(|t| t.name == "wbt_mood").unwrap_or_else(|| panic!("{kind:?}: {all:?}"));
        assert_eq!(mood.own.as_deref(), Some("sad, so so"));
        assert!(all[0].own.is_some(), "{kind:?}: made ones come first");
        s.run("DROP TYPE wbt_mood", &mut Nowhere).unwrap();
        assert!(!is_one(&read(s, kind).unwrap(), "wbt_mood"));
    }
}
