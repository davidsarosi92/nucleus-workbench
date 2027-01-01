// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! Simulated networks of real servers: `WORKBENCH_TEST_SIMULATED` is
//! nucleus's program; without it nothing is tested here.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use wb_core::driver::{Session, Target};
use wb_core::links;
use wb_core::network;
use wb_core::simulate::{self, Fault, Kind, State};
use wb_core::sort::Progress;

fn target(s: &State, i: usize) -> Target {
    let t = serde_json::json!({
        "driver": "nucleus", "host": "127.0.0.1", "port": s.members[i].port,
        "user": s.user, "password": s.password,
    });
    serde_json::from_value(t).unwrap()
}

fn session(s: &State, i: usize) -> Result<Box<dyn Session>, String> {
    wb_core::connect(&target(s, i), &std::env::temp_dir()).map_err(|e| e.message)
}

fn checked(s: &State) -> Vec<network::Checked> {
    let all = (0..s.members.len()).map(|i| (s.members[i].name.clone(), session(s, i))).collect();
    network::check(all, true)
}

fn texts(s: &mut dyn Session, sql: &str) -> Vec<Vec<String>> {
    links::texts(s, sql).unwrap_or_else(|e| panic!("{sql}: {}", e.message))
}

/// Whether something listens there still.
fn listens(port: u16) -> bool {
    std::net::TcpStream::connect(("127.0.0.1", port)).is_ok()
}

/// Runs it with nucleus's program and a folder of its own. There is one
/// simulated network at a time: these wait for each other, unless each is
/// run by itself.
fn with(name: &str, f: impl FnOnce(&Path, &Path)) {
    static ONE: Mutex<()> = Mutex::new(());
    struct Ends;
    impl Drop for Ends {
        fn drop(&mut self) {
            simulate::stop();
        }
    }
    let Some(program) = std::env::var_os("WORKBENCH_TEST_SIMULATED").map(PathBuf::from) else {
        eprintln!("skipped: WORKBENCH_TEST_SIMULATED is not set");
        return;
    };
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let _ends = Ends;
    let data = std::env::temp_dir().join(format!("wb-simulate-{name}-{}", std::process::id()));
    println!("nucleus {}", simulate::release(&program).unwrap());
    f(&data, &program);
    std::fs::remove_dir_all(&data).unwrap();
}

#[test]
fn a_cluster_is_broken_and_loses_nothing() {
    with("cluster", cluster);
}

#[test]
fn a_copy_takes_over() {
    with("copies", copies);
}

#[test]
fn servers_apart_are_linked() {
    with("apart", apart);
}

#[test]
fn what_was_left_behind_goes() {
    with("left", left_behind);
}

fn begin(data: &Path, program: &Path, kind: Kind, n: usize) -> State {
    let since = Instant::now();
    let s = simulate::start(data, program, kind, n, &Progress::default()).unwrap();
    println!("{kind:?} of {n}: there in {:?}, {} KB", since.elapsed(), s.bytes >> 10);
    assert_eq!(s.members.len(), n);
    assert!(s.members.iter().all(|m| m.running && m.fault.is_none()), "{s:?}");
    s
}

fn end(data: &Path, s: &State) {
    simulate::stop();
    assert!(simulate::now().is_none());
    assert!(!s.folder.exists(), "its folder is left");
    assert_eq!(std::fs::read_dir(data.join("simulated")).unwrap().count(), 0);
    // The listener ends in a thread of its own, a moment later.
    let since = Instant::now();
    while let Some(m) = s.members.iter().find(|m| listens(m.port)) {
        assert!(since.elapsed() < Duration::from_secs(5), "{m:?} still listens");
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn cluster(data: &Path, program: &Path) {
    let s = begin(data, program, Kind::Cluster, 4);
    assert!(simulate::start(data, program, Kind::Apart, 2, &Progress::default()).is_err(), "one at a time");
    let now = simulate::now().unwrap();

    let all = checked(&s);
    assert!(all.iter().all(|c| c.ok), "{all:#?}");
    for what in ["answers", "nodes", "ranges", "written", "read"] {
        assert!(all.iter().any(|c| c.what == what), "{what}: {all:#?}");
    }

    // One of four is not missed.
    now.fault(3, Some(Fault::Cut)).unwrap();
    let all = checked(&s);
    assert!(all.iter().any(|c| c.what == "answers" && !c.ok && c.server == "server 4"), "{all:#?}");
    assert!(all.iter().any(|c| c.what == "read" && c.ok), "{all:#?}");
    now.fault(3, None).unwrap();

    let every = [Fault::Stopped, Fault::Paused, Fault::Cut, Fault::Slowed];
    let r = now.trial(&every, Duration::from_secs(4), &Progress::default()).unwrap();
    println!("{r:#?}");
    assert_eq!(r.faults.len(), 4);
    assert!(r.done > 20 && r.reads > 0, "{r:#?}");
    assert!(r.wrong.is_empty() && r.lost == 0 && r.adds_up && r.behind.is_empty(), "{r:#?}");
    assert!(simulate::now().unwrap().state().members.iter().all(|m| m.running && m.fault.is_none()));

    // A node is let go: another takes what it had.
    let look = |i: usize| network::look(&mut *session(&s, i).unwrap(), Some(wb_core::design::Kind::Nucleus));
    let at = |n: &network::Node| s.members.iter().position(|m| m.addresses.contains(&n.address)).unwrap();
    let since = Instant::now();
    let goes = loop {
        let nodes = look(0).nodes;
        assert_eq!(nodes.len(), 4);
        let goes = nodes.iter().find(|n| at(n) == 3).unwrap().clone();
        let Some(driver) = nodes.iter().find(|n| n.driver).map(at) else {
            assert!(since.elapsed() < Duration::from_secs(30), "no driver: {nodes:?}");
            std::thread::sleep(Duration::from_millis(200));
            continue;
        };
        // The driver may move after it was looked up, soon after faults most
        // of all: it is refused then, nothing written, and is asked again.
        match network::take_out(&mut *session(&s, driver).unwrap(), &goes.id) {
            Ok(()) => break goes,
            Err(e) => assert!(
                e.contains("does not run the driver") && since.elapsed() < Duration::from_secs(30),
                "{e}"
            ),
        }
        std::thread::sleep(Duration::from_millis(200));
    };
    let since = Instant::now();
    loop {
        let n = look(0).nodes.into_iter().find(|n| n.id == goes.id).unwrap();
        if n.state == "gone" {
            break;
        }
        assert!(since.elapsed() < Duration::from_secs(60), "{n:?}");
        std::thread::sleep(Duration::from_millis(200));
    }
    end(data, &s);
}

fn copies(data: &Path, program: &Path) {
    let s = begin(data, program, Kind::Copies, 3);
    let all = checked(&s);
    assert!(all.iter().all(|c| c.ok), "{all:#?}");
    let seen = network::look(&mut *session(&s, 0).unwrap(), Some(wb_core::design::Kind::Nucleus));
    assert_eq!(seen.followers, 2);
    // The one that is written is lost: another takes over, and it comes back
    // as a copy.
    let now = simulate::now().unwrap();
    let r = now.trial(&[Fault::Stopped, Fault::Cut], Duration::from_secs(9), &Progress::default()).unwrap();
    println!("{r:#?}");
    assert!(r.done > 20 && r.faults.len() == 2, "{r:#?}");
    assert!(r.stood_ms < 9_000, "nobody took over: {r:#?}");
    assert!(r.wrong.is_empty() && r.adds_up && r.behind.is_empty(), "{r:#?}");
    end(data, &s);
}

fn apart(data: &Path, program: &Path) {
    let s = begin(data, program, Kind::Apart, 2);
    assert!(simulate::now().unwrap().trial(&[], Duration::ZERO, &Progress::default()).is_err());
    // One reads the other's table, joined with its own.
    let mut c = session(&s, 0).unwrap();
    let link = serde_json::json!({
        "name": "shop", "kind": "nucleus", "host": "127.0.0.1", "port": s.members[1].port,
        "database": "nucleus", "user": s.user, "password": s.password,
        "way": "attach", "schema": "public", "into": "shop",
    });
    links::make(
        &mut |sql| links::texts(&mut *c, sql),
        links::Engine::Nucleus,
        &serde_json::from_value(link).unwrap(),
    )
    .unwrap();
    let sql = "SELECT c.name, count(*) FROM customers c JOIN shop.orders o ON o.customer_id = c.id \
               GROUP BY c.name ORDER BY 1";
    assert_eq!(texts(&mut *c, sql), [["Anna Kovács", "2"], ["John Smith", "1"], ["Mia Weber", "1"]]);
    end(data, &s);
}

/// What an app that was killed leaves is removed by the next: here, servers
/// whose folder nobody holds any more.
fn left_behind(data: &Path, program: &Path) {
    let folder = data.join("simulated").join("left0behind0");
    std::fs::create_dir_all(&folder).unwrap();
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let mut child = std::process::Command::new(program)
        .arg("server")
        .arg(folder.join("s1"))
        .args(["--listen", &format!("127.0.0.1:{port}")])
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    std::fs::write(folder.join("lock"), "").unwrap();
    // This test's own process is none of them, though it is in the list.
    std::fs::write(folder.join("pids"), format!("{}\n{}\n", child.id(), std::process::id())).unwrap();
    let since = Instant::now();
    while !listens(port) {
        assert!(since.elapsed() < Duration::from_secs(20));
        std::thread::sleep(Duration::from_millis(50));
    }
    // One that is at work is left alone.
    let s = begin(data, program, Kind::Apart, 2);
    simulate::sweep(data);
    assert!(child.wait().is_ok());
    assert!(!folder.exists() && !listens(port));
    assert!(s.folder.exists() && session(&s, 1).is_ok());
    end(data, &s);
}
