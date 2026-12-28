// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! A table and a column renamed on each database, with a view, a function and
//! a trigger that go on working. `WORKBENCH_TEST_DESIGN` as in `design.rs`;
//! `WORKBENCH_TEST_NEWER` for a nucleus that has functions.

use std::path::PathBuf;

use arrow_array::Array;
use wb_core::design::{self, Kind};
use wb_core::driver::*;
use wb_core::jdbc::Jdbc;
use wb_core::library::Library;
use wb_core::nucleus::Nucleus;
use wb_core::params::Query;
use wb_core::renaming::{Ask, Found, look, statements};
use wb_core::sort::Progress;
use wb_core::store::ColumnInfo;

#[derive(Default)]
struct Cells(Vec<String>);
impl Sink for Cells {
    fn columns(&mut self, _: arrow_schema::SchemaRef, _: Vec<ColumnInfo>) -> Result<(), Failure> {
        Ok(())
    }
    fn batch(&mut self, b: arrow_array::RecordBatch) -> Result<Flow, Failure> {
        for r in 0..b.num_rows() {
            for a in b.columns() {
                let mut v = String::new();
                if !a.is_null(r) {
                    wb_core::format::cell(&mut v, a, r, usize::MAX);
                }
                self.0.push(v);
            }
        }
        Ok(Flow::More)
    }
}

fn run(s: &mut dyn Session, sql: &str) -> Vec<String> {
    let mut c = Cells::default();
    s.run(sql, &mut c).unwrap_or_else(|e| panic!("{sql}: {e:?}"));
    c.0
}

#[test]
fn everywhere() {
    let all = std::env::var("WORKBENCH_TEST_DESIGN").unwrap_or_default();
    std::thread::scope(|s| {
        s.spawn(|| works(&mut Nucleus::shared(":memory:renaming", "cache=16MB", None).unwrap()));
        for (i, one) in all.split_whitespace().enumerate() {
            let p: Vec<String> = one.split('|').map(Into::into).collect();
            s.spawn(move || {
                let data = std::env::temp_dir().join(format!("wb-renaming-{}-{i}", std::process::id()));
                let library = Library::open(&data).unwrap();
                let id = library.add(&[PathBuf::from(&p[0])], None).unwrap().id;
                works(&mut Jdbc::connect(&library, &id, &p[1], &p[2], &p[3]).unwrap());
                let _ = std::fs::remove_dir_all(&data);
            });
        }
    });
}

fn clear(s: &mut dyn Session, kind: Kind) {
    let f = if matches!(kind, Kind::Nucleus | Kind::Postgres) { "wbn_f(int)" } else { "wbn_f" };
    for sql in [
        "DROP VIEW wbn_v",
        &format!("DROP FUNCTION {f}"),
        "DROP TABLE wbn_t",
        "DROP TABLE wbn_new",
        "DROP TABLE wbn_log",
        "DROP FUNCTION wbn_tf()",
    ] {
        let _ = s.run(sql, &mut Cells::default());
    }
}

fn works(s: &mut dyn Session) {
    let caps = s.caps();
    let kind = caps.design.expect("it has a designer").kind;
    clear(s, kind);
    let ty = match kind {
        Kind::Oracle => "varchar2(40)",
        Kind::Sqlserver => "nvarchar(40)",
        _ => "varchar(40)",
    };
    run(s, &format!("CREATE TABLE wbn_t (id int PRIMARY KEY, name {ty})"));
    run(s, &format!("CREATE TABLE wbn_log (name {ty})"));
    run(s, "INSERT INTO wbn_t VALUES (1, 'Anna')");
    run(s, "CREATE VIEW wbn_v AS SELECT id, name FROM wbn_t WHERE name IS NOT NULL");
    let (function, trigger): (&str, &[&str]) = match kind {
        Kind::Nucleus | Kind::Postgres => (
            "CREATE FUNCTION wbn_f(x int) RETURNS varchar LANGUAGE sql AS $$ SELECT name FROM wbn_t WHERE id = x $$",
            &[
                "CREATE FUNCTION wbn_tf() RETURNS trigger LANGUAGE plpgsql AS \
                 $$ BEGIN INSERT INTO wbn_log (name) SELECT t.name FROM wbn_t t WHERE t.id = NEW.id; RETURN NEW; END $$",
                "CREATE TRIGGER wbn_tr AFTER INSERT ON wbn_t FOR EACH ROW EXECUTE FUNCTION wbn_tf()",
            ],
        ),
        Kind::Mysql | Kind::Mariadb => (
            "CREATE FUNCTION wbn_f(x int) RETURNS varchar(40) READS SQL DATA RETURN (SELECT name FROM wbn_t WHERE id = x)",
            &[
                "CREATE TRIGGER wbn_tr AFTER INSERT ON wbn_t FOR EACH ROW INSERT INTO wbn_log (name) VALUES (NEW.name)",
            ],
        ),
        Kind::Sqlserver => (
            "CREATE FUNCTION wbn_f(@x int) RETURNS nvarchar(40) AS BEGIN RETURN (SELECT name FROM wbn_t WHERE id = @x) END",
            &[
                "CREATE TRIGGER wbn_tr ON wbn_t AFTER INSERT AS INSERT INTO wbn_log (name) SELECT name FROM inserted",
            ],
        ),
        Kind::Oracle => (
            "CREATE FUNCTION wbn_f(x int) RETURN varchar2 AS r varchar2(40); \
             BEGIN SELECT name INTO r FROM wbn_t WHERE id = x; RETURN r; END;",
            &["CREATE TRIGGER wbn_tr AFTER INSERT ON wbn_t FOR EACH ROW \
               BEGIN INSERT INTO wbn_log (name) VALUES (:NEW.name); END;"],
        ),
    };
    let programs = s.run(function, &mut Cells::default()).is_ok();
    assert!(programs || kind == Kind::Nucleus, "{kind:?}: {:?}", s.run(function, &mut Cells::default()));
    if programs {
        for t in trigger {
            run(s, t);
        }
    }
    let up = |n: &str| if kind == Kind::Oracle { n.to_uppercase() } else { n.to_string() };
    let kept = [
        Query {
            id: "1".into(),
            name: "mine".into(),
            sql: "SELECT name FROM wbn_t".into(),
            ..Query::default()
        },
        Query { id: "2".into(), name: "other".into(), sql: "SELECT 1".into(), ..Query::default() },
    ];
    let rename = |s: &mut dyn Session, table: &str, column: &str, to: &str| -> Found {
        let ask = Ask { table: up(table), column: up(column), to: up(to) };
        let f = look(s, &ask, &kept, &Progress::default()).unwrap_or_else(|e| panic!("{kind:?}: {e:?}"));
        let scripts: Vec<String> = f
            .places
            .iter()
            .filter(|p| !p.follows && p.word != "QUERY" && p.sure > 0)
            .map(|p| p.after.clone())
            .collect();
        let all = statements(&f.statements, &scripts, &caps.syntax);
        let r = design::run(s, kind, &all, true);
        assert!(r.error.is_none(), "{kind:?}: {r:?}");
        f
    };

    let f = rename(s, "wbn_t", "name", "title");
    let names: Vec<String> = f.places.iter().map(|p| p.name.to_lowercase()).collect();
    assert!(names.contains(&"wbn_v".into()) && names.contains(&"mine".into()), "{kind:?}: {names:?}");
    assert!(!names.contains(&"other".into()));
    let of = if kind == Kind::Oracle { " FROM dual" } else { "" };
    let call =
        if kind == Kind::Sqlserver { "SELECT dbo.wbn_f(1)".into() } else { format!("SELECT wbn_f(1){of}") };
    // The view's own column keeps its name.
    assert_eq!(run(s, "SELECT name FROM wbn_v"), ["Anna"], "{kind:?}");
    if programs {
        assert!(names.iter().any(|n| n.starts_with("wbn_f")), "{kind:?}: {names:?}");
        assert_eq!(run(s, &call), ["Anna"], "{kind:?}");
        run(s, "INSERT INTO wbn_t (id, title) VALUES (2, 'Bea')");
        assert_eq!(run(s, "SELECT name FROM wbn_log"), ["Bea"], "{kind:?}");
    }

    let f = rename(s, "wbn_t", "", "wbn_new");
    let mine = f.places.iter().find(|p| p.name == "mine").unwrap();
    assert_eq!(mine.after.to_lowercase(), "select name from wbn_new", "{kind:?}");
    assert_eq!(run(s, "SELECT name FROM wbn_v WHERE id = 1"), ["Anna"], "{kind:?}");
    if programs {
        assert_eq!(run(s, &call), ["Anna"], "{kind:?}");
        run(s, "INSERT INTO wbn_new (id, title) VALUES (3, 'Cili')");
        assert_eq!(run(s, "SELECT count(*) FROM wbn_log"), ["2"], "{kind:?}");
    }
    clear(s, kind);
}
