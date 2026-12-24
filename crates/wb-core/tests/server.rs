// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! Against a nucleus server of its own: `WORKBENCH_TEST_NUCLEUS` is the
//! program; without it nothing is tested here.

use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use arrow_array::RecordBatch;
use arrow_schema::SchemaRef;
use serde_json::json;
use wb_core::driver::*;
use wb_core::store::ColumnInfo;

struct Server(Child, std::path::PathBuf);

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
        let _ = std::fs::remove_dir_all(&self.1);
    }
}

struct Nowhere(usize);

impl Sink for Nowhere {
    fn columns(&mut self, _: SchemaRef, _: Vec<ColumnInfo>) -> Result<(), Failure> {
        Ok(())
    }
    fn batch(&mut self, b: RecordBatch) -> Result<Flow, Failure> {
        self.0 += b.num_rows();
        Ok(Flow::More)
    }
}

fn run(s: &mut Box<dyn Session>, sql: &str) -> usize {
    let mut n = Nowhere(0);
    s.run(sql, &mut n).unwrap_or_else(|e| panic!("{sql}: {}", e.message));
    n.0
}

/// An authority, and a certificate of its for `name`: PEM.
fn authority() -> (rcgen::CertifiedIssuer<'static, rcgen::KeyPair>, String) {
    let mut p = rcgen::CertificateParams::new(Vec::new()).unwrap();
    p.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
    let ca = rcgen::CertifiedIssuer::self_signed(p, rcgen::KeyPair::generate().unwrap()).unwrap();
    let pem = ca.pem();
    (ca, pem)
}

#[test]
fn certificates_and_branches() {
    let Ok(program) = std::env::var("WORKBENCH_TEST_NUCLEUS") else {
        eprintln!("skipped: WORKBENCH_TEST_NUCLEUS is not set");
        return;
    };
    let dir = std::env::temp_dir().join(format!("wb-server-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = |name: &str, text: &str| {
        let p = dir.join(name);
        std::fs::write(&p, text).unwrap();
        p.to_str().unwrap().to_string()
    };
    let (ca, ca_pem) = authority();
    let issue = |cn: &str| {
        let mut p = rcgen::CertificateParams::new(vec!["localhost".to_string()]).unwrap();
        p.distinguished_name.push(rcgen::DnType::CommonName, cn);
        let key = rcgen::KeyPair::generate().unwrap();
        (p.signed_by(&key, &ca).unwrap().pem(), key.serialize_pem())
    };
    let (server, server_key) = issue("server");
    let (client, client_key) = issue("nucleus");
    let ca = file("ca", &ca_pem);
    let other = file("other", &authority().1);
    let (certificate, key) = (file("client", &client), file("client-key", &client_key));
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let child = Command::new(program)
        .arg("server")
        .arg(dir.join("db"))
        .args(["--listen", &format!("127.0.0.1:{port}")])
        .args(["--tls-cert", &file("server", &server), "--tls-key", &file("server-key", &server_key)])
        .args(["--tls-client-ca", &ca])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let _server = Server(child, dir.clone());
    let from = Instant::now();
    while std::net::TcpStream::connect(("127.0.0.1", port)).is_err() {
        assert!(from.elapsed() < Duration::from_secs(20), "the server did not start");
        std::thread::sleep(Duration::from_millis(50));
    }

    let connect = |more: serde_json::Value| {
        let mut t = json!({"driver": "nucleus", "host": "localhost", "port": port, "user": "nucleus"});
        t.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        wb_core::connect(&serde_json::from_value(t).unwrap(), &dir)
    };
    let refused = |more| connect(more).err().expect("refused").message;

    // The server is checked, and the password over TLS is bound to it.
    let mut s = connect(json!({"password": "nucleus", "ca": ca})).unwrap();
    assert_eq!(run(&mut s, "SELECT * FROM generate_series(1, 100000)"), 100_000);
    assert!(refused(json!({"password": "nucleus", "ca": other})).contains("TLS with localhost"));
    assert!(refused(json!({"password": "nucleus", "tls": true})).contains("TLS with localhost"));
    refused(json!({"password": "wrong", "ca": ca}));
    // A certificate instead of a password.
    refused(json!({"ca": ca}));
    let shown = json!({"ca": ca, "certificate": certificate, "key": key});
    connect(shown.clone()).unwrap();
    assert!(refused(json!({"ca": ca, "certificate": certificate})).contains("private key"));
    assert!(refused(json!({"ca": "/no/such/file"})).contains("/no/such/file"));
    // Without TLS, for a server on this machine.
    connect(json!({"password": "nucleus"})).unwrap();

    // Stopped while it computes, TLS or not, by a server that can be told;
    // the session goes on, and can still be broken.
    for more in [shown.clone(), json!({"password": "nucleus"})] {
        let mut s = connect(more).unwrap();
        let aim = s.canceller();
        assert_eq!(aim.is_some(), s.caps().cancel);
        let Some(aim) = aim else {
            eprintln!("this server cannot be told to stop a statement");
            continue;
        };
        assert!(aim().is_none(), "nothing runs");
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(200));
            aim().expect("it runs")();
        });
        let e = s
            .run("SELECT count(*) FROM generate_series(1, 100000000000) a", &mut Nowhere(0))
            .expect_err("stopped");
        assert_eq!((e.code.as_str(), e.lost), ("57014", false), "{e:?}");
        assert_eq!(run(&mut s, "SELECT 1"), 1);
        let b = s.breaker().expect("a breaker");
        b();
        assert!(s.run("SELECT 1", &mut Nowhere(0)).expect_err("broken").lost);
    }

    // Left in the middle of a statement: the server does not go on with it.
    if s.caps().cancel {
        use wb_core::session::{Conn, Limits, Phase};
        let t = json!({"driver": "nucleus", "host": "localhost", "port": port, "user": "nucleus", "password": "nucleus"});
        let (t, d): (Target, _) = (serde_json::from_value(t).unwrap(), dir.clone());
        let c = Conn::open(
            Box::new(move || wb_core::connect(&t, &d)),
            Limits { spill: dir.clone(), memory: 1 << 20 },
        );
        let sessions = "SELECT * FROM nc_catalog.sessions";
        let before = run(&mut s, sessions);
        let r = c.run("SELECT count(*) FROM generate_series(1, 100000000000)", 0);
        let from = Instant::now();
        while r.status().phase != Phase::Waiting || run(&mut s, sessions) == before {
            assert!(from.elapsed() < Duration::from_secs(10), "it does not run");
            std::thread::sleep(Duration::from_millis(20));
        }
        std::thread::sleep(Duration::from_millis(100));
        drop(c);
        assert!(r.status().phase.over(), "nobody waits for it");
        let from = Instant::now();
        while run(&mut s, sessions) > before {
            assert!(from.elapsed() < Duration::from_secs(5), "the server goes on");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    // Broken from outside while it waits, TLS or not.
    for more in [shown.clone(), json!({"password": "nucleus"})] {
        let mut s = connect(more).unwrap();
        let b = s.breaker().expect("a breaker");
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(200));
            b();
        });
        let e = s
            .run("SELECT count(*) FROM generate_series(1, 100000000000) a", &mut Nowhere(0))
            .expect_err("broken");
        assert!(e.lost, "{e:?}");
    }

    // A branch: listed, opened, and its writes its own.
    run(&mut s, "CREATE TABLE t (id int PRIMARY KEY)");
    run(&mut s, "CREATE BRANCH experiment");
    let c = s.catalog().unwrap();
    assert_eq!((c.branches, c.branch.as_str()), (vec!["main".into(), "experiment".into()], "main"));
    let mut b = connect(json!({"password": "nucleus", "database": "experiment"})).unwrap();
    assert_eq!(b.catalog().unwrap().branch, "experiment");
    run(&mut b, "INSERT INTO t VALUES (1)");
    assert_eq!((run(&mut b, "SELECT * FROM t"), run(&mut s, "SELECT * FROM t")), (1, 0));

    // What the menus offer runs.
    let caps = s.caps();
    for v in &caps.views {
        run(&mut s, v.sql);
    }
    for word in [caps.explain, caps.measure] {
        assert!(run(&mut s, &format!("{} SELECT * FROM t", word.unwrap())) > 0);
    }
}
