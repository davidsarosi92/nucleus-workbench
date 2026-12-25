// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! What is wrong with a table's rows is found in each database.
//! `WORKBENCH_TEST_DESIGN` as in `design.rs`; nucleus is here anyway.

use std::path::PathBuf;

use arrow_array::RecordBatch;
use arrow_schema::SchemaRef;
use wb_core::design::Kind;
use wb_core::driver::*;
use wb_core::jdbc::Jdbc;
use wb_core::library::Library;
use wb_core::nucleus::Nucleus;
use wb_core::quality::{Oddity, look};
use wb_core::sort::Progress;
use wb_core::store::ColumnInfo;

#[test]
fn everywhere() {
    let all = std::env::var("WORKBENCH_TEST_DESIGN").unwrap_or_default();
    std::thread::scope(|s| {
        s.spawn(|| works(&mut Nucleus::shared(":memory:quality", "cache=16MB", None).unwrap()));
        for (i, one) in all.split_whitespace().enumerate() {
            let p: Vec<String> = one.split('|').map(Into::into).collect();
            s.spawn(move || {
                let data = std::env::temp_dir().join(format!("wb-quality-{}-{i}", std::process::id()));
                let library = Library::open(&data).unwrap();
                let id = library.add(&[PathBuf::from(&p[0])], None).unwrap().id;
                works(&mut Jdbc::connect(&library, &id, &p[1], &p[2], &p[3]).unwrap());
            });
        }
    });
}

#[derive(Default)]
struct Rows(u64);

impl Sink for Rows {
    fn columns(&mut self, _: SchemaRef, _: Vec<ColumnInfo>) -> Result<(), Failure> {
        Ok(())
    }
    fn batch(&mut self, b: RecordBatch) -> Result<Flow, Failure> {
        self.0 += b.num_rows() as u64;
        Ok(Flow::More)
    }
}

fn works(s: &mut dyn Session) {
    let kind = s.caps().design.expect("it has a designer").kind;
    let run = |s: &mut dyn Session, sql: &str| {
        let mut r = Rows::default();
        s.run(sql, &mut r).unwrap_or_else(|e| panic!("{kind:?}: {sql}: {e:?}"));
        r.0
    };
    let f = |n: &str| if kind == Kind::Oracle { n.to_uppercase() } else { n.to_string() };
    let _ = s.run("DROP TABLE wbq_people", &mut Rows::default());
    let (int, text, day) = match kind {
        Kind::Sqlserver => ("int", "nvarchar(40)", "date"),
        Kind::Oracle => ("number(9)", "varchar2(40)", "date"),
        _ => ("int", "varchar(40)", "date"),
    };
    run(
        s,
        &format!(
            "CREATE TABLE wbq_people (id {int} PRIMARY KEY, email {text}, city {text}, age {int}, land {text}, \
             born {day}, note {text})"
        ),
    );
    let date = |d: &str| if kind == Kind::Sqlserver { format!("'{d}'") } else { format!("DATE '{d}'") };
    for i in 1..=100 {
        let email = if i == 100 { 1 } else { i };
        let city = ["'Pécs'", "'pécs '", "'Győr'"][usize::from(i == 7) + 2 * usize::from(i % 2 == 0)];
        let age = if i == 50 { 9000 } else { 20 + i % 40 };
        let born = date(if i == 3 { "1009-05-01" } else { "1990-05-01" });
        let note = if i <= 4 {
            "NULL"
        } else if i == 9 {
            "'  '"
        } else {
            "'fine'"
        };
        run(
            s,
            &format!(
                "INSERT INTO wbq_people VALUES ({i}, 'p{email}@example.com', {city}, {age}, 'HU', {born}, {note})"
            ),
        );
    }
    let q = look(s, Some(kind), "", &f("wbq_people"), 20_800, &Progress::default())
        .unwrap_or_else(|e| panic!("{kind:?}: {e:?}"));
    assert_eq!((q.rows, q.columns), (100, 7), "{kind:?}");
    assert!(q.notes.is_empty(), "{kind:?}: {:?}", q.notes);
    let got: Vec<(String, Oddity, u64)> =
        q.findings.iter().map(|x| (x.column.to_lowercase(), x.what, x.count)).collect();
    let mut want = vec![
        ("email".to_string(), Oddity::Repeated, 2),
        ("city".to_string(), Oddity::Spelled, 1),
        ("age".to_string(), Oddity::Far, 1),
        ("land".to_string(), Oddity::Same, 100),
        ("born".to_string(), Oddity::Day, 1),
        ("note".to_string(), Oddity::Missing, 4),
        ("note".to_string(), Oddity::Blank, 1),
    ];
    // Oracle's trimmed text is NULL, which equals nothing.
    want.retain(|w| kind != Kind::Oracle || w.1 != Oddity::Blank);
    assert_eq!(got, want, "{kind:?}: {:#?}", q.findings);
    // Each is shown by its query.
    for x in &q.findings {
        let n = run(s, &x.sql);
        if x.what == Oddity::Spelled {
            assert!(n >= 2, "{kind:?}: {}", x.sql)
        } else {
            assert_eq!(n, x.count, "{kind:?}: {}", x.sql)
        }
    }
    run(s, "DELETE FROM wbq_people");
    assert!(
        look(s, Some(kind), "", &f("wbq_people"), 20_800, &Progress::default()).unwrap().findings.is_empty()
    );
    run(s, "DROP TABLE wbq_people");
}
