// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! Queries put together by hand run on each database, with the same answers.
//! `WORKBENCH_TEST_DESIGN` as in `design.rs`; nucleus is here anyway.

use std::path::PathBuf;

use arrow_array::Array;
use serde_json::{Value, json};
use wb_core::building::{Query, joins, text};
use wb_core::design::Kind;
use wb_core::driver::*;
use wb_core::jdbc::Jdbc;
use wb_core::library::Library;
use wb_core::nucleus::Nucleus;
use wb_core::store::ColumnInfo;

/// Cells as texts, numbers without what is after their point if it is zeros.
#[derive(Default)]
struct Rows(Vec<String>);
impl Sink for Rows {
    fn columns(&mut self, _: arrow_schema::SchemaRef, _: Vec<ColumnInfo>) -> Result<(), Failure> {
        Ok(())
    }
    fn batch(&mut self, b: arrow_array::RecordBatch) -> Result<Flow, Failure> {
        for r in 0..b.num_rows() {
            let one = b.columns().iter().map(|a| {
                if a.is_null(r) {
                    return "-".into();
                }
                let mut v = String::new();
                wb_core::format::cell(&mut v, a, r, usize::MAX);
                match v.parse::<f64>() {
                    Ok(n) => n.to_string(),
                    Err(_) => v,
                }
            });
            self.0.push(one.collect::<Vec<_>>().join("|"));
        }
        Ok(Flow::More)
    }
}

fn run(s: &mut dyn Session, sql: &str) -> Vec<String> {
    let mut rows = Rows::default();
    s.run(sql, &mut rows).unwrap_or_else(|e| panic!("{sql}: {e:?}"));
    rows.0
}

#[test]
fn everywhere() {
    let all = std::env::var("WORKBENCH_TEST_DESIGN").unwrap_or_default();
    std::thread::scope(|s| {
        s.spawn(|| works(&mut Nucleus::shared(":memory:building", "cache=16MB", None).unwrap()));
        for (i, one) in all.split_whitespace().enumerate() {
            let p: Vec<String> = one.split('|').map(Into::into).collect();
            s.spawn(move || {
                let data = std::env::temp_dir().join(format!("wb-building-{}-{i}", std::process::id()));
                let library = Library::open(&data).unwrap();
                let id = library.add(&[PathBuf::from(&p[0])], None).unwrap().id;
                works(&mut Jdbc::connect(&library, &id, &p[1], &p[2], &p[3]).unwrap());
                let _ = std::fs::remove_dir_all(&data);
            });
        }
    });
}

fn works(s: &mut dyn Session) {
    let caps = s.caps();
    let kind = caps.design.expect("it has a designer").kind;
    let ty = if kind == Kind::Oracle { "varchar2(40)" } else { "varchar(40)" };
    for t in ["wbq_o", "wbq_c"] {
        let _ = s.run(&format!("DROP TABLE {t}"), &mut Rows::default());
    }
    run(s, &format!("CREATE TABLE wbq_c (id int PRIMARY KEY, name {ty})"));
    run(
        s,
        "CREATE TABLE wbq_o (id int PRIMARY KEY, customer int, price numeric(8,2), d date, \
         FOREIGN KEY (customer) REFERENCES wbq_c (id))",
    );
    for (i, n) in ["Anna 50%", "Bea", "O''Cili"].iter().enumerate() {
        run(s, &format!("INSERT INTO wbq_c VALUES ({}, '{n}')", i + 1));
    }
    let day =
        |d: &str| if matches!(kind, Kind::Sqlserver) { format!("'{d}'") } else { format!("DATE '{d}'") };
    for (i, c, p, d) in [(1, 1, 10, "2026-01-01"), (2, 1, 20, "2026-02-01"), (3, 2, 5, "2026-03-01")] {
        run(s, &format!("INSERT INTO wbq_o VALUES ({i}, {c}, {p}, {})", day(d)));
    }
    let catalog = s.catalog().unwrap();
    let up = |n: &str| if kind == Kind::Oracle { n.to_uppercase() } else { n.to_string() };
    let tables = json!([{"table": up("wbq_c")}, {"table": up("wbq_o")}]);
    let mut join = json!(joins(&serde_json::from_value::<Vec<_>>(tables.clone()).unwrap(), 1, &catalog));
    assert_eq!(join.as_array().unwrap().len(), 1, "{kind:?}: {:?}", catalog.foreign_keys);
    // A key is said from the table that has it: all of those referred to.
    join[0]["keep"] = "right".into();
    let mut ask = |q: Value| {
        let q: Query = serde_json::from_value(q).unwrap();
        let sql = text(&q, Some(kind), &caps.syntax, &catalog).unwrap_or_else(|e| panic!("{kind:?}: {e}"));
        let rows = run(s, &sql);
        (rows, format!("{kind:?}: {sql}"))
    };
    let (id, name, price, d) = (up("id"), up("name"), up("price"), up("d"));

    let (r, told) = ask(json!({"tables": tables, "joins": join, "fields": [
        {"table": 0, "column": name}, {"table": 1, "column": id, "made": "count"},
        {"table": 1, "column": price, "made": "sum"}, {"table": 0, "column": id, "hidden": true, "sort": "down"}]}));
    assert_eq!(r, ["O'Cili|0|-", "Bea|1|5", "Anna 50%|2|30"], "{told}");

    let (r, told) = ask(json!({"tables": tables, "joins": join, "most": 1, "fields": [
        {"table": 0, "column": name}, {"table": 1, "made": "count", "sort": "down"}],
        "conditions": [{"table": 1, "made": "count", "is": "at_least", "value": "1"}]}));
    assert_eq!(r, ["Anna 50%|2"], "{told}");

    let of = |is: &str, column: &str, value: &str, to: &str, table: usize| {
        json!({"tables": tables, "joins": join,
        "fields": [{"table": 0, "column": id, "sort": "up"}, {"table": 1, "column": id, "sort": "up"}],
        "conditions": [{"table": table, "column": column, "is": is, "value": value, "to": to}]})
    };
    for (q, wanted) in [
        (of("has", &name, "0%", "", 0), vec!["1|1", "1|2"]),
        (of("starts", &name, "O'", "", 0), vec!["3|-"]),
        (of("ends", &name, "ea", "", 0), vec!["2|3"]),
        (of("one_of", &id, "2, 3", "", 0), vec!["2|3", "3|-"]),
        (of("between", &d, "2026-01-15", "2026-03-01", 1), vec!["1|2", "2|3"]),
        (of("empty", &price, "", "", 1), vec!["3|-"]),
        (of("not", &price, "10", "", 1), vec!["1|2", "2|3"]),
        (of("has", &price, "2", "", 1), vec!["1|2"]),
    ] {
        let (r, told) = ask(q);
        assert_eq!(r, wanted, "{told}");
    }
    let (r, told) = ask(json!({"tables": [{"table": up("wbq_o")}], "distinct": true, "most": 5,
        "fields": [{"table": 0, "column": up("customer"), "name": "Who is it", "sort": "up"}]}));
    assert_eq!(r, ["1", "2"], "{told}");
    for t in ["wbq_o", "wbq_c"] {
        run(s, &format!("DROP TABLE {t}"));
    }
}
