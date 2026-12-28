// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! The rows of a nucleus table compared with those of each database, made
//! alike, and compared again. `WORKBENCH_TEST_DESIGN` as in `design.rs`.

use std::path::PathBuf;

use wb_core::design::Kind;
use wb_core::driver::*;
use wb_core::jdbc::Jdbc;
use wb_core::library::Library;
use wb_core::migrate::{Plan, State as Copied, migrate};
use wb_core::nucleus::Nucleus;
use wb_core::rows::{Ask, Of, Rows, State, apply, compare};
use wb_core::sort::Progress;
use wb_core::store::ColumnInfo;

struct Nowhere;
impl Sink for Nowhere {
    fn columns(&mut self, _: arrow_schema::SchemaRef, _: Vec<ColumnInfo>) -> Result<(), Failure> {
        Ok(())
    }
    fn batch(&mut self, _: arrow_array::RecordBatch) -> Result<Flow, Failure> {
        Ok(Flow::More)
    }
}

const ROWS: u64 = 20_000;

fn run(s: &mut dyn Session, sql: &str) {
    s.run(sql, &mut Nowhere).unwrap_or_else(|e| panic!("{sql}: {e:?}"));
}

fn here(name: &str) -> Nucleus {
    let mut n = Nucleus::shared(&format!(":memory:{name}"), "cache=16MB", None).unwrap();
    run(
        &mut n,
        "CREATE TABLE wbr_t (a int, b int, name text, n numeric(12,3), f double precision, ok boolean, \
         at timestamp, d date, raw bytea, u uuid, doc json, PRIMARY KEY (a, b))",
    );
    run(
        &mut n,
        &format!(
            "INSERT INTO wbr_t SELECT i, i % 3, 'Ő''s \\ ' || i::text, i * 1.250, i / 7.0, i % 2 = 0, \
             TIMESTAMP '2026-01-02 03:04:05.25' + i * interval '1 second', DATE '2024-02-29', '\\x00ff', \
             'a0eebc99-9c0b-4ef8-bb6d-6bb9bd380a11', '{{\"k\": [1]}}' FROM generate_series(1, {ROWS}) AS g(i)"
        ),
    );
    n
}

#[test]
fn made_alike_everywhere() {
    let all = std::env::var("WORKBENCH_TEST_DESIGN").unwrap_or_default();
    std::thread::scope(|s| {
        s.spawn(|| {
            works(&mut here("rows_a"), &mut Nucleus::shared(":memory:rows_b", "cache=16MB", None).unwrap())
        });
        for (i, one) in all.split_whitespace().enumerate() {
            let p: Vec<String> = one.split('|').map(Into::into).collect();
            s.spawn(move || {
                let data = std::env::temp_dir().join(format!("wb-rows-{}-{i}", std::process::id()));
                let library = Library::open(&data).unwrap();
                let id = library.add(&[PathBuf::from(&p[0])], None).unwrap().id;
                let mut to = Jdbc::connect(&library, &id, &p[1], &p[2], &p[3]).unwrap();
                works(&mut here(&format!("rows_{i}")), &mut to);
                drop(to);
                let _ = std::fs::remove_dir_all(&data);
            });
        }
    });
}

fn works(from: &mut dyn Session, to: &mut dyn Session) {
    let kind = to.caps().design.expect("it has a designer").kind;
    let _ = to.run("DROP TABLE wbr_t", &mut Nowhere);
    let plan = Plan { tables: vec![(String::new(), "wbr_t".into())], append: false };
    let r = migrate(from, to, &plan, &Default::default()).unwrap();
    assert_eq!(r[0].state, Copied::Copied, "{kind:?}: {r:?}");
    let table = if kind == Kind::Oracle { "WBR_T" } else { "wbr_t" };
    let of = |t: &str| Of { schema: String::new(), table: t.into() };
    let ask = Ask { from: of("wbr_t"), to: of(table), ..Ask::default() };
    let look = |from: &mut dyn Session, to: &mut dyn Session, ask: &Ask| -> Rows {
        compare(from, to, ask, &std::env::temp_dir(), &Progress::default())
            .unwrap_or_else(|e| panic!("{kind:?}: {e:?}"))
    };
    let r = look(from, to, &ask);
    assert_eq!((r.same, r.new, r.gone, r.changed), (ROWS, 0, 0, 0), "{kind:?}: {:#?}", r.rows.first());
    assert!(r.rows.is_empty() && r.notes.is_empty(), "{kind:?}: {:?}", r.notes);

    run(to, "DELETE FROM wbr_t WHERE a <= 20");
    run(to, "UPDATE wbr_t SET name = 'x', n = NULL WHERE a > 100 AND a <= 105");
    run(to, "UPDATE wbr_t SET a = -a WHERE a > 200 AND a <= 203");
    run(
        from,
        "UPDATE wbr_t SET ok = NULL, raw = NULL, doc = '[2]', at = NULL, d = NULL, u = NULL, f = NULL WHERE a = 300",
    );
    let r = look(from, to, &ask);
    assert_eq!((r.same, r.new, r.gone, r.changed), (ROWS - 29, 23, 3, 6), "{kind:?}");
    assert_eq!(r.rows.len(), 32);
    let one = r.rows.iter().find(|r| r.state == State::Changed && r.differ.len() == 2).unwrap();
    assert_eq!(one.differ.iter().map(|&i| r.columns[i].to_lowercase()).collect::<Vec<_>>(), ["name", "n"]);

    // One that has changed since: nothing is done.
    let all: Vec<String> = r.rows.iter().map(|r| r.sql.clone()).collect();
    assert!(all.iter().all(|s| !s.is_empty()), "{kind:?}: {:?}", r.notes);
    run(to, "UPDATE wbr_t SET name = 'y' WHERE a = 101");
    let e = apply(to, &all, &Progress::default()).unwrap_err();
    assert!(e.contains("since it was read") && e.contains("Nothing was changed"), "{kind:?}: {e}");
    assert_eq!(look(from, to, &ask).new, 23, "{kind:?}");

    let r = look(from, to, &ask);
    let all: Vec<String> = r.rows.iter().map(|r| r.sql.clone()).collect();
    apply(to, &all, &Progress::default()).unwrap_or_else(|e| panic!("{kind:?}: {e}"));
    let r = look(from, to, &ask);
    assert_eq!((r.same, r.new, r.gone, r.changed), (ROWS, 0, 0, 0), "{kind:?}: {:#?}", r.rows.first());

    // A column that may differ, and a key that is none.
    run(from, "UPDATE wbr_t SET name = 'z' WHERE a = 1");
    let f = |n: &str| if kind == Kind::Oracle { n.to_uppercase() } else { n.to_string() };
    let but = Ask { leave: vec![f("name")], ..ask.clone() };
    assert_eq!(look(from, to, &but).changed, 0, "{kind:?}");
    let bad = Ask { key: vec![f("b")], ..ask.clone() };
    let e = compare(from, to, &bad, &std::env::temp_dir(), &Progress::default()).unwrap_err();
    assert!(e.message.contains("same key"), "{kind:?}: {e:?}");
    run(to, "DROP TABLE wbr_t");
}
