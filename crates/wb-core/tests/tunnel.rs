// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! Through an SSH server of its own, to a nucleus server
//! (`WORKBENCH_TEST_NUCLEUS`) and the databases of `WORKBENCH_TEST_DESIGN`.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use arrow_array::RecordBatch;
use arrow_schema::SchemaRef;
use russh::keys::{Algorithm, HashAlg, PrivateKey, PublicKey};
use russh::server::{Auth, ChannelOpenHandle, Msg, Server as _, Session as Ses, VerifiedPublicKey};
use russh::{Channel, server};
use tokio::net::{TcpListener, TcpStream};
use wb_core::driver::*;
use wb_core::library::Library;
use wb_core::store::{ColumnInfo, ResultSet};
use wb_core::tunnel::{self, Ssh};

#[derive(Clone)]
struct Gate {
    key: PublicKey,
    led: Arc<AtomicUsize>,
}

impl server::Server for Gate {
    type Handler = Self;
    fn new_client(&mut self, _: Option<std::net::SocketAddr>) -> Self {
        self.clone()
    }
}

impl server::Handler for Gate {
    type Error = russh::Error;

    async fn auth_password(&mut self, user: &str, password: &str) -> Result<Auth, Self::Error> {
        Ok(if (user, password) == ("anna", "right") { Auth::Accept } else { Auth::reject() })
    }

    async fn auth_publickey(&mut self, user: &str, key: VerifiedPublicKey<'_>) -> Result<Auth, Self::Error> {
        let fine = user == "anna" && key.public_key.key_data() == self.key.key_data();
        Ok(if fine { Auth::Accept } else { Auth::reject() })
    }

    async fn channel_open_direct_tcpip(
        &mut self,
        channel: Channel<Msg>,
        host: &str,
        port: u32,
        _: &str,
        _: u32,
        reply: ChannelOpenHandle,
        _: &mut Ses,
    ) -> Result<(), Self::Error> {
        // A name only this server knows.
        let host = if host == "db.inside" { "127.0.0.1" } else { host };
        let Ok(mut tcp) = TcpStream::connect((host, port as u16)).await else { return Ok(()) };
        self.led.fetch_add(1, Ordering::Relaxed);
        reply.accept().await;
        tokio::spawn(async move {
            let _ = tokio::io::copy_bidirectional(&mut tcp, &mut channel.into_stream()).await;
        });
        Ok(())
    }
}

/// Runs until the runtime given is dropped.
fn gate(host: PrivateKey, key: PublicKey, port: u16) -> (tokio::runtime::Runtime, u16, Arc<AtomicUsize>) {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let led = Arc::<AtomicUsize>::default();
    let mut g = Gate { key, led: Arc::clone(&led) };
    let l = rt.block_on(TcpListener::bind(("127.0.0.1", port))).unwrap();
    let port = l.local_addr().unwrap().port();
    let mut config = server::Config::default();
    config.keys = vec![host];
    config.auth_rejection_time = Duration::from_millis(10);
    rt.spawn(async move { g.run_on_socket(Arc::new(config), &l).await });
    (rt, port, led)
}

struct First(Option<Arc<ResultSet>>);

impl Sink for First {
    fn columns(&mut self, s: SchemaRef, c: Vec<ColumnInfo>) -> Result<(), Failure> {
        self.0 = Some(ResultSet::new(s, c, 1 << 20, std::env::temp_dir().join("wb-tunnel-unused")));
        Ok(())
    }
    fn batch(&mut self, b: RecordBatch) -> Result<Flow, Failure> {
        self.0.as_ref().unwrap().push(b).unwrap();
        Ok(Flow::More)
    }
}

fn first(s: &mut dyn Session, sql: &str) -> Result<String, Failure> {
    let mut f = First(None);
    s.run(sql, &mut f)?;
    Ok(f.0.and_then(|r| r.value(0, 0).unwrap()).unwrap_or_default())
}

fn nucleus(port: u16, ssh: &Ssh, data: &Path) -> Result<Box<dyn Session>, Failure> {
    let t = Target::Nucleus {
        host: "db.inside".into(),
        port,
        user: "nucleus".into(),
        password: Some("nucleus".into()),
        database: "nucleus".into(),
        tls: Some(false),
        files: Certificates::default(),
        ssh: Some(ssh.clone()),
    };
    wb_core::connect(&t, data)
}

#[test]
fn databases_behind_a_server() {
    let Ok(program) = std::env::var("WORKBENCH_TEST_NUCLEUS") else {
        eprintln!("skipped: WORKBENCH_TEST_NUCLEUS is not set");
        return;
    };
    let dir = std::env::temp_dir().join(format!("wb-tunnel-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // Nothing of the user's own: neither the servers known nor the agent.
    // SAFETY: the only test here, and no other thread yet.
    unsafe {
        std::env::set_var("HOME", &dir);
        std::env::set_var("USERPROFILE", &dir);
        std::env::remove_var("SSH_AUTH_SOCK");
    }
    let make = || PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519).unwrap();
    let (host, mine) = (make(), make());
    let print = host.public_key().fingerprint(HashAlg::Sha256).to_string();
    let file = dir.join("mine");
    let locked = mine.encrypt(&mut rand::rng(), "opens").unwrap();
    std::fs::write(&file, locked.to_openssh(Default::default()).unwrap().as_bytes()).unwrap();
    let (rt, port, led) = gate(host, mine.public_key().clone(), 0);

    let db = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let mut server = std::process::Command::new(program)
        .args(["server", dir.join("db").to_str().unwrap(), "--listen", &format!("127.0.0.1:{db}")])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let from = Instant::now();
    while std::net::TcpStream::connect(("127.0.0.1", db)).is_err() {
        assert!(from.elapsed().as_secs() < 20);
        std::thread::sleep(Duration::from_millis(50));
    }

    let mut ssh = Ssh {
        host: "127.0.0.1".into(),
        port,
        user: "anna".into(),
        secret: Some("right".into()),
        ..Ssh::default()
    };
    // Not known: refused before the password is sent, then trusted.
    let no = |r: Result<Box<dyn Session>, Failure>| r.err().expect("refused");
    let e = no(nucleus(db, &ssh, &dir));
    assert_eq!((&*e.code, e.hint.as_deref(), e.lost), (tunnel::UNKNOWN, Some(&*print), true));
    assert!(tunnel::trust(&dir, "127.0.0.1", port, "SHA256:other").is_err());
    tunnel::trust(&dir, "127.0.0.1", port, &print).unwrap();
    let mut s = nucleus(db, &ssh, &dir).unwrap_or_else(|e| panic!("{}", e.message));
    assert_eq!(first(&mut *s, "SELECT count(*) FROM generate_series(1, 300000)").unwrap(), "300000");
    assert!(led.load(Ordering::Relaxed) >= 2);
    // Stopped through it too, by a connection of its own.
    let aim = s.canceller().expect("can be stopped");
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(300));
        aim().expect("it runs")();
    });
    let from = Instant::now();
    assert!(first(&mut *s, "SELECT count(*) FROM generate_series(1, 100000000000)").is_err());
    assert!(from.elapsed().as_secs() < 10);
    assert_eq!(first(&mut *s, "SELECT 1").unwrap(), "1");

    // With the key, and what is wrong told.
    ssh.key = Some(file.to_str().unwrap().into());
    let e = no(nucleus(db, &ssh, &dir));
    assert!(e.message.contains("is its password right"), "{}", e.message);
    ssh.secret = Some("opens".into());
    drop(nucleus(db, &ssh, &dir).unwrap_or_else(|e| panic!("{}", e.message)));
    ssh = Ssh { key: None, secret: Some("wrong".into()), ..ssh };
    assert!(no(nucleus(db, &ssh, &dir)).message.contains("password is wrong"));
    ssh.secret = Some("right".into());
    let e = no(nucleus(1, &ssh, &dir));
    assert!(e.message.contains("cannot reach db.inside:1"), "{}", e.message);

    for one in std::env::var("WORKBENCH_TEST_DESIGN").unwrap_or_default().split_whitespace() {
        let p: Vec<&str> = one.split('|').collect();
        let library = Library::open(&dir).unwrap();
        let driver = library.add(&[p[0].into()], None).unwrap();
        let t = Target::Jdbc {
            id: driver.id,
            url: p[1].replace("127.0.0.1", "db.inside"),
            user: p[2].into(),
            password: p[3].into(),
            ssh: Some(ssh.clone()),
        };
        let mut s = wb_core::connect(&t, &dir).unwrap_or_else(|e| panic!("{one}: {}", e.message));
        assert_eq!(first(&mut *s, "SELECT 41 + 1").unwrap(), "42", "{one}");
    }

    // The SSH server is gone: told, not waited for.
    rt.shutdown_timeout(Duration::from_secs(1));
    let from = Instant::now();
    assert!(first(&mut *s, "SELECT 1").unwrap_err().lost);
    assert!(from.elapsed().as_secs() < 5);
    drop(s);
    // Another in its place.
    let (_rt, ..) = gate(make(), mine.public_key().clone(), port);
    let e = no(nucleus(db, &ssh, &dir));
    assert!(e.message.contains("another key than before") && e.code.is_empty(), "{}", e.message);

    let _ = server.kill();
    let _ = server.wait();
    let _ = std::fs::remove_dir_all(dir);
}
