// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! A server looked after: every question is answered, roles are made,
//! given rights and dropped, sessions that wait found and ended. nucleus,
//! and the databases of `WORKBENCH_TEST_DESIGN` (see `design.rs`).

use std::path::PathBuf;

use arrow_array::RecordBatch;
use arrow_schema::SchemaRef;
use wb_core::admin::{ACTIVITY, COSTS, Change, GRANTS, ROLES, TELLS, statements};
use wb_core::design::Kind;
use wb_core::driver::*;
use wb_core::format;
use wb_core::jdbc::Jdbc;
use wb_core::library::Library;
use wb_core::nucleus::Nucleus;
use wb_core::store::ColumnInfo;

#[derive(Default)]
struct All {
    names: Vec<String>,
    rows: Vec<Vec<String>>,
}

impl Sink for All {
    fn columns(&mut self, _: SchemaRef, c: Vec<ColumnInfo>) -> Result<(), Failure> {
        self.names = c.into_iter().map(|c| c.name.to_lowercase()).collect();
        Ok(())
    }
    fn batch(&mut self, b: RecordBatch) -> Result<Flow, Failure> {
        for r in 0..b.num_rows() {
            self.rows.push(
                b.columns()
                    .iter()
                    .map(|a| {
                        let mut s = String::new();
                        if !arrow_array::Array::is_null(a, r) {
                            format::cell(&mut s, a, r, usize::MAX);
                        }
                        s
                    })
                    .collect(),
            );
        }
        Ok(Flow::More)
    }
}

fn ask(s: &mut dyn Session, sql: &str) -> All {
    let mut a = All::default();
    s.run(sql, &mut a).unwrap_or_else(|e| panic!("{sql}: {}", e.message));
    a
}

fn change(s: &mut dyn Session, kind: Kind, json: serde_json::Value) {
    let c: Change = serde_json::from_value(json).unwrap();
    for step in statements(kind, &c).unwrap() {
        ask(s, &step.sql);
    }
}

fn looked_after(s: &mut dyn Session, kind: Kind) {
    let a = s.caps().admin.unwrap();
    let load = ask(s, a.load);
    for m in &a.measures {
        let known = load.rows.iter().any(|r| r[0].eq_ignore_ascii_case(m.key) && r[1].parse::<f64>().is_ok());
        assert!(known || m.key == "nucleus_logins_locked_total", "{kind:?}: {} in {:?}", m.key, load.rows);
    }
    let sessions = ask(s, a.activity);
    assert_eq!(sessions.names, ACTIVITY, "{kind:?}");
    for l in &a.lists {
        ask(s, l.sql);
    }
    // Needs an extension the server may not have.
    let has = kind != Kind::Postgres
        || !ask(s, "SELECT 1 FROM pg_extension WHERE extname = 'pg_stat_statements'").rows.is_empty();
    if has {
        let costs = ask(s, a.costs.sql);
        assert_eq!(costs.names, COSTS, "{kind:?}");
        // MariaDB does not count them unless it is told to.
        if kind != Kind::Mariadb {
            assert!(!costs.rows.is_empty(), "{kind:?}");
            assert!(costs.rows.iter().all(|r| r[2].parse::<f64>().is_ok() && r[6].parse::<f64>().is_ok()));
        }
    }

    let (role, user) = match kind {
        Kind::Mysql => ("wb_readers@%", "wb'user@%"),
        Kind::Mariadb => ("wb_readers", "wb'user@%"),
        _ => ("wb_readers", "wb'user"),
    };
    let find = |s: &mut dyn Session, name: &str| {
        let r = ask(s, a.roles);
        assert_eq!(r.names, ROLES, "{kind:?}");
        r.rows.into_iter().find(|r| r[0] == name)
    };
    for (n, login) in [(user, true), (role, false)] {
        if find(s, n).is_some() {
            change(s, kind, serde_json::json!({"what": "drop", "name": n, "account": login}));
        }
    }
    _ = s.run("DROP TABLE wb_seen", &mut All::default());
    ask(s, "CREATE TABLE wb_seen (id int)");
    change(s, kind, serde_json::json!({"what": "create", "name": role}));
    change(
        s,
        kind,
        serde_json::json!({"what": "create", "name": user, "login": true, "password": "Wb'1\\pass-word"}),
    );
    change(s, kind, serde_json::json!({"what": "join", "role": role, "member": user}));
    let u = find(s, user).unwrap();
    assert!(["true", "1"].contains(&u[1].as_str()), "{kind:?} logs in: {u:?}");
    assert!(u[7].contains(role), "{kind:?} member: {u:?}");
    let schema = match kind {
        Kind::Mysql | Kind::Mariadb => ask(s, "SELECT DATABASE()").rows[0][0].clone(),
        Kind::Sqlserver => "dbo".into(),
        Kind::Oracle => ask(s, "SELECT USER FROM dual").rows[0][0].clone(),
        _ => "public".into(),
    };
    let table = if kind == Kind::Oracle { "WB_SEEN" } else { "wb_seen" };
    let give = |what: &str| serde_json::json!({"what": what, "name": role, "privileges": ["SELECT", "INSERT"], "schema": schema, "table": table});
    change(s, kind, give("grant"));
    let g = ask(s, &kind.grants(role));
    assert_eq!(g.names, GRANTS, "{kind:?}");
    let has = |g: &All, p: &str| g.rows.iter().any(|r| r[1].to_lowercase().contains("wb_seen") && r[2] == p);
    assert!(has(&g, "SELECT") && has(&g, "INSERT"), "{kind:?}: {:?}", g.rows);
    change(s, kind, give("revoke"));
    let g = ask(s, &kind.grants(role));
    assert!(!has(&g, "SELECT"), "{kind:?}: {:?}", g.rows);
    change(s, kind, serde_json::json!({"what": "alter", "name": user, "login": false}));
    assert!(!["true", "1"].contains(&find(s, user).unwrap()[1].as_str()), "{kind:?}");
    change(s, kind, serde_json::json!({"what": "leave", "role": role, "member": user}));
    ask(s, "DROP TABLE wb_seen");
    if matches!(kind, Kind::Postgres | Kind::Nucleus) {
        ask(s, "REVOKE USAGE ON SCHEMA public FROM wb_readers");
    }
    change(s, kind, serde_json::json!({"what": "drop", "name": user, "account": true}));
    change(s, kind, serde_json::json!({"what": "drop", "name": role}));
    assert!(find(s, user).is_none() && find(s, role).is_none(), "{kind:?}");
}

/// One holds a row, another waits for it: found, and let go.
fn who_waits(open: &dyn Fn() -> Box<dyn Session>, kind: Kind) {
    let a = kind.admin();
    let mut s = open();
    _ = s.run("DROP TABLE wb_held", &mut All::default());
    ask(&mut *s, "CREATE TABLE wb_held (id int, n int)");
    ask(&mut *s, "INSERT INTO wb_held VALUES (1, 0)");
    let mut holder = open();
    ask(&mut *holder, if kind == Kind::Sqlserver { "BEGIN TRANSACTION" } else { "BEGIN" });
    ask(&mut *holder, "UPDATE wb_held SET n = 1 WHERE id = 1");
    let mut waiter = open();
    let waits = std::thread::spawn(move || {
        waiter.run("UPDATE wb_held SET n = 2 WHERE id = 1", &mut All::default()).is_ok()
    });
    let from = std::time::Instant::now();
    let row = loop {
        let l = ask(&mut *s, a.activity);
        if let Some(r) = l.rows.into_iter().find(|r| !r[9].is_empty() && r[11].contains("wb_held")) {
            break r;
        }
        assert!(from.elapsed().as_secs() < 20, "{kind:?}: nobody waits");
        std::thread::sleep(std::time::Duration::from_millis(100));
    };
    // SQL Server tells it with its values taken out.
    let part = if kind == Kind::Sqlserver { "UPDATE [wb_held]" } else { "SET n = 2" };
    assert!(row[11].contains(part), "{kind:?}: {row:?}");
    ask(&mut *s, &kind.end(&row[9]).unwrap());
    assert!(waits.join().unwrap(), "{kind:?}: it went on once the other was ended");
    assert_eq!(ask(&mut *s, "SELECT n FROM wb_held").rows, [["2"]], "{kind:?}: the ended one was undone");
    ask(&mut *s, "DROP TABLE wb_held");
}

#[test]
fn nucleus() {
    let dir = std::env::temp_dir().join(format!("wb-admin-{}", std::process::id()));
    let mut s = Nucleus::local(dir.to_str().unwrap(), "").unwrap();
    looked_after(&mut s, Kind::Nucleus);
    drop(s);
    _ = std::fs::remove_dir_all(dir);
}

/// A server that runs; since 0.4.8 it tells what its sessions run.
#[test]
fn a_nucleus_server() {
    let Ok(program) = std::env::var("WORKBENCH_TEST_NUCLEUS") else { return };
    let dir = std::env::temp_dir().join(format!("wb-admin-server-{}", std::process::id()));
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let mut child = std::process::Command::new(program)
        .args(["server", dir.to_str().unwrap(), "--listen", &format!("127.0.0.1:{port}")])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let open = || {
        let t = Target::Nucleus {
            host: "127.0.0.1".into(),
            port,
            user: "nucleus".into(),
            password: Some("nucleus".into()),
            database: "nucleus".into(),
            tls: None,
            files: Default::default(),
            ssh: None,
        };
        wb_core::connect(&t, &dir)
    };
    let from = std::time::Instant::now();
    let mut s = loop {
        match open() {
            Ok(s) => break s,
            Err(e) => assert!(from.elapsed().as_secs() < 20, "{}", e.message),
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    };
    looked_after(&mut *s, Kind::Nucleus);
    s.run(TELLS, &mut All::default()).expect("WORKBENCH_TEST_NUCLEUS is 0.4.8 or newer");
    {
        let a = Kind::Nucleus.admin().telling();
        let mut other = open().unwrap();
        let long = "SELECT count(*) FROM generate_series(1, 100000000000)";
        let find = |s: &mut dyn Session| {
            let from = std::time::Instant::now();
            loop {
                let l = ask(s, a.activity);
                assert_eq!(l.names, ACTIVITY);
                assert_eq!(l.rows.iter().filter(|r| r[10] == "true").count(), 1, "one is this one");
                if let Some(r) = l.rows.into_iter().find(|r| r[5] == "active" && r[11] == long) {
                    break r[0].clone();
                }
                assert!(from.elapsed().as_secs() < 20, "it is not shown");
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
        };
        for end in [false, true] {
            let runs = std::thread::spawn(move || {
                let why = other.run(long, &mut All::default()).err().map(|e| e.message);
                let after = other.run("SELECT 1", &mut All::default()).is_ok();
                (other, why, after)
            });
            let id = find(&mut *s);
            ask(&mut *s, &if end { Kind::Nucleus.end(&id) } else { Kind::Nucleus.cancel(&id) }.unwrap());
            let (o, why, after) = runs.join().unwrap();
            other = o;
            assert!(why.is_some() && after != end, "{end} {why:?} {after}");
        }
    }
    drop(s);
    _ = child.kill();
    _ = child.wait();
    _ = std::fs::remove_dir_all(dir);
}

#[test]
fn others() {
    let all = std::env::var("WORKBENCH_TEST_DESIGN").unwrap_or_default();
    for one in all.split_whitespace() {
        let p: Vec<&str> = one.split('|').collect();
        let root = std::env::temp_dir().join(format!("wb-admin-lib-{}", std::process::id()));
        let library = Library::open(&root).unwrap();
        let driver = library.add(&[PathBuf::from(p[0])], None).unwrap();
        let open = || -> Box<dyn Session> {
            Box::new(Jdbc::connect(&library, &driver.id, p[1], p[2], p[3]).unwrap())
        };
        let mut s = open();
        let kind = s.caps().design.unwrap().kind;
        looked_after(&mut *s, kind);
        who_waits(&open, kind);
        _ = std::fs::remove_dir_all(root);
    }
}
