// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! A network to try things on: real nucleus servers on this machine, each
//! with a folder of its own. Every way into one leads through a proxy of
//! ours, which can cut or slow it, so that what happens to a network can be
//! made to happen here. One at a time; it ends with the app.

use std::collections::{HashMap, HashSet};
use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use nucleus_client::{Client, Config, Value};
use serde::{Deserialize, Serialize};

use crate::library::private_dir;
use crate::sort::Progress;

// ------------------------------------------------------------ the program

/// The server's package for a system: its sum is this build's own.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Package {
    pub name: String,
    pub size: u64,
    pub sha256: String,
}

#[derive(Deserialize)]
struct Packages {
    version: String,
    files: HashMap<String, Package>,
}

/// What a network is made with, and where it comes from.
#[derive(Debug, Serialize)]
pub struct Program {
    /// None: it is to be fetched, or chosen.
    pub path: Option<PathBuf>,
    pub version: String,
    /// Of the version fetched, if there is one for this system.
    pub package: Option<Package>,
}

fn packages() -> Packages {
    serde_json::from_str(include_str!("server.json")).expect("server.json")
}

fn kept(data: &Path, version: &str) -> PathBuf {
    data.join("servers").join(version).join(format!("nucleus{}", std::env::consts::EXE_SUFFIX))
}

/// The oldest that has all that is used here.
const OLDEST: [u32; 3] = [0, 5, 0];

/// The release of the nucleus at `path`; an error tells why it is not one.
pub fn release(path: &Path) -> Result<String, String> {
    let text = |e: std::io::Error| format!("{}: {e}", path.display());
    let mut c = Command::new(path);
    c.arg("--version").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    windowless(&mut c);
    let mut child = c.spawn().map_err(text)?;
    let mut out = child.stdout.take().expect("it is piped").take(1000);
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut said = Vec::new();
        let _ = out.read_to_end(&mut said);
        let _ = tx.send(said);
    });
    // Any other program may have been chosen: one with a window stays.
    let said = rx.recv_timeout(Duration::from_secs(10)).unwrap_or_default();
    let _ = child.kill();
    let _ = child.wait();
    let said = String::from_utf8_lossy(&said);
    let version = said.lines().next().and_then(|l| l.strip_prefix("nucleus ")).map(str::trim);
    let version = version.ok_or_else(|| format!("{} is no nucleus", path.display()))?;
    let numbers: Vec<u32> = version.split(['.', '-']).take(3).filter_map(|n| n.parse().ok()).collect();
    if numbers[..] < OLDEST[..] {
        return Err(format!("This needs nucleus 0.5.0 or later: {} is {version}", path.display()));
    }
    Ok(version.into())
}

/// On Windows a program of the console would open one.
fn windowless(_c: &mut Command) {
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(_c, 0x0800_0000);
}

/// The program chosen, else the one fetched before, else an installed one.
pub fn program(data: &Path, chosen: Option<&Path>) -> Program {
    let all = packages();
    let fetched = kept(data, &all.version);
    let exe = format!("nucleus{}", std::env::consts::EXE_SUFFIX);
    let path = std::env::var_os("PATH").unwrap_or_default();
    let mut places: Vec<PathBuf> = chosen.map(Path::to_path_buf).into_iter().chain([fetched]).collect();
    places.extend(std::env::split_paths(&path).map(|p| p.join(&exe)));
    // An app started from the Finder has no shell's PATH.
    places.extend(["/usr/local/bin", "/opt/homebrew/bin", "/usr/bin"].map(|p| Path::new(p).join(&exe)));
    let found = places.into_iter().filter(|p| p.is_file()).find_map(|p| Some((release(&p).ok()?, p)));
    let system = format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH);
    let package = all.files.get(&system).cloned();
    match found {
        Some((version, path)) => Program { path: Some(path), version, package },
        None => Program { path: None, version: all.version, package },
    }
}

/// Keeps the server out of the package at `archive`, if it is the one
/// this build knows.
pub fn install(data: &Path, archive: &Path) -> Result<PathBuf, String> {
    let all = packages();
    let system = format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH);
    let package = all.files.get(&system).ok_or("there is no nucleus for this system")?;
    let sum = crate::library::hash(archive).map_err(|e| format!("{}: {e}", archive.display()))?;
    if sum != package.sha256 {
        return Err("The package is not the one that was released: it is not used.".into());
    }
    let to = kept(data, &all.version);
    let folder = to.parent().expect("a folder");
    let work = folder.with_extension(format!("{}.new", std::process::id()));
    let text = |e: std::io::Error| format!("{}: {e}", work.display());
    private_dir(data).and_then(|()| private_dir(&work)).map_err(text)?;
    let done = crate::update::unpack(archive, &work).and_then(|()| {
        // One folder, and the program in its `bin`.
        let one = std::fs::read_dir(&work).map_err(text)?.flatten().map(|e| e.path()).find(|p| p.is_dir());
        let from = one.map(|d| d.join("bin").join(to.file_name().expect("a name"))).filter(|p| p.is_file());
        let from = from.ok_or("the package is not as expected")?;
        private_dir(folder).and_then(|()| std::fs::rename(&from, &to)).map_err(text)
    });
    let _ = std::fs::remove_dir_all(&work);
    done?;
    release(&to)?;
    Ok(to)
}

// -------------------------------------------------------------- the proxy

/// The way into a server's port: cut, every connection ends and no new one
/// comes to be; slow, every part is late.
struct Way {
    at: SocketAddr,
    cut: Arc<AtomicBool>,
    late: Arc<AtomicU64>,
    live: Arc<Mutex<Vec<TcpStream>>>,
    over: Arc<AtomicBool>,
}

fn held<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Way {
    fn to(port: u16) -> std::io::Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let way = Self {
            at: listener.local_addr()?,
            cut: Arc::default(),
            late: Arc::default(),
            live: Arc::default(),
            over: Arc::default(),
        };
        let (cut, late, live, over) = (way.cut.clone(), way.late.clone(), way.live.clone(), way.over.clone());
        let target = SocketAddr::from(([127, 0, 0, 1], port));
        std::thread::spawn(move || {
            for inside in listener.incoming() {
                if over.load(Relaxed) {
                    return;
                }
                let Ok(inside) = inside else { continue };
                if cut.load(Relaxed) {
                    continue;
                }
                let (late, live, cut) = (late.clone(), live.clone(), cut.clone());
                // Apart: a server that is paused takes none, and holds only its own.
                std::thread::spawn(move || {
                    let _ = pass(&inside, target, &cut, &late, &live);
                });
            }
        });
        Ok(way)
    }

    fn set(&self, cut: bool, late: u64) {
        self.late.store(late, Relaxed);
        self.cut.store(cut, Relaxed);
        if cut {
            for s in held(&self.live).drain(..) {
                let _ = s.shutdown(Shutdown::Both);
            }
        }
    }
}

impl Way {
    fn close(&self) {
        if self.over.swap(true, Relaxed) {
            return;
        }
        self.set(true, 0);
        // It waits for one more.
        let _ = TcpStream::connect_timeout(&self.at, Duration::from_millis(200));
    }
}

impl Drop for Way {
    fn drop(&mut self) {
        self.close();
    }
}

fn pass(
    inside: &TcpStream,
    target: SocketAddr,
    cut: &AtomicBool,
    late: &Arc<AtomicU64>,
    live: &Mutex<Vec<TcpStream>>,
) -> std::io::Result<()> {
    let outside = TcpStream::connect_timeout(&target, Duration::from_secs(2))?;
    for s in [inside, &outside] {
        s.set_nodelay(true)?;
    }
    {
        let mut all = held(live);
        // Those that have ended are not kept.
        all.retain(|s| s.peer_addr().is_ok());
        all.extend([inside.try_clone()?, outside.try_clone()?]);
        if cut.load(Relaxed) {
            return inside.shutdown(Shutdown::Both);
        }
    }
    let both = [(inside.try_clone()?, outside.try_clone()?), (outside, inside.try_clone()?)];
    for (mut from, mut to) in both {
        let late = late.clone();
        std::thread::spawn(move || {
            let mut part = [0; 16 << 10];
            loop {
                let n = match from.read(&mut part) {
                    Ok(n @ 1..) => n,
                    // One side has said all; the other may still answer.
                    Ok(_) => break drop(to.shutdown(Shutdown::Write)),
                    Err(_) => break drop(to.shutdown(Shutdown::Both)),
                };
                let ms = late.load(Relaxed);
                if ms > 0 {
                    std::thread::sleep(Duration::from_millis(ms));
                }
                if to.write_all(&part[..n]).is_err() {
                    break drop(from.shutdown(Shutdown::Both));
                }
            }
        });
    }
    Ok(())
}

// ------------------------------------------------------------ the servers

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// One database over all of them.
    Cluster,
    /// One that is written, the others its copies; one takes over.
    Copies,
    /// Each by itself: to be linked.
    Apart,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Fault {
    /// The program is ended at once, as by a power cut.
    Stopped,
    /// It stands still, and then goes on as if no time had passed.
    Paused,
    /// It is off the network. In a cluster only nothing comes in to it: what
    /// it says still goes out.
    Cut,
    Slowed,
}

/// How late a slowed server's parts are.
const LATE: u64 = 150;

pub const MOST: usize = 7;

struct Member {
    name: String,
    locality: String,
    args: Vec<String>,
    log: PathBuf,
    /// Where its own port is reached by the others, and its databases by who
    /// uses them: the same, but in a cluster.
    own: Way,
    uses: Option<Way>,
    /// Among copies, its ways to each of the others, so that what it says can
    /// be cut too. In a cluster all know a node by one address.
    out: Vec<Way>,
    child: Option<Child>,
    fault: Option<Fault>,
    /// Why it ended by itself.
    ended: Option<String>,
}

impl Member {
    fn port(&self) -> u16 {
        self.uses.as_ref().unwrap_or(&self.own).at.port()
    }

    fn ways(&self) -> impl Iterator<Item = &Way> {
        [Some(&self.own), self.uses.as_ref()].into_iter().flatten().chain(&self.out)
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct MemberState {
    pub name: String,
    pub locality: String,
    pub port: u16,
    /// What the others know it by: among copies each has its own for it.
    pub addresses: Vec<String>,
    pub running: bool,
    pub fault: Option<Fault>,
    pub ended: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct State {
    pub kind: Kind,
    pub user: &'static str,
    pub password: String,
    pub release: String,
    pub folder: PathBuf,
    /// On the disk now.
    pub bytes: u64,
    pub members: Vec<MemberState>,
    /// A trial is going on.
    pub trying: bool,
}

/// A fault made, by hand or by a trial, and when.
struct Made {
    what: Fault,
    member: usize,
    began: Instant,
    healed: Option<Instant>,
}

pub struct Simulated {
    kind: Kind,
    folder: PathBuf,
    program: PathBuf,
    release: String,
    password: String,
    members: Mutex<Vec<Member>>,
    made: Mutex<Vec<Made>>,
    trying: AtomicBool,
    over: AtomicBool,
    /// Held as long as the app lives: whoever can take it may clean up.
    lock: Mutex<Option<File>>,
}

const USER: &str = "nucleus";
const LEASE: &str = "2000";

static NOW: Mutex<Option<Arc<Simulated>>> = Mutex::new(None);

/// The one there is.
pub fn now() -> Option<Arc<Simulated>> {
    held(&NOW).clone()
}

fn root(data: &Path) -> PathBuf {
    data.join("simulated")
}

/// Removes what an app that did not end as it should left: its servers, if
/// they still run, and their folders.
pub fn sweep(data: &Path) {
    for e in std::fs::read_dir(root(data)).into_iter().flatten().flatten() {
        let folder = e.path();
        let Ok(lock) = OpenOptions::new().write(true).open(folder.join("lock")) else {
            // Without one it is being made, or is nobody's.
            continue;
        };
        if lock.try_lock().is_err() {
            continue;
        }
        let pids = std::fs::read_to_string(folder.join("pids")).unwrap_or_default();
        for pid in pids.lines().filter_map(|l| l.parse::<u32>().ok()) {
            end_if_ours(pid, &folder);
        }
        drop(lock);
        remove(&folder);
    }
}

/// Another program may have the number by now: only one that names our
/// folder is ended.
fn end_if_ours(pid: u32, folder: &Path) {
    let pid = pid.to_string();
    let said = if cfg!(windows) {
        let ask = format!("(Get-CimInstance Win32_Process -Filter 'ProcessId={pid}').CommandLine");
        Command::new("powershell").args(["-NoProfile", "-NonInteractive", "-Command", &ask]).output()
    } else {
        Command::new("ps").args(["-ww", "-o", "command=", "-p", &pid]).output()
    };
    let name = folder.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    if name.is_empty() || !said.is_ok_and(|o| String::from_utf8_lossy(&o.stdout).contains(&name)) {
        return;
    }
    let _ = if cfg!(windows) {
        Command::new("taskkill").args(["/F", "/PID", &pid]).output()
    } else {
        Command::new("kill").args(["-9", &pid]).output()
    };
}

fn remove(folder: &Path) {
    // Windows lets go of a file some time after its program has ended.
    for _ in 0..20 {
        if std::fs::remove_dir_all(folder).is_ok() || !folder.exists() {
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn random() -> String {
    let mut b = [0u8; 12];
    getrandom::fill(&mut b).expect("random numbers");
    b.iter().map(|b| format!("{b:02x}")).collect()
}

/// Ports nobody has now; all held until all are known, so that no two are
/// the same.
fn free(n: usize) -> std::io::Result<Vec<u16>> {
    let all: Vec<TcpListener> = (0..n).map(|_| TcpListener::bind("127.0.0.1:0")).collect::<Result<_, _>>()?;
    all.iter().map(|l| Ok(l.local_addr()?.port())).collect()
}

/// Makes one and waits until it works; there is none yet.
pub fn start(data: &Path, program: &Path, kind: Kind, servers: usize, p: &Progress) -> Result<State, String> {
    // Held all along: two are not begun at once.
    let mut now = held(&NOW);
    if now.is_some() {
        return Err("There is a simulated network already: it is ended first.".into());
    }
    let least = if kind == Kind::Apart { 2 } else { 3 };
    if !(least..=MOST).contains(&servers) {
        return Err(format!("from {least} to {MOST} servers"));
    }
    let release = release(program)?;
    p.of.store(servers as u64, Relaxed);
    let s = Arc::new(Simulated::make(data, program, release, kind, servers)?);
    // Dropped on any failure: it ends its servers and removes its folder.
    s.run(p)?;
    let watched = Arc::downgrade(&s);
    std::thread::spawn(move || {
        while let Some(s) = watched.upgrade().filter(|s| !s.over.load(Relaxed)) {
            s.look_after();
            drop(s);
            std::thread::sleep(Duration::from_millis(250));
        }
    });
    let state = s.state();
    *now = Some(s);
    Ok(state)
}

/// Ends it, and removes all of it.
pub fn stop() {
    let s = held(&NOW).take();
    if let Some(s) = s {
        s.end();
    }
}

impl Drop for Simulated {
    fn drop(&mut self) {
        self.end();
    }
}

impl Simulated {
    fn make(data: &Path, program: &Path, release: String, kind: Kind, n: usize) -> Result<Self, String> {
        let password = random();
        let folder = root(data).join(&random()[..12]);
        let text = |e: std::io::Error| format!("{}: {e}", folder.display());
        private_dir(data)
            .and_then(|()| private_dir(&root(data)))
            .and_then(|()| private_dir(&folder))
            .map_err(text)?;
        let lock = File::create(folder.join("lock")).map_err(text)?;
        lock.try_lock().map_err(|e| e.to_string())?;
        let ports = free(2 * n).map_err(text)?;
        let mut members = Vec::new();
        for i in 0..n {
            let (own, uses) = (ports[2 * i], ports[2 * i + 1]);
            members.push(Member {
                name: format!("server {}", i + 1),
                locality: if kind == Kind::Cluster { format!("zone={}", i + 1) } else { String::new() },
                args: [
                    "server",
                    &folder.join(format!("s{}", i + 1)).display().to_string(),
                    "--listen",
                    &format!("127.0.0.1:{own}"),
                    "--user",
                    USER,
                    "--cache",
                    "64MB",
                    "--index-cache",
                    "64MB",
                ]
                .map(String::from)
                .to_vec(),
                log: folder.join(format!("s{}.log", i + 1)),
                own: Way::to(own).map_err(text)?,
                uses: if kind == Kind::Cluster { Some(Way::to(uses).map_err(text)?) } else { None },
                out: vec![],
                child: None,
                fault: None,
                ended: None,
            });
        }
        let at: Vec<String> = members.iter().map(|m| m.own.at.to_string()).collect();
        let into: Vec<u16> = members.iter().map(|m| m.own.at.port()).collect();
        for (i, m) in members.iter_mut().enumerate() {
            let more: Vec<String> = match kind {
                Kind::Apart => vec![],
                Kind::Cluster => {
                    let sql = format!("127.0.0.1:{}", ports[2 * i + 1]);
                    let mut a = vec!["--cluster-sql".into(), sql, "--locality".into(), m.locality.clone()];
                    a.extend(["--advertise".into(), at[i].clone()]);
                    if i > 0 {
                        a.extend(["--join".into(), at[0].clone()]);
                    }
                    a
                }
                Kind::Copies => {
                    // The others only: its own name would count as one more, and
                    // no majority would be found without it.
                    let mut others = Vec::new();
                    for (o, port) in into.iter().enumerate().filter(|(o, _)| *o != i) {
                        let way = Way::to(*port).map_err(text)?;
                        others.push(format!("m{}@{}", o + 1, way.at));
                        m.out.push(way);
                    }
                    let mut a = vec!["--cluster".into(), others.join(","), "--member".into()];
                    a.extend([format!("m{}", i + 1), "--lease".into(), LEASE.into(), "--rejoin".into()]);
                    a.extend(["--replica-user".into(), USER.into()]);
                    if i == 0 {
                        a.push("--replication".into());
                    } else {
                        a.extend(["--replica-of".into(), m.out[0].at.to_string()]);
                        a.extend(["--replica-slot".into(), format!("m{}", i + 1)]);
                    }
                    a
                }
            };
            m.args.extend(more);
        }
        Ok(Self {
            kind,
            folder,
            program: program.into(),
            release,
            password,
            members: Mutex::new(members),
            made: Mutex::default(),
            trying: AtomicBool::new(false),
            over: AtomicBool::new(false),
            lock: Mutex::new(Some(lock)),
        })
    }

    fn command(&self) -> Command {
        let mut c = Command::new(&self.program);
        c.env("NUCLEUS_PASSWORD", &self.password)
            .env("NUCLEUS_REPLICA_PASSWORD", &self.password)
            .current_dir(&self.folder)
            .stdin(Stdio::null())
            .stdout(Stdio::null());
        windowless(&mut c);
        c
    }

    fn launch(&self, m: &mut Member) -> Result<(), String> {
        let text = |e: std::io::Error| format!("{}: {e}", self.program.display());
        let log = OpenOptions::new().create(true).append(true).open(&m.log).map_err(text)?;
        let child = self.command().args(&m.args).stderr(log).spawn().map_err(text)?;
        let mut pids =
            OpenOptions::new().create(true).append(true).open(self.folder.join("pids")).map_err(text)?;
        // At once in the list, or it could be left behind.
        let noted = writeln!(pids, "{}", child.id());
        m.child = Some(child);
        m.ended = None;
        noted.map_err(text)
    }

    fn run(&self, p: &Progress) -> Result<(), String> {
        let n = {
            let mut all = held(&self.members);
            if self.kind == Kind::Cluster {
                let out = self
                    .command()
                    .args(["cluster", "init"])
                    .arg(self.folder.join("s1"))
                    .args(["--address", &all[0].own.at.to_string(), "--locality", &all[0].locality])
                    .args(["--timestamps", "hlc"])
                    .stderr(Stdio::piped())
                    .output()
                    .map_err(|e| e.to_string())?;
                if !out.status.success() {
                    return Err(String::from_utf8_lossy(&out.stderr).trim().into());
                }
            }
            // The first first: the others ask it.
            self.launch(&mut all[0])?;
            all.len()
        };
        self.answers(0, p, |c| c.rows("SELECT 1", &[]).is_ok())?;
        p.done.store(1, Relaxed);
        for i in 1..n {
            self.launch(&mut held(&self.members)[i])?;
        }
        for i in 1..n {
            self.answers(i, p, |c| c.rows("SELECT 1", &[]).is_ok())?;
            p.done.store(1 + i as u64, Relaxed);
        }
        match self.kind {
            Kind::Cluster => {
                // Each range on three of them: only then can one be lost.
                let short = "SELECT count(*) FROM nc_catalog.cluster_ranges \
                             WHERE leader IS NULL OR voters IS NULL OR voters NOT LIKE '%,%,%'";
                self.answers(0, p, |c| {
                    let nodes = "SELECT count(*) FROM nc_catalog.nodes WHERE state = 'active'";
                    one(c, nodes) == Some(n as i64) && one(c, short) == Some(0)
                })
            }
            Kind::Copies => self.answers(0, p, |c| {
                let copies = "SELECT count(*) FROM nc_catalog.replication \
                              WHERE role = 'primary' AND connected AND seeded_bytes IS NULL";
                one(c, copies) == Some(n as i64 - 1)
            }),
            Kind::Apart => {
                // Something to link and to join.
                for (i, sql) in SAMPLES.iter().enumerate().take(n) {
                    let mut c = self.connect(i, Duration::from_secs(5)).map_err(|e| e.to_string())?;
                    for one in *sql {
                        c.execute(one, &[]).map_err(|e| e.to_string())?;
                    }
                }
                Ok(())
            }
        }
    }

    /// Waits until the server does what is asked.
    fn answers(&self, i: usize, p: &Progress, ok: impl Fn(&mut Client) -> bool) -> Result<(), String> {
        let since = Instant::now();
        loop {
            if p.stop.load(Relaxed) {
                return Err("stopped".into());
            }
            if let Ok(mut c) = self.connect(i, Duration::from_secs(5))
                && ok(&mut c)
            {
                return Ok(());
            }
            let m = &mut held(&self.members)[i];
            let ended = m.child.as_mut().is_some_and(|c| c.try_wait().is_ok_and(|s| s.is_some()));
            if ended || since.elapsed() > Duration::from_secs(90) {
                return Err(format!("“{}” did not start:\n{}", m.name, last_lines(&m.log)));
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    /// As who uses it: by the way that may be cut.
    fn connect(&self, i: usize, read: Duration) -> Result<Client, nucleus_client::Error> {
        let port = held(&self.members)[i].port();
        Client::connect(Config {
            host: "127.0.0.1".into(),
            port,
            user: USER.into(),
            password: Some(self.password.clone()),
            client_name: "nucleus workbench".into(),
            connect_timeout: Duration::from_secs(1),
            hello_timeout: Some(Duration::from_secs(2)),
            read_timeout: Some(read),
            ..Config::default()
        })
    }

    /// One that ended by itself is started again where it asks for that, as
    /// its service would.
    fn look_after(&self) {
        for m in held(&self.members).iter_mut() {
            let Some(Ok(Some(how))) = m.child.as_mut().map(Child::try_wait) else { continue };
            m.child = None;
            if how.code() == Some(75) && !self.over.load(Relaxed) {
                if let Err(e) = self.launch(m) {
                    m.ended = Some(e);
                }
            } else {
                m.ended = Some(format!("{how}\n{}", last_lines(&m.log)));
            }
        }
    }

    pub fn state(&self) -> State {
        let all = held(&self.members);
        let members = all
            .iter()
            .enumerate()
            .map(|(i, m)| MemberState {
                name: m.name.clone(),
                locality: m.locality.clone(),
                port: m.port(),
                addresses: [m.own.at.to_string()]
                    .into_iter()
                    .chain(all.iter().enumerate().filter_map(|(o, other)| {
                        // Its place among those the other knows: itself is none.
                        other
                            .out
                            .get(if i > o { i - 1 } else { i })
                            .filter(|_| o != i)
                            .map(|w| w.at.to_string())
                    }))
                    .collect(),
                running: m.child.is_some(),
                fault: m.fault,
                ended: m.ended.clone(),
            })
            .collect();
        drop(all);
        State {
            kind: self.kind,
            user: USER,
            password: self.password.clone(),
            release: self.release.clone(),
            folder: self.folder.clone(),
            bytes: size(&self.folder),
            members,
            trying: self.trying.load(Relaxed),
        }
    }

    /// Makes a fault, or (none) puts right what there is. One at a time in
    /// each server.
    pub fn fault(&self, i: usize, what: Option<Fault>) -> Result<(), String> {
        let mut all = held(&self.members);
        let m = all.get_mut(i).ok_or("no such server")?;
        if m.fault == what {
            return Ok(());
        }
        // Back to work first.
        match m.fault.take() {
            Some(Fault::Stopped) => self.launch(m)?,
            Some(Fault::Paused) => m.child.as_ref().map_or(Ok(()), |c| pause(c, false))?,
            _ => {}
        }
        let set = |cut: bool, late: u64| {
            for w in m.ways() {
                w.set(cut, late);
            }
        };
        set(false, 0);
        for one in held(&self.made).iter_mut().filter(|o| o.member == i && o.healed.is_none()) {
            one.healed = Some(Instant::now());
        }
        let Some(what) = what else {
            // Had it ended by itself, this starts it too.
            return if m.child.is_none() { self.launch(m) } else { Ok(()) };
        };
        match what {
            Fault::Stopped => {
                if let Some(mut c) = m.child.take() {
                    let _ = c.kill();
                    let _ = c.wait();
                }
            }
            Fault::Paused => pause(m.child.as_ref().ok_or("it does not run")?, true)?,
            Fault::Cut => set(true, 0),
            Fault::Slowed => set(false, LATE),
        }
        m.fault = Some(what);
        held(&self.made).push(Made { what, member: i, began: Instant::now(), healed: None });
        Ok(())
    }

    fn end(&self) {
        if self.over.swap(true, Relaxed) {
            return;
        }
        for m in held(&self.members).iter_mut() {
            // One that is paused is ended as well.
            if let Some(mut c) = m.child.take() {
                let _ = c.kill();
                let _ = c.wait();
            }
            // Whoever still holds the network holds no port by it.
            for w in m.ways() {
                w.close();
            }
        }
        // Windows removes no folder with a file open in it.
        held(&self.lock).take();
        remove(&self.folder);
    }
}

fn one(c: &mut Client, sql: &str) -> Option<i64> {
    c.rows(sql, &[]).ok()?.first()?.first().and_then(whole)
}

fn whole(v: &Value) -> Option<i64> {
    match v {
        Value::Int(n) => Some(*n),
        Value::Integer(n) => Some(i64::from(*n)),
        // A sum of `bigint`s is a `numeric`.
        other => format!("{other}").parse().ok(),
    }
}

fn last_lines(log: &Path) -> String {
    let all = std::fs::read(log).unwrap_or_default();
    let all = String::from_utf8_lossy(&all);
    let lines: Vec<&str> = all.lines().collect();
    lines[lines.len().saturating_sub(5)..].join("\n")
}

fn size(folder: &Path) -> u64 {
    let all = std::fs::read_dir(folder).into_iter().flatten().flatten();
    all.map(|e| match e.metadata() {
        Ok(m) if m.is_dir() => size(&e.path()),
        Ok(m) => m.len(),
        Err(_) => 0,
    })
    .sum()
}

#[cfg(unix)]
fn pause(c: &Child, still: bool) -> Result<(), String> {
    let how = if still { "-STOP" } else { "-CONT" };
    let done = Command::new("kill").args([how, &c.id().to_string()]).status();
    if done.is_ok_and(|s| s.success()) { Ok(()) } else { Err("it cannot be paused".into()) }
}

#[cfg(windows)]
fn pause(c: &Child, still: bool) -> Result<(), String> {
    use std::os::windows::io::{AsRawHandle, RawHandle};
    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn NtSuspendProcess(process: RawHandle) -> i32;
        fn NtResumeProcess(process: RawHandle) -> i32;
    }
    let of = c.as_raw_handle();
    // SAFETY: the handle is the child's own, open as long as `c` is, and has
    // every right; both take nothing else.
    let done = unsafe { if still { NtSuspendProcess(of) } else { NtResumeProcess(of) } };
    if done >= 0 { Ok(()) } else { Err("it cannot be paused".into()) }
}

#[cfg(not(any(unix, windows)))]
fn pause(_: &Child, _: bool) -> Result<(), String> {
    Err("it cannot be paused".into())
}

const SAMPLES: [&[&str]; 3] = [
    &[
        "CREATE TABLE customers (id bigint PRIMARY KEY, name text NOT NULL, city text)",
        "INSERT INTO customers VALUES (1, 'Anna Kovács', 'Pécs'), (2, 'John Smith', 'Leeds'), (3, 'Mia Weber', 'Graz')",
    ],
    &[
        "CREATE TABLE orders (id bigint PRIMARY KEY, customer_id bigint NOT NULL, product_id bigint NOT NULL, amount bigint NOT NULL)",
        "INSERT INTO orders VALUES (1, 1, 1, 2), (2, 1, 3, 1), (3, 2, 2, 5), (4, 3, 1, 1)",
    ],
    &[
        "CREATE TABLE products (id bigint PRIMARY KEY, name text NOT NULL, price bigint NOT NULL)",
        "INSERT INTO products VALUES (1, 'Tea', 4), (2, 'Coffee', 6), (3, 'Cup', 9)",
    ],
];

// -------------------------------------------------------------- the trial

/// What a fault did, as far as writing goes.
#[derive(Clone, Debug, Serialize)]
pub struct Felt {
    pub what: Fault,
    pub server: String,
    /// From the trial's start, and how long it lasted.
    pub at_ms: u64,
    pub for_ms: u64,
    /// The longest time in which nothing was written, from it on.
    pub stood_ms: u64,
}

/// What a trial came to.
#[derive(Clone, Debug, Serialize)]
pub struct Report {
    pub kind: Kind,
    pub release: String,
    pub servers: usize,
    pub ms: u64,
    /// Transfers that were answered as done.
    pub done: u64,
    /// Not done, and told so.
    pub refused: u64,
    /// Broken off: whether they were done was not told.
    pub unknown: u64,
    /// Of those, how many were.
    pub unknown_done: u64,
    /// How often all accounts were added up meanwhile.
    pub reads: u64,
    /// Sums that were not the whole.
    pub wrong: Vec<String>,
    /// Transfers answered as done, and not there in the end.
    pub lost: u64,
    /// Whether the accounts are what the transfers that are there make them.
    pub adds_up: bool,
    /// Servers that did not come to have the same as the others.
    pub behind: Vec<String>,
    pub stood_ms: u64,
    pub faults: Vec<Felt>,
}

/// Enough that two seldom want the same one: what waits for a lock held by a
/// server that is gone is not what is measured.
const ACCOUNTS: i64 = 100;
const EACH: i64 = 1000;
const CLERKS: usize = 4;

/// A small generator, for which accounts and how much.
struct Dice(u64);

impl Dice {
    fn below(&mut self, n: i64) -> i64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        ((z ^ (z >> 31)) % n as u64) as i64
    }
}

#[derive(Default)]
struct Books {
    done: Vec<(i64, Instant)>,
    unknown: Vec<i64>,
    refused: u64,
    reads: u64,
    wrong: Vec<String>,
}

enum Went {
    Done,
    Refused,
    Unknown,
}

fn transfer(c: &mut Client, id: i64, dice: &mut Dice) -> Went {
    let from = dice.below(ACCOUNTS);
    let to = (from + 1 + dice.below(ACCOUNTS - 1)) % ACCOUNTS;
    let amount = 1 + dice.below(10);
    let (from, to, amount, id) = (Value::Int(from), Value::Int(to), Value::Int(amount), Value::Int(id));
    let steps: [(&str, Vec<Value>); 4] = [
        ("BEGIN", vec![]),
        (
            "UPDATE workbench_accounts SET balance = balance - $1 WHERE id = $2",
            vec![amount.clone(), from.clone()],
        ),
        (
            "UPDATE workbench_accounts SET balance = balance + $1 WHERE id = $2",
            vec![amount.clone(), to.clone()],
        ),
        ("INSERT INTO workbench_transfers VALUES ($1, $2, $3, $4)", vec![id, from, to, amount]),
    ];
    for (sql, with) in steps {
        if c.execute(sql, &with).is_err() {
            let _ = c.execute("ROLLBACK", &[]);
            return Went::Refused;
        }
    }
    match c.execute("COMMIT", &[]) {
        Ok(_) => Went::Done,
        Err(e) => {
            let e = e.to_string();
            // Told for sure that it was not; of any other it is not known.
            let not = ["40001", "25006", "not committed"].iter().any(|w| e.contains(w));
            if not { Went::Refused } else { Went::Unknown }
        }
    }
}

impl Simulated {
    /// Has money moved between accounts all along, while `faults` are made one
    /// after another (none: those made by hand meanwhile count, until it is
    /// stopped), then looks whether all of it is there.
    pub fn trial(&self, faults: &[Fault], each: Duration, p: &Progress) -> Result<Report, String> {
        if self.kind == Kind::Apart {
            return Err("Servers by themselves have nothing in common to try.".into());
        }
        if self.trying.swap(true, Relaxed) {
            return Err("A trial is going on already.".into());
        }
        let r = self.tried(faults, each, p);
        self.trying.store(false, Relaxed);
        r
    }

    fn count(&self) -> usize {
        held(&self.members).len()
    }

    /// The server that takes writes now: in a cluster, any.
    fn writes(&self, wait: Duration) -> Result<(usize, Client), String> {
        let since = Instant::now();
        let mut why = String::new();
        while since.elapsed() < wait {
            for i in 0..self.count() {
                let tried = self.connect(i, Duration::from_secs(5)).and_then(|mut c| {
                    c.execute("CREATE TABLE IF NOT EXISTS workbench_writes (id bigint PRIMARY KEY)", &[])?;
                    c.execute("DELETE FROM workbench_writes", &[])?;
                    c.execute("INSERT INTO workbench_writes VALUES (1)", &[])?;
                    Ok(c)
                });
                match tried {
                    Ok(c) => return Ok((i, c)),
                    Err(e) => why = e.to_string(),
                }
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        Err(format!("No server takes writes: {why}"))
    }

    fn tried(&self, faults: &[Fault], each: Duration, p: &Progress) -> Result<Report, String> {
        // From a network that is whole.
        for i in 0..self.count() {
            self.fault(i, None)?;
        }
        let (first, mut c) = self.writes(Duration::from_secs(30))?;
        for sql in [
            "DROP TABLE IF EXISTS workbench_transfers",
            "DROP TABLE IF EXISTS workbench_accounts",
            "CREATE TABLE workbench_accounts (id bigint PRIMARY KEY, balance bigint NOT NULL)",
            "CREATE TABLE workbench_transfers (id bigint PRIMARY KEY, from_id bigint, to_id bigint, amount bigint)",
        ] {
            c.execute(sql, &[]).map_err(|e| e.to_string())?;
        }
        for id in 0..ACCOUNTS {
            c.execute("INSERT INTO workbench_accounts VALUES ($1, $2)", &[Value::Int(id), Value::Int(EACH)])
                .map_err(|e| e.to_string())?;
        }
        drop(c);
        held(&self.made).clear();
        let calm = Duration::from_secs(3);
        let whole = (calm + (each + calm) * faults.len() as u32).as_millis() as u64;
        p.done.store(0, Relaxed);
        p.of.store(if faults.is_empty() { 0 } else { whole }, Relaxed);
        let (books, over, lately) =
            (Mutex::new(Books::default()), AtomicBool::new(false), AtomicUsize::new(first));
        let began = Instant::now();
        let mut failed = None;
        std::thread::scope(|s| {
            for w in 0..CLERKS {
                let (books, over, lately) = (&books, &over, &lately);
                s.spawn(move || self.clerk(w, books, over, lately));
            }
            // Until then, or until it is stopped.
            let wait = |until: Instant| {
                while Instant::now() < until && !p.stop.load(Relaxed) {
                    p.done.store(began.elapsed().as_millis() as u64, Relaxed);
                    std::thread::sleep(Duration::from_millis(50));
                }
                !p.stop.load(Relaxed)
            };
            if faults.is_empty() {
                wait(began + Duration::from_secs(600));
            } else if wait(began + calm) {
                for (k, what) in faults.iter().enumerate() {
                    // Of copies, the one that is written: the others are not missed.
                    let at = match self.kind {
                        Kind::Copies => lately.load(Relaxed),
                        _ => k % self.count(),
                    };
                    if let Err(e) = self.fault(at, Some(*what)) {
                        failed = Some(e);
                        break;
                    }
                    let on = wait(Instant::now() + each);
                    if let Err(e) = self.fault(at, None) {
                        failed = Some(e);
                        break;
                    }
                    if !on || !wait(Instant::now() + calm) {
                        break;
                    }
                }
            }
            over.store(true, Relaxed);
        });
        let ended = Instant::now();
        for i in 0..self.count() {
            self.fault(i, None)?;
        }
        if let Some(e) = failed {
            return Err(e);
        }
        *held(&p.note) = "checking".into();
        let books = books.into_inner().unwrap_or_else(|e| e.into_inner());
        self.told(books, began, ended)
    }

    fn clerk(&self, w: usize, books: &Mutex<Books>, over: &AtomicBool, lately: &AtomicUsize) {
        let mut dice = Dice(0xba4c ^ w as u64);
        let (mut at, mut client, mut n) = (lately.load(Relaxed), None::<Client>, 0i64);
        while !over.load(Relaxed) {
            let Some(c) = client.as_mut() else {
                client = self.connect(at, Duration::from_secs(5)).ok();
                if client.is_none() {
                    at = (at + 1) % self.count();
                    std::thread::sleep(Duration::from_millis(30));
                }
                continue;
            };
            if dice.below(6) == 0 {
                match c.rows("SELECT count(*), sum(balance) FROM workbench_accounts", &[]) {
                    Ok(r) => {
                        let got = r.first().and_then(|r| Some((whole(r.first()?)?, whole(r.get(1)?)?)));
                        let mut b = held(books);
                        b.reads += 1;
                        if got != Some((ACCOUNTS, ACCOUNTS * EACH)) {
                            b.wrong.push(format!("{got:?}, server {}", at + 1));
                        }
                    }
                    Err(_) => client = None,
                }
                continue;
            }
            n += 1;
            let id = ((w as i64) << 40) | n;
            match transfer(c, id, &mut dice) {
                Went::Done => {
                    lately.store(at, Relaxed);
                    held(books).done.push((id, Instant::now()));
                }
                went => {
                    {
                        let mut b = held(books);
                        match went {
                            Went::Unknown => b.unknown.push(id),
                            _ => b.refused += 1,
                        }
                    }
                    // A conflict is tried again there; what takes no writes, or
                    // does not answer, is left for the next.
                    let here = self.kind == Kind::Cluster && matches!(went, Went::Refused) && !c.hung_up();
                    if !here {
                        client = None;
                        at = (at + 1) % self.count();
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
            }
        }
    }

    fn told(&self, mut b: Books, began: Instant, ended: Instant) -> Result<Report, String> {
        let (from, mut c) = self.writes(Duration::from_secs(60))?;
        // A server that answers again takes what it was sent a moment later.
        let text = |e: nucleus_client::Error| e.to_string();
        let rows = c.rows("SELECT id, from_id, to_id, amount FROM workbench_transfers", &[]).map_err(text)?;
        let mut there = HashSet::new();
        let mut should = vec![EACH; ACCOUNTS as usize];
        for r in &rows {
            let v: Vec<i64> = r.iter().filter_map(whole).collect();
            let [id, from, to, amount] = v[..] else { return Err("the transfers cannot be read".into()) };
            there.insert(id);
            should[from as usize] -= amount;
            should[to as usize] += amount;
        }
        let accounts = c.rows("SELECT balance FROM workbench_accounts ORDER BY id", &[]).map_err(text)?;
        let is: Vec<i64> = accounts.iter().filter_map(|r| whole(r.first()?)).collect();
        // The same at each of the others, when it has had time for it.
        let sum = "SELECT count(*), coalesce(sum(id), 0) FROM workbench_transfers";
        let of = |c: &mut Client| {
            let r = c.rows(sum, &[]).ok()?;
            Some(r.first()?.iter().map(|v| format!("{v}")).collect::<Vec<_>>())
        };
        let right = of(&mut c);
        let (mut behind, since) = (Vec::new(), Instant::now());
        for i in (0..self.count()).filter(|i| *i != from) {
            loop {
                let got = self.connect(i, Duration::from_secs(5)).ok().and_then(|mut c| of(&mut c));
                if got.is_some() && got == right {
                    break;
                }
                if since.elapsed() > Duration::from_secs(60) {
                    behind.push(held(&self.members)[i].name.clone());
                    break;
                }
                std::thread::sleep(Duration::from_millis(200));
            }
        }
        b.done.sort_by_key(|(_, at)| *at);
        let mut marks = vec![began];
        marks.extend(b.done.iter().map(|(_, at)| *at));
        marks.push(ended);
        // The longest pause within `a..z`.
        let stood = |a: Instant, z: Instant| {
            let all = marks.windows(2).map(|w| w[1].min(z).saturating_duration_since(w[0].max(a)));
            all.max().unwrap_or_default().as_millis() as u64
        };
        let names: Vec<String> = held(&self.members).iter().map(|m| m.name.clone()).collect();
        let made = held(&self.made);
        let faults = made
            .iter()
            .filter(|m| m.began < ended)
            .map(|m| {
                let healed = m.healed.unwrap_or(ended).min(ended);
                // What it did may outlast it, but is not the next one's doing.
                let next = made.iter().map(|o| o.began).filter(|at| *at > m.began).min();
                let until = next.unwrap_or(ended).min(healed + Duration::from_secs(10)).max(healed);
                Felt {
                    what: m.what,
                    server: names[m.member].clone(),
                    at_ms: (m.began - began).as_millis() as u64,
                    for_ms: (healed - m.began).as_millis() as u64,
                    stood_ms: stood(m.began, until),
                }
            })
            .collect();
        Ok(Report {
            kind: self.kind,
            release: self.release.clone(),
            servers: names.len(),
            ms: (ended - began).as_millis() as u64,
            done: b.done.len() as u64,
            refused: b.refused,
            unknown: b.unknown.len() as u64,
            unknown_done: b.unknown.iter().filter(|id| there.contains(id)).count() as u64,
            reads: b.reads,
            wrong: b.wrong,
            lost: b.done.iter().filter(|(id, _)| !there.contains(id)).count() as u64,
            adds_up: is == should,
            behind,
            stood_ms: stood(began, ended),
            faults,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_packages_are_the_engines() {
        let all = packages();
        let cargo = include_str!("../../../Cargo.toml");
        assert!(cargo.contains(&format!("tag = \"v{}\"", all.version)), "run tools/server.py");
        assert!(all.files.values().all(|p| p.sha256.len() == 64 && p.name.contains(&all.version)));
    }

    /// What is not the package known is not unpacked.
    #[test]
    fn another_package_is_not_used() {
        let data = std::env::temp_dir().join(format!("wb-server-{}", std::process::id()));
        std::fs::create_dir_all(&data).unwrap();
        let file = data.join("nucleus.tar.gz");
        std::fs::write(&file, "something else").unwrap();
        assert!(install(&data, &file).unwrap_err().contains("not the one that was released"));
        assert!(!data.join("servers").exists());
        std::fs::remove_dir_all(&data).unwrap();
    }

    /// A program that goes on talking, or says nothing, is none.
    #[cfg(unix)]
    #[test]
    fn a_program_that_is_no_nucleus_is_told() {
        assert!(release(Path::new("/bin/ls")).unwrap_err().ends_with("is no nucleus"));
        assert!(release(Path::new("/bin/none such")).is_err());
    }
}
