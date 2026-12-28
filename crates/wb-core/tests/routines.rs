// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! Functions, procedures and triggers: what they are given, called by a
//! form's values, switched off and on, and a trigger made by choices. On
//! the databases of `WORKBENCH_TEST_DESIGN` (see `design.rs`).

use std::path::PathBuf;

use arrow_array::RecordBatch;
use arrow_schema::SchemaRef;
use wb_core::design::Kind;
use wb_core::driver::*;
use wb_core::jdbc::Jdbc;
use wb_core::library::Library;
use wb_core::nucleus::Nucleus;
use wb_core::routines::{self, Fires, Given, Routine, Wanted};
use wb_core::sql::statements_in;
use wb_core::store::ColumnInfo;

/// The last result, as text.
#[derive(Default)]
struct Rows(Vec<Vec<String>>);

impl Sink for Rows {
    fn columns(&mut self, _: SchemaRef, _: Vec<ColumnInfo>) -> Result<(), Failure> {
        self.0.clear();
        Ok(())
    }
    fn batch(&mut self, b: RecordBatch) -> Result<Flow, Failure> {
        for i in 0..b.num_rows() {
            let cell = |c| {
                let mut out = String::new();
                wb_core::format::cell(&mut out, c, i, 100);
                out
            };
            self.0.push(b.columns().iter().map(cell).collect());
        }
        Ok(Flow::More)
    }
}

fn run(s: &mut dyn Session, script: &str) -> Vec<Vec<String>> {
    let syntax = s.caps().syntax;
    let mut rows = Rows::default();
    for r in statements_in(script, &syntax) {
        s.run(&script[r.clone()], &mut rows)
            .unwrap_or_else(|e| panic!("{}: {}\nof:\n{script}", &script[r], e.message));
    }
    rows.0
}

fn clear(s: &mut dyn Session, kind: Kind) {
    for r in own(s).iter().rev() {
        run(s, &wb_core::objects::dropped(kind, &r.object).unwrap());
    }
    let _ = s.run("DROP TABLE wbr_t", &mut Rows::default());
}

fn own(s: &mut dyn Session) -> Vec<Routine> {
    let all = routines::list(s).unwrap_or_else(|e| panic!("{}", e.message));
    all.into_iter().filter(|r| r.object.name.to_lowercase().starts_with("wbr_")).collect()
}

fn script(kind: Kind) -> &'static str {
    match kind {
        Kind::Nucleus | Kind::Postgres => {
            "CREATE TABLE wbr_t (a integer, b integer, n text);
             CREATE FUNCTION wbr_add(x smallint, y integer DEFAULT 10, z integer DEFAULT 100) RETURNS integer LANGUAGE sql AS $$ SELECT x + y + z $$;
             CREATE FUNCTION wbr_rows(d date) RETURNS TABLE (d2 date, w text) LANGUAGE sql SECURITY DEFINER AS $$ SELECT d + 1, 'x' $$;
             CREATE FUNCTION wbr_set() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN NEW.b := 7; RETURN NEW; END $$;
             CREATE PROCEDURE wbr_p(x integer, INOUT y integer, OUT z text) LANGUAGE plpgsql AS $$ BEGIN y := x + y; z := 'it''s'; END $$;
             COMMENT ON FUNCTION wbr_rows(date) IS 'the next day';"
        }
        Kind::Mysql | Kind::Mariadb => {
            "CREATE TABLE wbr_t (a int, b int, n text);
CREATE FUNCTION wbr_add(x smallint, y int) RETURNS int DETERMINISTIC RETURN x + y;
/
CREATE PROCEDURE wbr_p(IN x int, INOUT y int, OUT z varchar(20))
BEGIN
  SET y = x + y; SET z = 'it''s';
END
/"
        }
        Kind::Sqlserver => {
            "CREATE TABLE wbr_t (a int, b int, n varchar(20));
GO
CREATE FUNCTION wbr_add(@x smallint, @y int = 10) RETURNS int AS BEGIN RETURN @x + @y; END
GO
CREATE PROCEDURE wbr_p @x int, @y int OUTPUT, @z varchar(20) OUTPUT AS BEGIN SET @y = @x + @y; SET @z = 'it''s'; END
GO"
        }
        Kind::Oracle => {
            "CREATE TABLE wbr_t (a NUMBER, b NUMBER, n VARCHAR2(20));
CREATE FUNCTION wbr_add(x NUMBER, y NUMBER DEFAULT 10) RETURN NUMBER IS BEGIN RETURN x + y; END;
/
CREATE PROCEDURE wbr_p(x NUMBER, y IN OUT NUMBER, z OUT VARCHAR2) IS BEGIN y := x + y; z := 'it''s'; END;
/"
        }
    }
}

fn through(s: &mut dyn Session) {
    let kind = s.caps().design.unwrap().kind;
    let syntax = s.caps().syntax;
    // Those two speak alike.
    let pg = matches!(kind, Kind::Nucleus | Kind::Postgres);
    clear(s, kind);
    run(s, script(kind));
    let all = own(s);
    let of = |all: &[Routine], name: &str| {
        all.iter()
            .find(|r| r.object.name.split('(').next().unwrap().eq_ignore_ascii_case(name))
            .unwrap_or_else(|| panic!("{kind:?} {name}: {all:?}"))
            .clone()
    };
    let v = |v: &str| Given { left: false, value: Some(v.into()) };
    let left = Given { left: true, value: None };
    let mut call = |r: &Routine, given: &[Given]| {
        let sql = routines::call(kind, &syntax, r, given).unwrap();
        (run(s, &sql), sql)
    };

    let add = of(&all, "wbr_add");
    assert!(add.callable && add.on.is_some() == (kind == Kind::Nucleus), "{kind:?} {add:?}");
    assert_eq!(add.args[0].name.trim_start_matches('@').to_lowercase(), "x", "{kind:?}");
    let given: Vec<Given> = [v("1"), v("2"), v("3")].into_iter().take(add.args.len()).collect();
    let (rows, sql) = call(&add, &given);
    assert_eq!(rows, [[if pg { "6" } else { "3" }]], "{kind:?} {sql}");
    if pg {
        assert_eq!(add.args.iter().map(|a| a.optional).collect::<Vec<_>>(), [false, true, true]);
        // One in the middle is left out: what follows is named.
        let (rows, sql) = call(&add, &[v("1"), left.clone(), v("3")]);
        assert_eq!(rows, [["14"]], "{sql}");
        let day = of(&all, "wbr_rows");
        assert!(day.definer && day.comment == "the next day", "{day:?}");
        assert_eq!(day.args.len(), 1, "{day:?}");
        assert_eq!(call(&day, &[v("2024-02-28")]).0, [["2024-02-29", "x"]]);
        let set = of(&all, "wbr_set");
        assert!(!set.callable);
        assert!(routines::call(kind, &syntax, &set, &[]).is_err());
    } else if add.args[1].optional {
        assert_eq!(call(&add, &[v("1"), left]).0, [["11"]], "{kind:?}");
    }
    let p = of(&all, "wbr_p");
    assert_eq!(
        p.args.iter().map(|a| &*a.mode).collect::<Vec<_>>(),
        ["in", "inout", if kind == Kind::Sqlserver { "inout" } else { "out" }],
        "{kind:?}"
    );
    let (rows, sql) = call(&p, &[v("1"), v("2"), v("")]);
    if kind != Kind::Oracle {
        assert_eq!(rows, [["3", "it's"]], "{kind:?} {sql}");
    }
    assert!(routines::call(kind, &syntax, &p, &[v("one"), v("2"), v("")]).is_err(), "{kind:?}");

    // A trigger by choices.
    let can = routines::abilities(kind).unwrap();
    let mut w = Wanted {
        name: "wbr_before".into(),
        table: if kind == Kind::Oracle { "WBR_T" } else { "wbr_t" }.into(),
        fires: Fires {
            moment: can.moments[0].into(),
            events: vec!["insert".into()],
            each_row: can.row,
            calls: if can.calls { "wbr_set".into() } else { String::new() },
            when: if pg { "NEW.a > 1".into() } else { String::new() },
            ..Fires::default()
        },
        again: false,
    };
    if can.many {
        w.fires.events.push(if pg { "update of a".into() } else { "update".into() });
    }
    let body = match kind {
        Kind::Sqlserver => "UPDATE wbr_t SET b = 7",
        Kind::Oracle => ":NEW.b := 7",
        _ => "SET NEW.b = 7",
    };
    run(s, &routines::trigger(kind, &syntax, &w).unwrap().replace('…', body));
    let made = of(&own(s), "wbr_before");
    let f = made.fires.clone().unwrap();
    assert_eq!(
        (&f.moment, &f.events, f.each_row),
        (&w.fires.moment, &w.fires.events, w.fires.each_row),
        "{kind:?}"
    );
    if pg {
        assert_eq!((&*f.calls, &*f.when.to_lowercase()), ("wbr_set", "new.a > 1"));
    }
    let b = |s: &mut dyn Session| {
        run(s, "DELETE FROM wbr_t");
        run(s, "INSERT INTO wbr_t (a, b) VALUES (5, 1)");
        run(s, "SELECT b FROM wbr_t").remove(0).remove(0)
    };
    assert_eq!(b(s), "7", "{kind:?}");
    if made.on.is_some() {
        for (on, then) in [(false, "1"), (true, "7")] {
            run(s, &routines::switched(kind, &syntax, &made.object, on).unwrap());
            assert_eq!(of(&own(s), "wbr_before").on, Some(on), "{kind:?}");
            assert_eq!(b(s), then, "{kind:?}");
        }
    } else {
        assert!(routines::switched(kind, &syntax, &made.object, false).is_err());
    }
    if pg {
        w.again = true;
        w.fires.events = vec!["delete".into()];
        w.fires.when = String::new();
        run(s, &routines::trigger(kind, &syntax, &w).unwrap());
        assert_eq!(of(&own(s), "wbr_before").fires.unwrap().events, ["delete"]);
        // What the form does not ask is kept: what is given, and the tables.
        run(
            s,
            "CREATE FUNCTION wbr_note() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN \
             IF EXISTS (SELECT 1 FROM fresh WHERE a > 0) THEN INSERT INTO wbr_t SELECT -a, NULL, TG_ARGV[1] FROM fresh; END IF; RETURN NULL; END $$",
        );
        run(
            s,
            "CREATE TRIGGER wbr_after AFTER INSERT ON wbr_t REFERENCING NEW TABLE AS fresh FOR EACH STATEMENT \
             EXECUTE FUNCTION wbr_note('a (b)', 'it''s')",
        );
        let after = of(&own(s), "wbr_after");
        let again = Wanted {
            name: "wbr_after".into(),
            table: "wbr_t".into(),
            fires: Fires { when: "true".into(), ..after.fires.unwrap() },
            again: true,
        };
        run(s, &routines::trigger(kind, &syntax, &again).unwrap());
        run(s, "DELETE FROM wbr_t");
        run(s, "INSERT INTO wbr_t (a) VALUES (4)");
        assert_eq!(run(s, "SELECT n FROM wbr_t WHERE a = -4"), [["it's"]], "{kind:?}");
        run(s, "DROP TRIGGER wbr_after ON wbr_t");
        run(s, "CREATE FUNCTION wbr_ddl() RETURNS event_trigger LANGUAGE plpgsql AS $$ BEGIN END $$");
        run(
            s,
            "CREATE EVENT TRIGGER wbr_event ON ddl_command_end WHEN TAG IN ('CREATE INDEX') EXECUTE FUNCTION wbr_ddl()",
        );
        let e = of(&own(s), "wbr_event");
        assert_eq!(e.fires.as_ref().unwrap().events, ["CREATE INDEX"]);
        run(s, &routines::switched(kind, &syntax, &e.object, false).unwrap());
        assert_eq!(of(&own(s), "wbr_event").on, Some(false));
        let again = wb_core::objects::definition(s, &e.object).unwrap();
        run(s, &again);
        assert_eq!(of(&own(s), "wbr_event").on, Some(true));
    }
    clear(s, kind);
}

#[test]
fn others() {
    std::thread::scope(|scope| {
        for (n, one) in
            std::env::var("WORKBENCH_TEST_DESIGN").unwrap_or_default().split_whitespace().enumerate()
        {
            let p: Vec<String> = one.split('|').map(String::from).collect();
            scope.spawn(move || {
                let dir = std::env::temp_dir().join(format!("wb-routines-{n}-{}", std::process::id()));
                let library = Library::open(&dir).unwrap();
                let driver = library.add(&[PathBuf::from(&p[0])], None).unwrap();
                let mut s = Jdbc::connect(&library, &driver.id, &p[1], &p[2], &p[3]).unwrap();
                through(&mut s);
                let _ = std::fs::remove_dir_all(dir);
            });
        }
    });
}

/// A nucleus that has them (0.5.0): `WORKBENCH_TEST_NEWER`.
#[test]
fn nucleus() {
    let Ok(at) = std::env::var("WORKBENCH_TEST_NEWER") else { return };
    let (host, port) = at.rsplit_once(':').unwrap();
    let mut s = Nucleus::connect(
        host,
        port.parse().unwrap(),
        "nucleus",
        Some("nucleus".into()),
        "nucleus",
        Some(false),
        &Certificates::default(),
        None,
    )
    .unwrap();
    through(&mut s);
    // Rows of no columns, which no sink could take.
    let done = s.run("SELECT FROM generate_series(1, 3)", &mut Rows::default()).unwrap();
    assert!(format!("{done:?}").contains('3'), "{done:?}");
    // Off, a function is an error to whoever calls it.
    let syntax = s.caps().syntax;
    run(&mut s, "CREATE FUNCTION wbr_one() RETURNS integer LANGUAGE sql REACH database AS 'SELECT 1'");
    let one = own(&mut s).remove(0);
    assert_eq!((&*one.reach, one.on), ("database", Some(true)));
    run(&mut s, &routines::switched(Kind::Nucleus, &syntax, &one.object, false).unwrap());
    assert_eq!(s.run("SELECT wbr_one()", &mut Rows::default()).unwrap_err().code, "55000");
    let text = wb_core::objects::definition(&mut s, &one.object).unwrap();
    assert!(text.starts_with("CREATE OR REPLACE FUNCTION"), "{text}");
    clear(&mut s, Kind::Nucleus);
}
