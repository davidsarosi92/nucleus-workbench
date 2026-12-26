// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! Views are told from tables, with what they read from; keys have the
//! schemas of both ends.  Databases as in `meanwhile.rs`.

use std::path::PathBuf;

use wb_core::driver::*;
use wb_core::jdbc::Jdbc;
use wb_core::library::Library;
use wb_core::nucleus::Nucleus;
use wb_core::views::{self, Reads};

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

fn run(s: &mut dyn Session, all: &[&str]) {
    for sql in all {
        s.run(sql, &mut Nowhere).unwrap_or_else(|e| panic!("{sql}: {e:?}"));
    }
}

fn forget(s: &mut dyn Session, all: &[&str]) {
    for sql in all {
        let _ = s.run(sql, &mut Nowhere);
    }
}

fn kind(c: &Catalog, schema: &str, name: &str) -> TableKind {
    let is = |t: &&Table| t.schema.eq_ignore_ascii_case(schema) && t.name.eq_ignore_ascii_case(name);
    c.tables.iter().find(is).unwrap_or_else(|| panic!("{schema}.{name}: {:?}", c.tables)).kind
}

fn pairs(all: &[Reads]) -> Vec<String> {
    let path = |s: &str, n: &str| if s.is_empty() { n.to_lowercase() } else { format!("{s}.{n}") };
    all.iter()
        .filter(|r| r.view.to_lowercase().starts_with("wbv_"))
        .map(|r| format!("{} < {}", path(&r.schema, &r.view), path(&r.of_schema, &r.of)))
        .collect()
}

const MADE: [&str; 4] = [
    "CREATE TABLE wbv_a (id integer PRIMARY KEY, n integer)",
    "CREATE TABLE wbv_b (id integer PRIMARY KEY, a integer, FOREIGN KEY (a) REFERENCES wbv_a (id))",
    "CREATE VIEW wbv_v AS SELECT b.id, a.n FROM wbv_b b JOIN wbv_a a ON a.id = b.a",
    "CREATE VIEW wbv_w AS SELECT count(*) AS n FROM wbv_v",
];
const GONE: [&str; 4] = ["DROP VIEW wbv_w", "DROP VIEW wbv_v", "DROP TABLE wbv_b", "DROP TABLE wbv_a"];

fn plain(what: &str, s: &mut dyn Session) {
    forget(s, &GONE);
    run(s, &MADE);
    let c = s.catalog().unwrap();
    assert_eq!(kind(&c, "", "wbv_a"), TableKind::Table, "{what}");
    assert_eq!(kind(&c, "", "wbv_v"), TableKind::View, "{what}");
    match c.foreign_keys.iter().find(|k| k.table.eq_ignore_ascii_case("wbv_b")) {
        Some(key) => {
            let to = c.referred(key).unwrap_or_else(|| panic!("{what}: {key:?} {:?}", c.tables));
            assert_eq!(to.name.to_lowercase(), "wbv_a", "{what}");
        }
        // Its driver does not tell of keys.
        None => assert!(what.contains("duckdb"), "{what}: {:?}", c.foreign_keys),
    }
    assert_eq!(
        pairs(&views::reads(s, &c).unwrap()),
        ["wbv_v < wbv_a", "wbv_v < wbv_b", "wbv_w < wbv_v"],
        "{what}"
    );
    run(s, &GONE);
}

fn two_schemas(s: &mut dyn Session) {
    forget(s, &["DROP SCHEMA wbv_one CASCADE", "DROP SCHEMA wbv_two CASCADE"]);
    run(
        s,
        &[
            "CREATE SCHEMA wbv_one",
            "CREATE SCHEMA wbv_two",
            "CREATE TABLE wbv_one.t (id integer PRIMARY KEY)",
            "CREATE TABLE wbv_two.t (id integer PRIMARY KEY)",
            "CREATE TABLE wbv_two.k (id integer PRIMARY KEY, t integer REFERENCES wbv_one.t (id))",
            "CREATE VIEW wbv_two.wbv_v AS SELECT t.id FROM wbv_one.t JOIN wbv_two.k ON k.t = t.id",
            "CREATE MATERIALIZED VIEW wbv_one.wbv_m AS SELECT * FROM wbv_two.wbv_v",
        ],
    );
    let c = s.catalog().unwrap();
    assert_eq!(kind(&c, "wbv_one", "wbv_m"), TableKind::Materialized);
    let key = c.foreign_keys.iter().find(|k| k.schema == "wbv_two").unwrap();
    assert_eq!((&*key.table, &*key.references_schema, &*key.references), ("k", "wbv_one", "t"));
    assert_eq!(c.referred(key).unwrap().schema, "wbv_one");
    let wanted = ["wbv_one.wbv_m < wbv_two.wbv_v", "wbv_two.wbv_v < wbv_one.t", "wbv_two.wbv_v < wbv_two.k"];
    assert_eq!(pairs(&views::reads(s, &c).unwrap()), wanted);
    // Seen from within one of them.
    s.choose_schema("wbv_two").unwrap();
    let c = s.catalog().unwrap();
    let key = c.foreign_keys.iter().find(|k| k.table == "k").unwrap();
    assert_eq!((&*key.schema, &*key.references_schema), ("", "wbv_one"));
    assert!(pairs(&views::reads(s, &c).unwrap()).contains(&"wbv_v < wbv_one.t".to_string()));
    run(s, &["DROP SCHEMA wbv_one CASCADE", "DROP SCHEMA wbv_two CASCADE"]);
}

#[test]
fn nucleus() {
    let mut s = Nucleus::local(":memory:", "cache=16MB").unwrap();
    run(
        &mut s,
        &[
            "CREATE TABLE wbv_a (id integer PRIMARY KEY, n integer)",
            "CREATE MATERIALIZED VIEW wbv_m AS SELECT n, count(*) AS c FROM wbv_a GROUP BY n",
        ],
    );
    let c = s.catalog().unwrap();
    assert_eq!(kind(&c, "", "wbv_a"), TableKind::Table);
    assert_eq!(kind(&c, "", "wbv_m"), TableKind::Materialized);
    assert_eq!(pairs(&views::reads(&mut s, &c).unwrap()), ["wbv_m < wbv_a"]);
}

/// `jar|address|user|password` each, parted by spaces.
fn others(variable: &str, look: fn(&str, &mut dyn Session)) {
    let Ok(all) = std::env::var(variable) else { return };
    let dir = std::env::temp_dir().join(format!("wb-views-{}-{variable}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for one in all.split_whitespace() {
        let mut p = one.split('|');
        let mut next = || p.next().unwrap_or_default().to_string();
        let (jar, url, user, password) = (next(), next(), next(), next());
        let url = url.replace("{tmp}", dir.to_str().unwrap());
        let library = Library::open(&dir).unwrap();
        let id = library.add(&[PathBuf::from(jar)], None).unwrap().id;
        let mut s = Jdbc::connect(&library, &id, &url, &user, &password).unwrap();
        look(&url, &mut s);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn known() {
    others("WORKBENCH_TEST_DESIGN", |url, s| {
        plain(url, s);
        if url.contains("postgresql") {
            two_schemas(s);
        }
    });
}

#[test]
fn unknown() {
    others("WORKBENCH_TEST_UNKNOWN", plain);
}
