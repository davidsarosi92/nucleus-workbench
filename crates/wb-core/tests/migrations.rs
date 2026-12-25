// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! Migrations applied, failed, taken back and noted in each database
//! (`WORKBENCH_TEST_DESIGN`, as in `design.rs`).

use std::path::{Path, PathBuf};

use wb_core::driver::*;
use wb_core::jdbc::Jdbc;
use wb_core::library::Library;
use wb_core::migrations::*;
use wb_core::nucleus::Nucleus;

#[test]
fn everywhere() {
    let all = std::env::var("WORKBENCH_TEST_DESIGN").unwrap_or_default();
    std::thread::scope(|s| {
        s.spawn(|| works(&mut Nucleus::shared(":memory:migrations", "cache=16MB", None).unwrap(), "n"));
        for (i, one) in all.split_whitespace().enumerate() {
            let p: Vec<String> = one.split('|').map(Into::into).collect();
            s.spawn(move || {
                let data = std::env::temp_dir().join(format!("wb-mig-{}-{i}", std::process::id()));
                let library = Library::open(&data).unwrap();
                let id = library.add(&[PathBuf::from(&p[0])], None).unwrap().id;
                works(&mut Jdbc::connect(&library, &id, &p[1], &p[2], &p[3]).unwrap(), &i.to_string());
            });
        }
    });
}

fn states(s: &mut dyn Session, dir: &Path) -> Vec<String> {
    look(s, dir)
        .unwrap()
        .iter()
        .map(|m| format!("{} {}{}", m.name, m.state, if m.late { " late" } else { "" }))
        .collect()
}

fn there(s: &mut dyn Session, table: &str) -> bool {
    s.catalog().unwrap().tables.iter().any(|t| t.name.eq_ignore_ascii_case(table))
}

fn works(s: &mut dyn Session, own: &str) {
    let rules = s.caps().design.unwrap();
    let kind = rules.kind;
    let dir = std::env::temp_dir().join(format!("wb-mig-files-{}-{own}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let put = |n: &str, t: &str| std::fs::write(dir.join(n), t).unwrap();
    let quietly = |s: &mut dyn Session| {
        for t in ["wb_m_a", "wb_m_b", "workbench_migrations"] {
            if there(s, t) {
                let _ = wb_core::design::run(s, kind, &[format!("DROP TABLE {t}")], false);
            }
        }
    };
    quietly(s);
    put(
        "1_a.sql",
        "CREATE TABLE wb_m_a (id int PRIMARY KEY);\r\n-- it's a note;\nINSERT INTO wb_m_a VALUES (1);\n",
    );
    put("1_a.down.sql", "DROP TABLE wb_m_a;");
    put("3_c.sql", "INSERT INTO wb_m_a VALUES (3);");
    assert_eq!(states(s, &dir), ["1_a waiting", "3_c waiting"], "{kind:?}");
    assert!(!there(s, "workbench_migrations"), "looking makes nothing");
    let all: Vec<String> = vec!["1_a".into(), "3_c".into()];
    let out = apply(s, kind, &dir, &all).unwrap();
    assert!(out.error.is_none() && (out.done, out.of) == (3, 3), "{kind:?}: {out:?}");
    assert_eq!(states(s, &dir), ["1_a applied", "3_c applied"], "{kind:?}");
    assert!(apply(s, kind, &dir, &all).unwrap_err().message.contains("already"));
    // One that comes late, and fails in its middle: the later is not begun.
    put("2_b.sql", "INSERT INTO wb_m_a VALUES (2); INSERT INTO wb_m_a VALUES (1);");
    put("4_d.sql", "INSERT INTO wb_m_a VALUES (4)");
    assert_eq!(states(s, &dir)[1], "2_b waiting late");
    let out = apply(s, kind, &dir, &["2_b".into(), "4_d".into()]).unwrap();
    assert!(out.at.as_ref().unwrap().starts_with("2_b: INSERT"), "{kind:?}: {out:?}");
    let whole = rules.together;
    assert_eq!(out.done, if whole { 0 } else { 1 }, "{kind:?}: {out:?}");
    assert_eq!(states(s, &dir)[1..], ["2_b waiting late", "3_c applied", "4_d waiting"], "{kind:?}");
    assert_eq!(s.txn(), Txn::Idle, "{kind:?}");
    // Noted without being run; a file changed since; one that is gone.
    let out = have(s, kind, &dir, &["2_b".into(), "4_d".into()]).unwrap();
    assert!(out.error.is_none(), "{kind:?}: {out:?}");
    put("3_c.sql", "-- other\n");
    std::fs::remove_file(dir.join("2_b.sql")).unwrap();
    assert_eq!(states(s, &dir), ["1_a applied", "2_b missing", "3_c changed", "4_d applied"], "{kind:?}");
    assert!(back(s, kind, &dir, "1_a").unwrap_err().message.contains("only the last"));
    have(s, kind, &dir, &["3_c".into()]).unwrap();
    assert_eq!(states(s, &dir)[2], "3_c applied");
    if whole {
        put("5_e.sql", "BEGIN; SELECT 1; COMMIT;");
        assert!(apply(s, kind, &dir, &["5_e".into()]).unwrap_err().message.contains("one transaction"));
    }
    // The way back.
    quietly(s);
    apply(s, kind, &dir, &["1_a".into()]).unwrap();
    let out = back(s, kind, &dir, "1_a").unwrap();
    assert!(out.error.is_none() && out.of == 1, "{kind:?}: {out:?}");
    assert!(!there(s, "wb_m_a"));
    assert_eq!(states(s, &dir)[0], "1_a waiting", "{kind:?}");
    quietly(s);
    let _ = std::fs::remove_dir_all(&dir);
}
