// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! A server's databases, made, let into, changed and dropped, on those of
//! `WORKBENCH_TEST_DESIGN` as in `design.rs`.

use std::path::PathBuf;
use std::process::Stdio;

use wb_core::databases::{self, Change, Database};
use wb_core::design;
use wb_core::driver::*;
use wb_core::jdbc::Jdbc;
use wb_core::library::Library;
use wb_core::nucleus::Nucleus;

struct Nowhere;
impl Sink for Nowhere {
    fn columns(
        &mut self,
        _: arrow_schema::SchemaRef,
        _: Vec<wb_core::store::ColumnInfo>,
    ) -> Result<(), Failure> {
        Ok(())
    }
    fn batch(&mut self, _: arrow_array::RecordBatch) -> Result<Flow, Failure> {
        Ok(Flow::More)
    }
}

#[test]
fn everywhere() {
    let all = std::env::var("WORKBENCH_TEST_DESIGN").unwrap_or_default();
    std::thread::scope(|scope| {
        for (i, one) in all.split_whitespace().enumerate() {
            let p: Vec<String> = one.split('|').map(Into::into).collect();
            scope.spawn(move || {
                let data = std::env::temp_dir().join(format!("wb-databases-{}-{i}", std::process::id()));
                let library = Library::open(&data).unwrap();
                let id = library.add(&[PathBuf::from(&p[0])], None).unwrap().id;
                let open = |url: &str, user: &str, pass: &str| Jdbc::connect(&library, &id, url, user, pass);
                works(&mut open(&p[1], &p[2], &p[3]).unwrap(), &|db, user, pass| {
                    let url = databases::beside(&p[1], db).unwrap();
                    let user = if user.is_empty() { (&*p[2], &*p[3]) } else { (user, pass) };
                    open(&url, user.0, user.1).map(|_| ())
                });
                _ = std::fs::remove_dir_all(data);
            });
        }
    });
}

type Enter<'a> = &'a dyn Fn(&str, &str, &str) -> Result<(), Failure>;

fn works(s: &mut dyn Session, enter: Enter) {
    let kind = s.caps().design.unwrap().kind;
    let Some(can) = databases::abilities(kind) else { return };
    let change = |s: &mut dyn Session, c: serde_json::Value| {
        let c: Change = serde_json::from_value(c).unwrap();
        for step in databases::statements(kind, &c).unwrap() {
            s.run(&step.sql, &mut Nowhere).unwrap_or_else(|e| panic!("{kind:?} {}: {e:?}", step.sql));
        }
    };
    let find = |s: &mut dyn Session, n: &str| -> Option<Database> {
        databases::list(s, kind).unwrap().into_iter().find(|d| d.name == n)
    };
    let (one, two) = ("wbx Első", "wbx two");
    for n in [one, two] {
        if find(s, n).is_some() {
            change(s, serde_json::json!({ "what": "drop", "name": n, "force": true }));
        }
    }
    assert!(!can.apart || databases::list(s, kind).unwrap().iter().filter(|d| d.current).count() == 1);
    if !can.enter {
        change(s, serde_json::json!({ "what": "make", "name": one }));
        let made = find(s, one).unwrap();
        assert!(made.enter && made.bytes == Some(0), "{kind:?}: {made:?}");
        assert!(databases::entries(s, kind, one).unwrap().is_empty());
        change(s, serde_json::json!({ "what": "drop", "name": one }));
        assert!(find(s, one).is_none());
        return;
    }
    for r in ["wbx_in", "wbx_out"] {
        _ = s.run(&format!("DROP ROLE {r}"), &mut Nowhere);
        s.run(&format!("CREATE ROLE {r} LOGIN PASSWORD 'wbx'"), &mut Nowhere).unwrap();
    }
    change(s, serde_json::json!({ "what": "make", "name": one, "limit": 5, "only": ["wbx_in"] }));
    let made = find(s, one).unwrap();
    assert!(made.enter && !made.current && made.limit == Some(5), "{made:?}");
    // nucleus tells neither.
    let told = made.bytes > Some(0) && made.connections == Some(0) || kind == design::Kind::Nucleus;
    assert!(told && !made.owner.is_empty(), "{made:?}");
    let told = databases::entries(s, kind, one).unwrap();
    // On nucleus everybody may have temporary tables, once let in.
    let told: Vec<_> = told.into_iter().filter(|e| e.connect || e.create).collect();
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(told[0].role == "wbx_in" && !told[0].create, "{told:?}");
    enter(one, "wbx_in", "wbx").unwrap();
    let e = enter(one, "wbx_out", "wbx").unwrap_err();
    // nucleus does not tell a stranger that it is there.
    assert!(e.message.contains("CONNECT") || matches!(&*e.code, "42501" | "3D000"), "{e:?}");

    // Everybody again; one taken out gains nothing by that alone.
    change(
        s,
        serde_json::json!({ "what": "enter", "name": one, "role": "", "give": ["connect", "temporary"] }),
    );
    change(
        s,
        serde_json::json!({ "what": "enter", "name": one, "role": "wbx_in", "give": ["create"], "take": ["connect"] }),
    );
    let told = databases::entries(s, kind, one).unwrap();
    assert!(told.iter().any(|e| e.role.is_empty() && e.connect && e.temporary), "{told:?}");
    assert!(told.iter().any(|e| e.role == "wbx_in" && !e.connect && e.create), "{told:?}");
    enter(one, "wbx_out", "wbx").unwrap();

    change(
        s,
        serde_json::json!({ "what": "alter", "name": one, "rename": two, "owner": "wbx_in", "limit": { "most": null } }),
    );
    assert!(find(s, one).is_none());
    let made = find(s, two).unwrap();
    assert_eq!((&*made.owner, made.limit), ("wbx_in", None), "{made:?}");
    change(s, serde_json::json!({ "what": "drop", "name": two, "force": true }));
    assert!(find(s, two).is_none());
    for r in ["wbx_in", "wbx_out"] {
        s.run(&format!("DROP ROLE {r}"), &mut Nowhere).unwrap();
    }
}

/// A server of its own: with an administrator, as only then others log in too.
#[test]
fn nucleus() {
    let Ok(program) = std::env::var("WORKBENCH_TEST_NUCLEUS") else { return };
    let dir = std::env::temp_dir().join(format!("wb-databases-nucleus-{}", std::process::id()));
    let run = |args: &[&str]| {
        let mut c = std::process::Command::new(&program);
        c.args(args).env("NUCLEUS_PASSWORD", "wbx-Pass-1");
        c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap()
    };
    let at = dir.to_str().unwrap();
    assert!(run(&["init", at, "--user", "boss"]).wait().unwrap().success());
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let mut server = run(&["server", at, "--listen", &format!("127.0.0.1:{port}")]);
    let open = |database: &str, user: &str, pass: &str| {
        let (pass, files) = (Some(pass.to_string()), Certificates::default());
        Nucleus::connect("127.0.0.1", port, user, pass, database, Some(false), &files, None)
    };
    let from = std::time::Instant::now();
    let mut s = loop {
        match open("nucleus", "boss", "wbx-Pass-1") {
            Ok(s) => break s,
            Err(e) => assert!(from.elapsed().as_secs() < 20, "{}", e.message),
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    };
    let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        works(&mut s, &|db, user, pass| {
            let (user, pass) = if user.is_empty() { ("boss", "wbx-Pass-1") } else { (user, pass) };
            open(db, user, pass).map(|_| ())
        })
    }));
    let _ = server.kill();
    let _ = server.wait();
    let _ = std::fs::remove_dir_all(&dir);
    if let Err(e) = done {
        std::panic::resume_unwind(e);
    }
}
