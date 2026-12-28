// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! A function, what it calls and a trigger gone through step by step, on
//! nucleus and, with `WORKBENCH_TEST_DESIGN` as in `design.rs`, PostgreSQL.

use std::path::PathBuf;

use wb_core::driver::*;
use wb_core::jdbc::Jdbc;
use wb_core::library::Library;
use wb_core::links::texts;
use wb_core::nucleus::Nucleus;
use wb_core::routines;
use wb_core::sort::Progress;
use wb_core::stepping::{Ask, Run, run};
use wb_core::store::ColumnInfo;

struct Nothing;
impl Sink for Nothing {
    fn columns(&mut self, _: arrow_schema::SchemaRef, _: Vec<ColumnInfo>) -> Result<(), Failure> {
        Ok(())
    }
    fn batch(&mut self, _: arrow_array::RecordBatch) -> Result<Flow, Failure> {
        Ok(Flow::More)
    }
}

const MADE: &[&str] = &[
    "DROP TABLE IF EXISTS wb_step_log",
    "CREATE TABLE wb_step_log (id int PRIMARY KEY, what text)",
    "CREATE OR REPLACE FUNCTION wb_step_twice(x int) RETURNS int LANGUAGE plpgsql IMMUTABLE AS $$\nBEGIN\n  RETURN x * 2;\nEND $$",
    "CREATE OR REPLACE FUNCTION wb_step_touch() RETURNS trigger LANGUAGE plpgsql AS $$\nBEGIN\n  NEW.what := NEW.what || '!';\n  RETURN NEW;\nEND $$",
    "CREATE TRIGGER wb_step_t BEFORE INSERT ON wb_step_log FOR EACH ROW EXECUTE FUNCTION wb_step_touch()",
    "CREATE OR REPLACE FUNCTION wb_step_sum(upto int, word text) RETURNS int LANGUAGE plpgsql AS $$\n\
     DECLARE\n  total int := 0;\n  r record;\n  n int;\n\
     BEGIN\n  FOR i IN 1..upto LOOP\n    total := total + wb_step_twice(i);\n  END LOOP;\n\
     RAISE NOTICE 'so far %', total;\n\
     SELECT 1 AS one, 'két' AS two INTO r;\n\
     INSERT INTO wb_step_log VALUES (1, word);\n  GET DIAGNOSTICS n = ROW_COUNT;\n\
     BEGIN\n    total := total / 0;\n  EXCEPTION WHEN division_by_zero THEN\n    total := -total;\n  END;\n\
     RETURN total;\nEND $$",
];

fn go(s: &mut dyn Session, name: &str, sql: &str) -> Result<Run, Failure> {
    let object = routines::list(s)?.into_iter().find(|r| r.object.name.starts_with(name)).expect(name).object;
    run(s, &Ask { object, sql: sql.into() }, &Progress::default())
}

fn works(s: &mut dyn Session) {
    for q in MADE {
        s.run(q, &mut Nothing).unwrap_or_else(|e| panic!("{q}: {e:?}"));
    }
    let r = go(s, "wb_step_sum", "SELECT wb_step_sum(3, 'Győr') AS sum").unwrap();
    assert!(r.failed.is_none() && r.skipped.is_empty() && !r.more, "{:?} {:?}", r.failed, r.skipped);
    assert_eq!((r.columns, r.rows), (vec!["sum".to_string()], vec![vec![Some("-12".to_string())]]));
    let at = |i: usize| {
        let x = &r.steps[i];
        let units: Vec<u16> = r.routines[x.routine].text.encode_utf16().collect();
        (String::from_utf16(&units[x.from..x.to]).unwrap(), x.depth)
    };
    let value = |i: usize, name: &str| {
        r.steps[i]
            .variables
            .iter()
            .find(|v| v.0 == name)
            .unwrap_or_else(|| panic!("{name} at {i}"))
            .1
            .as_deref()
    };
    let find = |text: &str| (0..r.steps.len()).find(|&i| at(i).0 == text).unwrap_or_else(|| panic!("{text}"));

    assert_eq!(at(0), ("FOR i IN 1..upto LOOP".to_string(), 0));
    assert_eq!(
        (value(0, "upto"), value(0, "word"), value(0, "total"), value(0, "r")),
        (Some("3"), Some("Győr"), Some("0"), None)
    );
    // Into the function it calls, and back.
    assert_eq!(at(1), ("total := total + wb_step_twice(i);".to_string(), 0));
    assert_eq!(at(2), ("RETURN x * 2;".to_string(), 1));
    assert_eq!(value(2, "x"), Some("1"));
    assert_eq!((at(3).1, value(3, "i"), value(3, "total")), (0, Some("2"), Some("2")));
    // What it says itself is beside the step after it.
    let said = find("SELECT 1 AS one, 'két' AS two INTO r;");
    assert_eq!(r.steps[said].said, ["so far 12"]);
    let insert = find("INSERT INTO wb_step_log VALUES (1, word);");
    assert!(value(insert, "r").unwrap().contains("két"), "{:?}", value(insert, "r"));
    // The trigger of what it writes.
    let touch = find("NEW.what := NEW.what || '!';");
    assert_eq!((at(touch).1, value(touch, "TG_OP")), (1, Some("INSERT")));
    assert!(value(touch + 1, "NEW").unwrap().contains("Győr!"));
    let wrong = find("total := -total;");
    assert!(value(wrong, "SQLERRM").unwrap().contains("zero"));
    assert_eq!(value(find("RETURN total;"), "n"), Some("1"));

    // Nothing of it stayed.
    assert_eq!(texts(s, "SELECT count(*)::text FROM wb_step_log").unwrap(), [["0"]]);
    let text =
        routines::list(s).unwrap().into_iter().find(|r| r.object.name.starts_with("wb_step_twice")).unwrap();
    assert!(!wb_core::objects::definition(s, &text.object).unwrap().contains("RAISE"));
    assert!(s.txn() == Txn::Idle, "a transaction was left open");

    // A trigger by itself; an error of the statement; what cannot be.
    let r = go(s, "wb_step_t", "INSERT INTO wb_step_log VALUES (7, 'x'), (7, 'y')").unwrap();
    assert_eq!(r.steps.iter().filter(|s| s.depth == 0).count(), r.steps.len());
    assert!(r.steps.len() >= 4 && r.failed.is_some(), "{} {:?}", r.steps.len(), r.failed);
    assert!(go(s, "wb_step_sum", "BEGIN; SELECT 1").is_err());
    assert!(go(s, "wb_step_sum", " ").is_err());
    // More steps than are kept.
    let r = go(s, "wb_step_sum", "SELECT wb_step_sum(9000, 'x')").unwrap();
    assert!(r.more && r.steps.len() >= 9_000, "{}", r.steps.len());
    for q in [
        "DROP TABLE wb_step_log",
        "DROP FUNCTION wb_step_sum(int, text)",
        "DROP FUNCTION wb_step_twice(int)",
        "DROP FUNCTION wb_step_touch()",
    ] {
        s.run(q, &mut Nothing).unwrap_or_else(|e| panic!("{q}: {e:?}"));
    }
}

#[test]
fn step_by_step() {
    works(&mut Nucleus::shared(":memory:stepping", "cache=16MB", None).unwrap());
    let all = std::env::var("WORKBENCH_TEST_DESIGN").unwrap_or_default();
    for (i, one) in all.split_whitespace().enumerate().filter(|(_, o)| o.contains("jdbc:postgresql")) {
        let p: Vec<String> = one.split('|').map(Into::into).collect();
        let data = std::env::temp_dir().join(format!("wb-stepping-{}-{i}", std::process::id()));
        let library = Library::open(&data).unwrap();
        let id = library.add(&[PathBuf::from(&p[0])], None).unwrap().id;
        works(&mut Jdbc::connect(&library, &id, &p[1], &p[2], &p[3]).unwrap());
        let _ = std::fs::remove_dir_all(&data);
    }
}
