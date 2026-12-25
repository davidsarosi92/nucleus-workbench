// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! Tables filled with rows made up, by their own rules, in each database.
//! `WORKBENCH_TEST_DESIGN` as in `design.rs`; nucleus is here anyway.

use std::path::PathBuf;
use std::sync::atomic::Ordering::Relaxed;

use arrow_array::RecordBatch;
use arrow_schema::SchemaRef;
use wb_core::design::Kind;
use wb_core::driver::*;
use wb_core::jdbc::Jdbc;
use wb_core::library::Library;
use wb_core::nucleus::Nucleus;
use wb_core::seed::*;
use wb_core::sort::Progress;
use wb_core::store::ColumnInfo;

#[test]
fn everywhere() {
    let all = std::env::var("WORKBENCH_TEST_DESIGN").unwrap_or_default();
    std::thread::scope(|s| {
        s.spawn(|| works(&mut Nucleus::shared(":memory:seed", "cache=16MB", None).unwrap()));
        for (i, one) in all.split_whitespace().enumerate() {
            let p: Vec<String> = one.split('|').map(Into::into).collect();
            s.spawn(move || {
                let data = std::env::temp_dir().join(format!("wb-seed-{}-{i}", std::process::id()));
                let library = Library::open(&data).unwrap();
                let id = library.add(&[PathBuf::from(&p[0])], None).unwrap().id;
                works(&mut Jdbc::connect(&library, &id, &p[1], &p[2], &p[3]).unwrap());
            });
        }
    });
}

struct One(Option<String>);

impl Sink for One {
    fn columns(&mut self, _: SchemaRef, _: Vec<ColumnInfo>) -> Result<(), Failure> {
        Ok(())
    }
    fn batch(&mut self, b: RecordBatch) -> Result<Flow, Failure> {
        let mut t = String::new();
        wb_core::format::cell(&mut t, b.column(0), 0, 1000);
        self.0 = Some(t);
        Ok(Flow::More)
    }
}

fn one(s: &mut dyn Session, sql: &str) -> i64 {
    let mut o = One(None);
    s.run(sql, &mut o).unwrap_or_else(|e| panic!("{sql}: {e:?}"));
    o.0.unwrap().split('.').next().unwrap().parse().unwrap()
}

fn works(s: &mut dyn Session) {
    let kind = s.caps().design.expect("it has a designer").kind;
    let run = |s: &mut dyn Session, sql: &str| {
        s.run(sql, &mut One(None)).unwrap_or_else(|e| panic!("{kind:?}: {sql}: {e:?}"));
    };
    let gone = ["wbs_lines", "wbs_orders", "wbs_items", "wbs_people"];
    for t in gone {
        let _ = s.run(&format!("DROP TABLE {t}"), &mut One(None));
    }
    let (text, id, day) = match kind {
        Kind::Sqlserver => ("nvarchar(40)", "int IDENTITY PRIMARY KEY", "datetime2"),
        Kind::Oracle => ("varchar2(40)", "number(9) GENERATED ALWAYS AS IDENTITY PRIMARY KEY", "timestamp"),
        Kind::Mysql | Kind::Mariadb => ("varchar(40)", "int AUTO_INCREMENT PRIMARY KEY", "datetime"),
        _ => ("varchar(40)", "int GENERATED ALWAYS AS IDENTITY PRIMARY KEY", "timestamp"),
    };
    let int = if kind == Kind::Oracle { "number(9)" } else { "int" };
    // MySQL passes over a REFERENCES beside its column: they stand apart.
    // One that counts by itself, one unique, and one that refers to its own.
    run(
        s,
        &format!(
            "CREATE TABLE wbs_people (id {id}, name {text} NOT NULL, email {text} NOT NULL UNIQUE, city {text}, boss_id {int}, FOREIGN KEY (boss_id) REFERENCES wbs_people (id))"
        ),
    );
    run(
        s,
        &format!(
            "CREATE TABLE wbs_items (id {int} PRIMARY KEY, title {text} NOT NULL, price numeric(6,2) NOT NULL CHECK (price > 0), kind {text} NOT NULL CHECK (kind IN ('book', 'toy')))"
        ),
    );
    run(
        s,
        &format!(
            "CREATE TABLE wbs_orders (id {int} PRIMARY KEY, person_id {int} NOT NULL, ordered_at {day} NOT NULL, note {text}, FOREIGN KEY (person_id) REFERENCES wbs_people (id))"
        ),
    );
    run(
        s,
        &format!(
            "CREATE TABLE wbs_lines (order_id {int} NOT NULL, item_id {int} NOT NULL, quantity {int} NOT NULL CHECK (quantity BETWEEN 1 AND 9), PRIMARY KEY (order_id, item_id), FOREIGN KEY (order_id) REFERENCES wbs_orders (id), FOREIGN KEY (item_id) REFERENCES wbs_items (id))"
        ),
    );
    run(s, "INSERT INTO wbs_items (id, title, price, kind) VALUES (7, 'there before', 1.5, 'toy')");
    let f = |n: &str| if kind == Kind::Oracle { n.to_uppercase() } else { n.to_string() };
    let w = |t: &str, rows| Want { table: f(t), rows };

    let p = Progress::default();
    // In any order: those referred to are filled first.
    let wants = [w("wbs_lines", 450), w("wbs_orders", 300), w("wbs_people", 250), w("wbs_items", 20)];
    let got = fill(s, kind, &wants, 42, today(), &p).unwrap_or_else(|e| panic!("{kind:?}: {e:?}"));
    assert!(got.notes.is_empty(), "{kind:?}: {got:?}");
    assert_eq!(p.done.load(Relaxed), 1020);
    assert_eq!(s.txn(), Txn::Idle, "{kind:?}");
    for (sql, n) in [
        ("SELECT count(*) FROM wbs_people", 250),
        ("SELECT count(DISTINCT email) FROM wbs_people", 250),
        ("SELECT count(*) FROM wbs_items", 21),
        ("SELECT max(id) FROM wbs_items", 27),
        ("SELECT count(*) FROM wbs_lines", 450),
        ("SELECT count(*) FROM wbs_lines WHERE quantity NOT BETWEEN 1 AND 9", 0),
    ] {
        assert_eq!(one(s, sql), n, "{kind:?}: {sql}");
    }
    assert!(one(s, "SELECT count(*) FROM wbs_people WHERE boss_id IS NOT NULL") > 50, "{kind:?}");
    assert!(one(s, "SELECT count(DISTINCT kind) FROM wbs_items") == 2);

    // Fewer that differ than are wanted: said, not an error.
    run(s, "DELETE FROM wbs_lines");
    run(s, "DELETE FROM wbs_orders WHERE id > 3");
    run(s, "DELETE FROM wbs_items WHERE id > 9");
    let got = fill(s, kind, &[w("wbs_lines", 100)], 1, today(), &p).unwrap();
    assert_eq!((got.tables[0].1, got.notes.len()), (9, 1), "{kind:?}: {got:?}");

    // Stopped, or against a rule not read here: as it was.
    if kind != Kind::Oracle {
        p.stop.store(true, Relaxed);
        assert!(fill(s, kind, &[w("wbs_people", 500)], 2, today(), &p).is_err());
        assert_eq!(one(s, "SELECT count(*) FROM wbs_people"), 250, "{kind:?}");
        assert_eq!(s.txn(), Txn::Idle, "{kind:?}");
    }
    for t in gone {
        run(s, &format!("DROP TABLE {t}"));
    }
}
