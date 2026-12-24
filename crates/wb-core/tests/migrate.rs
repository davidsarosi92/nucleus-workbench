// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! Tables copied from nucleus into each database and back again, with what
//! stands on their rows. `WORKBENCH_TEST_DESIGN` as in `design.rs`.

use std::path::PathBuf;

use wb_core::design::{self, Kind};
use wb_core::driver::*;
use wb_core::jdbc::Jdbc;
use wb_core::library::Library;
use wb_core::migrate::{Plan, Report, State, migrate};
use wb_core::nucleus::Nucleus;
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

const ROWS: usize = 3000;

fn here() -> Nucleus {
    let mut n = Nucleus::local(":memory:", "cache=16MB").unwrap();
    for sql in [
        "CREATE TABLE mg_who (id int PRIMARY KEY, name text NOT NULL, code text, UNIQUE (code))",
        &format!(
            "INSERT INTO mg_who SELECT i, 'Ő''s \\ \"' || i::text || E'\\n;', CASE WHEN i % 7 = 0 THEN NULL ELSE 'c' || i::text END \
             FROM generate_series(1, {ROWS}) AS g(i)"
        ),
        "CREATE TABLE mg_order (a int, b int, who int REFERENCES mg_who (id) ON DELETE CASCADE, \
         n numeric(10,2) DEFAULT 1.5, kind text DEFAULT 'it''s', made timestamp DEFAULT now(), ok boolean NOT NULL DEFAULT true, \
         at timestamptz, raw bytea, u uuid, d date, f double precision, big bigint, doc json, \
         PRIMARY KEY (a, b), CONSTRAINT mg_n CHECK (n >= 0 AND a <> 13))",
        "CREATE INDEX mg_made ON mg_order (who, made)",
        "INSERT INTO mg_order VALUES \
         (1, 2, 3, 12.30, 'x', '2026-01-02 03:04:05.25', true, '2026-07-02 03:04:05.5+02', '\\x00ff', \
          'a0eebc99-9c0b-4ef8-bb6d-6bb9bd380a11', '2024-02-29', 0.1, 9007199254740993, '{\"k\": [1]}'), \
         (1, 3, NULL, NULL, NULL, NULL, false, NULL, NULL, NULL, NULL, NULL, NULL, NULL)",
    ] {
        n.client().execute(sql, &[]).unwrap_or_else(|e| panic!("{sql}: {e}"));
    }
    n
}

fn plan(s: &mut dyn Session) -> Plan {
    let mut tables: Vec<_> = s
        .catalog()
        .unwrap()
        .tables
        .into_iter()
        .filter(|t| t.schema.is_empty() && t.name.to_lowercase().starts_with("mg_"))
        .map(|t| (t.schema, t.name))
        .collect();
    // The one that refers first: the order must not matter.
    tables.sort();
    assert_eq!(tables.len(), 2);
    Plan { tables, append: false }
}

fn whole(kind: Kind, r: &[Report]) {
    assert!(r.iter().all(|r| r.state == State::Copied), "{kind:?}: {r:#?}");
    assert_eq!(r.iter().map(|r| r.rows).sum::<u64>(), ROWS as u64 + 2);
    let left: Vec<_> = r.iter().flat_map(|r| &r.notes).filter(|n| n.contains("left out")).collect();
    assert!(left.is_empty(), "{kind:?}: {left:#?}");
}

fn clean(to: &mut dyn Session, kind: Kind) {
    let left = design::read(to, kind).unwrap();
    let mut old: Vec<_> = left.iter().filter(|t| t.name.to_lowercase().starts_with("mg_")).collect();
    old.sort_by_key(|t| t.foreign_keys.is_empty());
    for t in old {
        design::apply(to, kind, Some(t), None).unwrap();
    }
}

fn works(to: &mut dyn Session) {
    let kind = to.caps().design.unwrap().kind;
    let p = Progress::default();
    clean(to, kind);

    let mut from = here();
    let mut all = plan(&mut from);
    let start = std::time::Instant::now();
    let r = migrate(&mut from, to, &all, &p).unwrap_or_else(|e| panic!("{kind:?}: {e:?}"));
    eprintln!("{kind:?}: {:?} {:#?}", start.elapsed(), r.iter().flat_map(|r| &r.notes).collect::<Vec<_>>());
    whole(kind, &r);
    assert_eq!(to.txn(), Txn::Idle);

    // All of it is there.
    let made = design::read(to, kind).unwrap();
    let find = |n: &str| made.iter().find(|t| t.name.eq_ignore_ascii_case(n)).unwrap();
    let (who, order) = (find("mg_who"), find("mg_order"));
    assert_eq!(order.key.len(), 2, "{kind:?}");
    assert!(who.indexes.iter().any(|i| i.unique && i.columns.len() == 1), "{kind:?}: {:?}", who.indexes);
    assert!(order.indexes.iter().any(|i| i.columns.len() == 2 && !i.unique), "{kind:?}: {:?}", order.indexes);
    assert_eq!(
        order.checks.iter().filter(|c| c.expression.contains("13")).count(),
        1,
        "{kind:?}: {:?}",
        order.checks
    );
    assert_eq!(order.foreign_keys.len(), 1, "{kind:?}");
    assert_eq!(order.foreign_keys[0].on_delete, "cascade", "{kind:?}");
    let default = |n: &str| &order.columns.iter().find(|c| c.name.eq_ignore_ascii_case(n)).unwrap().default;
    for n in ["n", "kind", "made", "ok"] {
        assert!(!default(n).is_empty(), "{kind:?}: {n} has no default");
    }
    // The defaults do what they did.
    let syntax = to.caps().syntax;
    let name = |n: &str| if kind == Kind::Oracle { n.to_uppercase() } else { n.to_string() };
    let sql = format!(
        "INSERT INTO {} ({}, {}) VALUES (5, 5)",
        syntax.name(&name("mg_order")),
        syntax.name(&name("a")),
        syntax.name(&name("b"))
    );
    to.run(&sql, &mut Nowhere).unwrap_or_else(|e| panic!("{kind:?}: {e:?}"));

    // What is there is left alone, and what does not fit leaves no trace.
    let r = migrate(&mut from, to, &all, &p).unwrap();
    assert!(r.iter().all(|r| r.state == State::Skipped), "{kind:?}: {r:?}");
    all.append = true;
    let r = migrate(&mut from, to, &all, &p).unwrap();
    assert!(r.iter().all(|r| r.state == State::Failed), "{kind:?}: {r:?}");
    assert_eq!(to.txn(), Txn::Idle, "{kind:?}");

    // And back.
    let mut back = Nucleus::local(":memory:", "cache=16MB").unwrap();
    let again = plan(to);
    let r = migrate(to, &mut back, &again, &p).unwrap_or_else(|e| panic!("{kind:?}: {e:?}"));
    eprintln!("{kind:?} back: {:#?}", r.iter().flat_map(|r| &r.notes).collect::<Vec<_>>());
    assert!(r.iter().all(|r| r.state == State::Copied), "{kind:?}: {r:#?}");
    let q = |s: &mut Nucleus, capitals: bool, sql: &str| {
        let sql = if capitals {
            // Oracle's names are in capitals here too.
            let mut out = sql.to_string();
            for n in [
                "mg_who", "mg_order", "id", "name", "code", "a", "b", "who", "n", "kind", "made", "at",
                "raw", "d", "big",
            ] {
                out = out.replace(&format!("[{n}]"), &format!("\"{}\"", n.to_uppercase()));
            }
            out
        } else {
            sql.replace(['[', ']'], "")
        };
        s.client().rows(&sql, &[]).unwrap_or_else(|e| panic!("{kind:?}: {sql}: {e}"))
    };
    for sql in [
        "SELECT count(*), md5(string_agg([id]::text || [name] || coalesce([code], '-'), ',' ORDER BY [id])) FROM [mg_who]",
        "SELECT [a]::int, [b]::int, [who]::int, [n]::numeric(10,2), [kind], [made]::timestamp, [raw], [d]::date, [big]::bigint \
         FROM [mg_order] WHERE [a] = 1 ORDER BY [b]",
        "SELECT CAST([kind] AS text), [n]::numeric(10,2) FROM [mg_order] WHERE [a] = 5",
    ] {
        let mut wanted = here();
        wanted.client().execute("INSERT INTO mg_order (a, b) VALUES (5, 5)", &[]).unwrap();
        assert_eq!(q(&mut back, kind == Kind::Oracle, sql), q(&mut wanted, false, sql), "{kind:?}: {sql}");
    }
    let keys = back.catalog().unwrap().foreign_keys;
    assert_eq!(keys.len(), 1, "{kind:?}");
    clean(to, kind);
}

#[test]
fn into_every_database() {
    let all = std::env::var("WORKBENCH_TEST_DESIGN").unwrap_or_default();
    std::thread::scope(|s| {
        s.spawn(|| works(&mut Nucleus::local(":memory:", "cache=16MB").unwrap()));
        for (i, one) in all.split_whitespace().enumerate() {
            let p: Vec<String> = one.split('|').map(Into::into).collect();
            s.spawn(move || {
                let data = std::env::temp_dir().join(format!("wb-migrate-{}-{i}", std::process::id()));
                let library = Library::open(&data).unwrap();
                let id = library.add(&[PathBuf::from(&p[0])], None).unwrap().id;
                works(&mut Jdbc::connect(&library, &id, &p[1], &p[2], &p[3]).unwrap());
                std::fs::remove_dir_all(&data).unwrap();
            });
        }
    });
}

#[derive(Default)]
struct Cells(Vec<String>);
impl Sink for Cells {
    fn columns(&mut self, _: arrow_schema::SchemaRef, _: Vec<ColumnInfo>) -> Result<(), Failure> {
        Ok(())
    }
    fn batch(&mut self, b: arrow_array::RecordBatch) -> Result<Flow, Failure> {
        for r in 0..b.num_rows() {
            for a in b.columns() {
                let mut s = String::new();
                wb_core::format::cell(&mut s, a, r, 100);
                self.0.push(s);
            }
        }
        Ok(Flow::More)
    }
}

/// From each into each other: rows go on being numbered where they were.
#[test]
fn numbered_rows() {
    let all = std::env::var("WORKBENCH_TEST_DESIGN").unwrap_or_default();
    let data = std::env::temp_dir().join(format!("wb-numbered-{}", std::process::id()));
    let library = Library::open(&data).unwrap();
    let mut open: Vec<Jdbc> = all
        .split_whitespace()
        .map(|one| {
            let p: Vec<&str> = one.split('|').collect();
            let id = library.add(&[PathBuf::from(p[0])], None).unwrap().id;
            Jdbc::connect(&library, &id, p[1], p[2], p[3]).unwrap()
        })
        .collect();
    for i in 0..open.len() {
        for j in 0..open.len() {
            if i == j {
                continue;
            }
            let (a, b) = open.split_at_mut(i.max(j));
            let (from, to) = if i < j { (&mut a[i], &mut b[0]) } else { (&mut b[0], &mut a[j]) };
            let kinds = (from.caps().design.unwrap().kind, to.caps().design.unwrap().kind);
            let ask = |s: &mut Jdbc, sql: &str| {
                let mut c = Cells::default();
                s.run(sql, &mut c).unwrap_or_else(|e| panic!("{kinds:?}: {sql}: {}", e.message));
                c.0
            };
            for t in ["nr_things", "NR_THINGS"] {
                let _ = from.run(&format!("DROP TABLE {t}"), &mut Nowhere);
                for q in ["\"\"", "``"] {
                    let (x, y) = q.split_at(1);
                    let _ = to.run(&format!("DROP TABLE {x}{t}{y}"), &mut Nowhere);
                }
            }
            let id = match kinds.0 {
                Kind::Postgres => "id serial PRIMARY KEY",
                Kind::Mysql | Kind::Mariadb => "id int AUTO_INCREMENT PRIMARY KEY",
                Kind::Sqlserver => "id int IDENTITY PRIMARY KEY",
                _ => "id NUMBER(9) GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY",
            };
            ask(
                from,
                &format!("CREATE TABLE nr_things ({id}, v varchar(20) NOT NULL, w varchar(30) DEFAULT 'x')"),
            );
            ask(from, "CREATE UNIQUE INDEX nr_v ON nr_things (v)");
            for n in 1..=5 {
                ask(from, &format!("INSERT INTO nr_things (v) VALUES ('v{n}')"));
            }
            let name =
                from.catalog().unwrap().tables.into_iter().find(|t| t.name.eq_ignore_ascii_case("nr_things"));
            let plan = Plan { tables: vec![(String::new(), name.unwrap().name)], append: false };
            let r = migrate(from, to, &plan, &Progress::default()).unwrap();
            assert_eq!((r[0].state.clone(), r[0].rows), (State::Copied, 5), "{kinds:?}: {r:?}");
            assert!(r[0].notes.is_empty(), "{kinds:?}: {r:?}");
            // As the source has them, or in the other's capitals.
            let there =
                to.catalog().unwrap().tables.into_iter().find(|t| t.name.eq_ignore_ascii_case("nr_things"));
            let there = there.unwrap();
            let q = to.caps().syntax;
            let c = |n: &str| {
                q.quoted(&there.columns.iter().find(|c| c.name.eq_ignore_ascii_case(n)).unwrap().name)
            };
            let t = q.quoted(&there.name);
            ask(to, &format!("INSERT INTO {t} ({}) VALUES ('new')", c("v")));
            let row = ask(to, &format!("SELECT {}, {} FROM {t} WHERE {} = 'new'", c("id"), c("w"), c("v")));
            assert_eq!(row, ["6", "x"], "{kinds:?}");
            assert!(
                to.run(&format!("INSERT INTO {t} ({}) VALUES ('v3')", c("v")), &mut Nowhere).is_err(),
                "{kinds:?}: its index is there"
            );
            ask(to, &format!("DROP TABLE {t}"));
            ask(from, "DROP TABLE nr_things");
        }
    }
    drop(open);
    std::fs::remove_dir_all(&data).unwrap();
}
