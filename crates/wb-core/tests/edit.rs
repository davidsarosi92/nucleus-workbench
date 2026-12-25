// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! Rows changed from a result: on nucleus, and on the databases of
//! `WORKBENCH_TEST_DESIGN` (see `design.rs`) and `WORKBENCH_TEST_UNKNOWN`.

use std::path::PathBuf;
use std::sync::Arc;

use arrow_array::RecordBatch;
use arrow_schema::SchemaRef;
use wb_core::design::Kind;
use wb_core::driver::*;
use wb_core::edit::{Change, apply, related, source, statements};
use wb_core::guard;
use wb_core::jdbc::Jdbc;
use wb_core::library::Library;
use wb_core::nucleus::Nucleus;
use wb_core::store::{ColumnInfo, ResultSet};

#[derive(Default)]
struct Kept(Option<Arc<ResultSet>>);

impl Sink for Kept {
    fn columns(&mut self, s: SchemaRef, c: Vec<ColumnInfo>) -> Result<(), Failure> {
        let path = std::env::temp_dir().join(format!("wb-edit-{}", std::process::id()));
        self.0 = Some(ResultSet::new(s, c, 1 << 20, path));
        Ok(())
    }
    fn batch(&mut self, b: RecordBatch) -> Result<Flow, Failure> {
        self.0.as_ref().unwrap().push(b).unwrap();
        Ok(Flow::More)
    }
}

fn read(s: &mut dyn Session, sql: &str) -> Arc<ResultSet> {
    let mut k = Kept::default();
    s.run(sql, &mut k).unwrap_or_else(|e| panic!("{sql}: {}", e.message));
    k.0.expect("rows")
}

fn run(s: &mut dyn Session, sql: &str) -> Result<u64, String> {
    s.run(sql, &mut Kept::default()).map(|d| d.count).map_err(|e| e.message)
}

fn cells(set: &ResultSet) -> Vec<Vec<Option<String>>> {
    (0..set.usage().rows)
        .map(|r| (0..set.columns.len()).map(|c| set.value(r, c).unwrap()).collect())
        .collect()
}

fn some(s: &str) -> Option<String> {
    Some(s.into())
}

/// From a row to the one it refers to, and back to those that refer to it.
fn followed(s: &mut dyn Session, kind: Option<Kind>) {
    for t in ["wb_leaf", "wb_root"] {
        let _ = run(s, &format!("DROP TABLE {t}"));
    }
    run(s, "CREATE TABLE wb_root (a INTEGER NOT NULL, b VARCHAR(20) NOT NULL, PRIMARY KEY (a, b))").unwrap();
    run(
        s,
        "CREATE TABLE wb_leaf (id INTEGER NOT NULL, x INTEGER, y VARCHAR(20), PRIMARY KEY (id), \
         CONSTRAINT wb_leaf_root FOREIGN KEY (x, y) REFERENCES wb_root (a, b))",
    )
    .unwrap();
    run(s, "INSERT INTO wb_root (a, b) VALUES (1, 'it''s')").unwrap();
    for r in ["(1, 1, 'it''s')", "(2, 1, 'it''s')", "(3, NULL, NULL)"] {
        run(s, &format!("INSERT INTO wb_leaf (id, x, y) VALUES {r}")).unwrap();
    }
    let (caps, catalog, db) = (s.caps(), s.catalog().unwrap(), kind.unwrap_or(Kind::Postgres));
    let mut go = |sql: &str, row, column| -> Vec<(String, usize)> {
        let set = read(s, sql);
        let all = related(db, &caps.syntax, &catalog, sql, &set, (row, column)).unwrap();
        all.into_iter().map(|r| (r.label.to_lowercase(), cells(&read(s, &r.sql)).len())).collect()
    };
    let leaf = "SELECT y, x, id FROM wb_leaf ORDER BY id";
    assert_eq!(go(leaf, 0, 1), [("its row in wb_root".to_string(), 1)], "{kind:?}");
    assert_eq!(go(leaf, 0, 0), [("its row in wb_root".to_string(), 1)], "{kind:?}");
    assert_eq!(go(leaf, 0, 2), [], "{kind:?}: nothing refers to it");
    assert_eq!(go(leaf, 2, 1), [], "{kind:?}: NULL refers to nothing");
    assert_eq!(go("SELECT x FROM wb_leaf", 0, 0), [], "{kind:?}: half of what it refers by");
    assert_eq!(go("SELECT * FROM wb_root", 0, 0), [("rows of wb_leaf by x, y".to_string(), 2)], "{kind:?}");
    run(s, "DROP TABLE wb_leaf").unwrap();
    run(s, "DROP TABLE wb_root").unwrap();
}

fn changed(s: &mut dyn Session, kind: Option<Kind>, create: &str) {
    if kind.is_some() {
        followed(s, kind);
    }
    let name = "wb_edited";
    let _ = run(s, &format!("DROP TABLE {name}"));
    run(s, create).unwrap();
    for (id, a) in [(1, "'one'"), (2, "'it''s'"), (3, "NULL")] {
        run(s, &format!("INSERT INTO {name} (id, a, n) VALUES ({id}, {a}, {id}.5)")).unwrap();
    }
    let sql = format!("SELECT id, a, n, n * 2 AS twice FROM {name} ORDER BY id");
    let (caps, catalog) = (s.caps(), s.catalog().unwrap());
    let set = read(s, &sql);
    let of = source(&sql, &caps.syntax, &catalog, &set.columns).unwrap();
    assert!(of.columns[3].is_none(), "computed");
    let db = kind.unwrap_or(Kind::Postgres);
    let make = |all: &[Change]| statements(db, &caps.syntax, &of, &set, all);
    let up = |row, values| Change::Update { row, values };

    let all = make(&[
        up(0, vec![(1, some("é \\ 'x'")), (2, some("-7.25"))]),
        up(2, vec![(1, some("was null"))]),
        Change::Delete { row: 1 },
        Change::Insert { values: vec![(0, some("9")), (1, None)] },
    ])
    .unwrap();
    apply(kind, false, &all, &mut |q| run(s, q)).unwrap_or_else(|e| panic!("{e}\n{all:#?}"));
    let now = cells(&read(s, &format!("SELECT id, a, n FROM {name} ORDER BY id")));
    let n: Vec<f64> = now.iter().filter_map(|r| r[2].as_ref()?.parse().ok()).collect();
    assert_eq!(n, [-7.25, 3.5]);
    assert_eq!(
        now.iter().map(|r| (r[0].clone().unwrap(), r[1].clone())).collect::<Vec<_>>(),
        [("1".into(), some("é \\ 'x'")), ("3".into(), some("was null")), ("9".into(), None)]
    );

    // Changed by someone since it was read, after another that would do.
    let late = make(&[up(2, vec![(2, some("1"))]), up(0, vec![(1, some("mine"))])]).unwrap();
    let e = apply(kind, false, &late, &mut |q| run(s, q)).unwrap_err();
    assert!(e.contains("since it was read") && e.contains("Nothing was changed"), "{e}");
    let after = cells(&read(s, &format!("SELECT id, a, n FROM {name} ORDER BY id")));
    assert_eq!(after, now, "all of it or none");

    // Within the user's own transaction, which goes on.
    if kind.is_some_and(|k| k != Kind::Sqlserver) {
        run(s, "BEGIN").unwrap();
        let one = make(&[up(2, vec![(2, some("2"))])]).unwrap();
        assert!(apply(kind, true, &late, &mut |q| run(s, q)).is_err());
        apply(kind, true, &one, &mut |q| run(s, q)).unwrap();
        run(s, "ROLLBACK").unwrap();
        assert_eq!(cells(&read(s, &format!("SELECT id, a, n FROM {name} ORDER BY id"))), now);
    }
    assert!(make(&[up(0, vec![(3, some("1"))])]).unwrap_err().contains("computed"));
    assert!(make(&[up(0, vec![(2, some("x"))])]).unwrap_err().contains("not a number"));
    run(s, &format!("DROP TABLE {name}")).unwrap();
}

#[test]
fn nucleus() {
    let mut s = Nucleus::local(":memory:", "cache=16MB").unwrap();
    changed(
        &mut s,
        Some(Kind::Nucleus),
        "CREATE TABLE wb_edited (id int PRIMARY KEY, a text, n numeric(10,2))",
    );
}

#[test]
fn others() {
    for (all, known) in [("WORKBENCH_TEST_DESIGN", true), ("WORKBENCH_TEST_UNKNOWN", false)] {
        let dir = std::env::temp_dir().join(format!("wb-edit-{known}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for one in std::env::var(all).unwrap_or_default().split_whitespace() {
            let p: Vec<&str> = one.split('|').collect();
            let library = Library::open(&dir.join("lib")).unwrap();
            let driver = library.add(&[PathBuf::from(p[0])], None).unwrap();
            let url = p[1].replace("{tmp}", dir.to_str().unwrap());
            let (user, password) = (p.get(2).unwrap_or(&""), p.get(3).unwrap_or(&""));
            let open = || Jdbc::connect(&library, &driver.id, &url, user, password).unwrap();
            let mut s = open();
            let kind = s.caps().design.map(|d| d.kind);
            eprintln!("{url}: {kind:?}");
            let text = if kind == Some(Kind::Oracle) { "varchar2(50)" } else { "varchar(50)" };
            let create = format!("CREATE TABLE wb_edited (id int PRIMARY KEY, a {text}, n decimal(10,2))");
            changed(&mut s, kind, &create);
            if matches!(kind, Some(Kind::Postgres | Kind::Mysql | Kind::Mariadb)) {
                let mut r = open();
                guard::protect(&mut r).unwrap();
                let e = run(&mut r, "CREATE TABLE wb_not (id int)").unwrap_err();
                assert!(e.to_lowercase().contains("read") && e.to_lowercase().contains("only"), "{e}");
            }
        }
        let _ = std::fs::remove_dir_all(dir);
    }
}

/// The engine itself refuses to write where a connection is only to read,
/// also what is made in a transaction of its own; and reads as before.
#[test]
fn nucleus_only_reads() {
    let open = || Nucleus::shared(":memory:only-reads", "cache=16MB", None).unwrap();
    let mut s = open();
    run(&mut s, "CREATE TABLE t (id int PRIMARY KEY)").unwrap();
    let mut r = open();
    guard::protect(&mut r).unwrap();
    for sql in [
        "INSERT INTO t VALUES (1)",
        "CREATE TABLE wb_not (id int)",
        "DROP TABLE t",
        "CREATE BRANCH not_this",
        "CREATE INDEX CONCURRENTLY t_i ON t (id)",
    ] {
        let e = run(&mut r, sql).unwrap_err().to_lowercase();
        assert!(e.contains("read") && e.contains("only"), "{sql}: {e}");
    }
    run(&mut r, "SELECT * FROM t").unwrap();
    assert!(r.catalog().unwrap().tables.iter().any(|t| t.name == "t"));
    run(&mut s, "INSERT INTO t VALUES (1)").unwrap();
}
