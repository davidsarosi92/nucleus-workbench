// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! Views, functions, procedures and triggers: listed, told as a script,
//! made again by it, dropped. On nucleus and the databases of
//! `WORKBENCH_TEST_DESIGN` (see `design.rs`).

use std::path::PathBuf;

use arrow_array::RecordBatch;
use arrow_schema::SchemaRef;
use wb_core::design::Kind;
use wb_core::driver::*;
use wb_core::jdbc::Jdbc;
use wb_core::library::Library;
use wb_core::nucleus::Nucleus;
use wb_core::objects::{self, Object};
use wb_core::sql::statements_in;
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

/// As a page of the workbench runs it.
fn run(s: &mut dyn Session, script: &str) {
    let syntax = s.caps().syntax;
    for r in statements_in(script, &syntax) {
        s.run(&script[r.clone()], &mut Nowhere)
            .unwrap_or_else(|e| panic!("{}: {}\nof:\n{script}", &script[r], e.message));
    }
}

fn through(s: &mut dyn Session, make: &str) {
    let kind = s.caps().design.unwrap().kind;
    let own = |s: &mut dyn Session| -> Vec<Object> {
        let all = objects::list(s).unwrap_or_else(|e| panic!("{kind:?}: {}", e.message));
        all.into_iter()
            .filter(|o| o.name.to_lowercase().starts_with("wbo_") || o.name.contains("Wbo é"))
            .collect()
    };
    let clear = |s: &mut dyn Session| {
        // Triggers before what they call.
        for o in own(s).iter().rev() {
            run(s, &objects::dropped(kind, o).unwrap());
        }
        let _ = s.run("DROP TABLE wbo_t", &mut Nowhere);
    };
    clear(s);
    run(s, make);
    let all = own(s);
    let texts: Vec<String> = all
        .iter()
        .map(|o| {
            assert!(!o.broken, "{o:?}");
            objects::definition(s, o).unwrap_or_else(|e| panic!("{kind:?} {o:?}: {}", e.message))
        })
        .collect();
    let kinds = |all: &[Object]| -> Vec<(String, String, String)> {
        all.iter().map(|o| (o.word.clone(), o.name.clone(), o.table.clone())).collect()
    };
    assert_eq!(all.len(), make.matches("/*!*/").count(), "{kind:?}: {:?}", kinds(&all));
    // Each in place of itself.
    for t in &texts {
        run(s, t);
    }
    let again = own(s);
    assert_eq!(kinds(&again), kinds(&all), "{kind:?}");
    for (o, t) in again.iter().zip(&texts) {
        assert_eq!(&objects::definition(s, o).unwrap(), t, "{kind:?}");
    }
    clear(s);
    assert!(own(s).is_empty(), "{kind:?}");
    // Some tell it in their own words.
    let e = objects::definition(s, &all[0]).unwrap_err().message;
    assert!(e.contains("not there any more") || e.contains("doesn't exist"), "{kind:?}: {e}");
}

/// `/*!*/` stands at each object that is to be found.
fn script(kind: Kind) -> &'static str {
    match kind {
        Kind::Nucleus => {
            "CREATE TABLE wbo_t (a integer PRIMARY KEY, b integer);
             /*!*/ CREATE MATERIALIZED VIEW wbo_m AS SELECT count(*) AS n FROM wbo_t;
             /*!*/ CREATE SEQUENCE wbo_s;
             /*!*/ CREATE TYPE wbo_e AS ENUM ('x', 'y')"
        }
        Kind::Postgres => {
            r#"CREATE TABLE wbo_t (a integer PRIMARY KEY, b integer);
             /*!*/ CREATE VIEW "Wbo é" WITH (security_barrier) AS SELECT a, b FROM wbo_t WHERE b > 1;
             /*!*/ CREATE MATERIALIZED VIEW wbo_m AS SELECT a, count(*) AS n FROM wbo_t GROUP BY a;
             CREATE UNIQUE INDEX wbo_i ON wbo_m (a);
             /*!*/ CREATE FUNCTION wbo_f(x integer) RETURNS integer LANGUAGE sql AS $$ SELECT x * 2; $$;
             /*!*/ CREATE FUNCTION wbo_f(x text) RETURNS text LANGUAGE sql AS $$ SELECT x || ';' $$;
             /*!*/ CREATE FUNCTION wbo_g() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN NEW.b := 1; RETURN NEW; END $$;
             /*!*/ CREATE PROCEDURE wbo_p(x integer) LANGUAGE sql AS $$ DELETE FROM wbo_t WHERE a = x $$;
             /*!*/ CREATE TRIGGER wbo_r BEFORE INSERT ON wbo_t FOR EACH ROW EXECUTE FUNCTION wbo_g()"#
        }
        Kind::Mysql | Kind::Mariadb => {
            "CREATE TABLE wbo_t (a int PRIMARY KEY, b int);
             /*!*/ CREATE VIEW `Wbo é` AS SELECT a, b FROM wbo_t WHERE b > 1;
/*!*/ CREATE FUNCTION wbo_f(x int) RETURNS int DETERMINISTIC
BEGIN
  DECLARE y int; SET y = x * 2; RETURN y;
END
/
/*!*/ CREATE DEFINER=CURRENT_USER PROCEDURE wbo_p(IN x int)
BEGIN
  DELETE FROM wbo_t WHERE a = x; SELECT 'a;b';
END
/
/*!*/ CREATE TRIGGER wbo_r BEFORE INSERT ON wbo_t FOR EACH ROW
BEGIN
  SET NEW.b = 1; SET NEW.a = NEW.a + 1;
END
/
/*!*/ CREATE EVENT wbo_v ON SCHEDULE EVERY 1 YEAR DISABLE DO
BEGIN
  DELETE FROM wbo_t; DELETE FROM wbo_t;
END
/"
        }
        Kind::Sqlserver => {
            "CREATE TABLE wbo_t (a int PRIMARY KEY, b int);
/*!*/ CREATE VIEW [Wbo é] AS SELECT a, b FROM wbo_t WHERE b > 1;
/*!*/ CREATE FUNCTION wbo_f(@x int) RETURNS int AS BEGIN DECLARE @y int; SET @y = @x * 2; RETURN @y; END
GO
/*!*/ CREATE PROCEDURE wbo_p @x int AS DELETE FROM wbo_t WHERE a = @x; SELECT 1;
GO
/*!*/ CREATE TRIGGER wbo_r ON wbo_t AFTER INSERT AS BEGIN SET NOCOUNT ON; UPDATE wbo_t SET b = 1; END
GO"
        }
        Kind::Oracle => {
            r#"CREATE TABLE wbo_t (a NUMBER PRIMARY KEY, b NUMBER);
/*!*/ CREATE VIEW "Wbo é" (a, "B b") AS SELECT a, b FROM wbo_t WHERE b > 1;
/*!*/ CREATE MATERIALIZED VIEW wbo_m AS SELECT a, count(*) AS n FROM wbo_t GROUP BY a;
/*!*/ CREATE FUNCTION wbo_f(x NUMBER) RETURN NUMBER IS y NUMBER; BEGIN y := x * 2; RETURN y; END;
/
/*!*/ CREATE PROCEDURE wbo_p(x NUMBER) IS BEGIN DELETE FROM wbo_t WHERE a = x; END;
/
/*!*/ CREATE PACKAGE wbo_k IS PROCEDURE one(x NUMBER); END;
/
/*!*/ CREATE PACKAGE BODY wbo_k IS PROCEDURE one(x NUMBER) IS BEGIN NULL; END; END;
/
/*!*/ CREATE TRIGGER wbo_r BEFORE INSERT ON wbo_t FOR EACH ROW BEGIN :NEW.b := 1; END;
/"#
        }
    }
}

#[test]
fn nucleus() {
    let plain = script(Kind::Nucleus);
    through(&mut Nucleus::local(":memory:", "cache=16MB").unwrap(), plain);
    // One newer than the engine in here (`host:port`) has views as well.
    if let Ok(at) = std::env::var("WORKBENCH_TEST_NEWER") {
        let (host, port) = at.split_once(':').unwrap();
        let (n, files) = ("nucleus", wb_core::driver::Certificates::default());
        let mut s =
            Nucleus::connect(host, port.parse().unwrap(), n, Some(n.into()), n, Some(false), &files, None)
                .unwrap();
        let view = "CREATE VIEW \"Wbo é\" WITH (security_barrier) AS SELECT a, b FROM wbo_t WHERE b > 1";
        through(&mut s, &format!("{plain};\n/*!*/ {view}"));
    }
}

#[test]
fn others() {
    std::thread::scope(|scope| {
        for (n, one) in
            std::env::var("WORKBENCH_TEST_DESIGN").unwrap_or_default().split_whitespace().enumerate()
        {
            let p: Vec<String> = one.split('|').map(String::from).collect();
            scope.spawn(move || {
                let dir = std::env::temp_dir().join(format!("wb-objects-{n}-{}", std::process::id()));
                let library = Library::open(&dir).unwrap();
                let driver = library.add(&[PathBuf::from(&p[0])], None).unwrap();
                let mut s = Jdbc::connect(&library, &driver.id, &p[1], &p[2], &p[3]).unwrap();
                let kind = s.caps().design.unwrap().kind;
                through(&mut s, script(kind));
                let _ = std::fs::remove_dir_all(dir);
            });
        }
    });
}
