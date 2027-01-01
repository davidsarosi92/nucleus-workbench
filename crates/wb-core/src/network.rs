// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! Servers beside each other: found on a network, what each tells of itself
//! and of the others.

use std::io::{Read, Write};
use std::net::{Ipv4Addr, TcpStream, ToSocketAddrs};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::time::{Duration, Instant};

use serde::Serialize;

use crate::databases;
use crate::design::{Kind, texts};
use crate::driver::Session;
use crate::links::{self, Engine, Reads};
use crate::nearby;
use crate::sort::Progress;

/// A server that answered as nucleus does.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Found {
    pub host: String,
    pub port: u16,
    pub ms: u64,
    /// Whether it speaks TLS; none: it is from before 0.5.0, and does not say.
    pub tls: Option<bool>,
    /// Empty: its administrator does not let it be told.
    pub release: String,
}

/// No more addresses than this are looked at in one search.
const MOST: usize = 4096;
/// Nor more of them times ports: a quarter of an hour, if none answers.
const MOST_ASKED: usize = 65_536;
/// At once: enough to be quick, few enough for a home router.
const TOGETHER: usize = 48;
const WAIT: Duration = Duration::from_millis(600);

/// The addresses a text names: names and addresses, `10.0.0.0/24`,
/// `10.0.0.5-20`, with commas or spaces between them.
pub fn addresses(text: &str) -> Result<Vec<String>, String> {
    let mut out: Vec<String> = Vec::new();
    let wrong = |w: &str| format!("“{w}” is no address, range or name");
    for w in text.split([',', ';', ' ', '\n', '\t']).filter(|w| !w.is_empty()) {
        let (first, last) = if let Some((net, bits)) = w.split_once('/') {
            let net: Ipv4Addr = net.parse().map_err(|_| wrong(w))?;
            let bits: u32 = bits.parse().ok().filter(|b| *b <= 32).ok_or_else(|| wrong(w))?;
            let hosts = u32::MAX.checked_shr(bits).unwrap_or(0);
            let base = u32::from(net) & !hosts;
            // A network's first and last address are nobody's.
            if hosts > 1 { (base + 1, base + (hosts - 1)) } else { (base, base + hosts) }
        } else if let Some((a, b)) = w.split_once('-').filter(|(a, _)| a.parse::<Ipv4Addr>().is_ok()) {
            let from: Ipv4Addr = a.parse().map_err(|_| wrong(w))?;
            let to = match b.parse::<Ipv4Addr>() {
                Ok(to) => to,
                Err(_) => {
                    let [x, y, z, _] = from.octets();
                    Ipv4Addr::new(x, y, z, b.parse().map_err(|_| wrong(w))?)
                }
            };
            if to < from {
                return Err(wrong(w));
            }
            (from.into(), to.into())
        } else if w.chars().all(|c| c.is_alphanumeric() || "-_.:".contains(c)) {
            out.push(w.to_string());
            continue;
        } else {
            return Err(wrong(w));
        };
        if (last - first) as usize >= MOST {
            return Err(format!("“{w}” is too many addresses: {MOST} at most can be searched at once"));
        }
        out.extend((first..=last).map(|n| Ipv4Addr::from(n).to_string()));
    }
    let mut seen = std::collections::HashSet::new();
    out.retain(|a| seen.insert(a.clone()));
    match out.len() {
        0 => Err("say where to search".into()),
        n if n > MOST => Err(format!("{n} addresses are too many: {MOST} at most can be searched at once")),
        _ => Ok(out),
    }
}

/// What listens there, if it is a nucleus. It is asked what it is, which
/// needs no login: nothing counts as a failed one.
pub fn probe(host: &str, port: u16, wait: Duration) -> Option<Found> {
    let since = Instant::now();
    let at = (host, port).to_socket_addrs().ok()?;
    let mut c = at.take(2).find_map(|a| TcpStream::connect_timeout(&a, wait).ok())?;
    let ms = since.elapsed().as_millis() as u64;
    c.set_read_timeout(Some(wait)).ok()?;
    c.set_write_timeout(Some(wait)).ok()?;
    // `i`, two bytes long: the newest version spoken here.
    c.write_all(&[b'i', 2, 0, 0, 0, 18, 0]).ok()?;
    // What answers without end is no nucleus; nor is it waited for.
    let (mut got, mut some) = (Vec::new(), [0; 1024]);
    while !whole(&got) && got.len() < 8192 && since.elapsed() < 3 * wait {
        match c.read(&mut some) {
            Ok(n) if n > 0 => got.extend_from_slice(&some[..n]),
            _ => break,
        }
    }
    let said = identity(&got)?;
    Some(Found { host: host.into(), port, ms, ..said })
}

/// A message's kind, its length, and as many bytes.
fn whole(got: &[u8]) -> bool {
    let Some(len) = got.get(1..5) else { return false };
    got.len() >= 5 + u32::from_le_bytes([len[0], len[1], len[2], len[3]]) as usize
}

fn identity(answer: &[u8]) -> Option<Found> {
    let (kind, body) = (answer.first()?, answer.get(5..)?);
    let mut at = 0usize;
    let mut take = |n: usize| {
        let part = body.get(at..at.checked_add(n)?)?;
        at += n;
        Some(part)
    };
    let len = |b: &[u8]| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize;
    let n = len(take(4)?);
    let first = take(n)?;
    match kind {
        b'i' if first == b"nucleus" => {
            // The oldest and the newest version.
            take(4)?;
            let tls = take(1)?[0] & 1 != 0;
            let n = len(take(4)?);
            let release = String::from_utf8_lossy(take(n)?).into_owned();
            Some(Found { tls: Some(tls), release, ..Found::default() })
        }
        // Before 0.5.0 it is only told that something else was expected.
        b'E' if first == b"08P01" => Some(Found::default()),
        _ => None,
    }
}

/// The ports a text names: `20035`, `20130-20150`, `201*` (20100-20199, those
/// of five digits), with commas or spaces between them; none: nucleus's own.
pub fn ports(text: &str) -> Result<Vec<u16>, String> {
    let mut out = std::collections::BTreeSet::new();
    let one = |p: &str| p.parse::<u16>().ok().filter(|n| *n > 0 && !p.starts_with('+'));
    for w in text.split([',', ';', ' ', '\n', '\t']).filter(|w| !w.is_empty()) {
        let range = if let Some(start) = w.strip_suffix('*') {
            let digits = (1..=4).contains(&start.len()) && start.bytes().all(|b| b.is_ascii_digit());
            let many = 10u32.pow(5 - start.len().min(5) as u32);
            let first = start.parse::<u32>().ok().filter(|_| digits && !start.starts_with('0'));
            first
                .and_then(|n| u16::try_from(n * many).ok())
                .map(|first| (first, u16::try_from(u32::from(first) + many - 1).unwrap_or(u16::MAX)))
        } else if let Some((a, b)) = w.split_once('-') {
            one(a).zip(one(b)).filter(|(a, b)| a <= b)
        } else {
            one(w).map(|p| (p, p))
        };
        let (first, last) = range.ok_or_else(|| format!("“{w}” is no port or range of ports"))?;
        out.extend(first..=last);
    }
    if out.is_empty() {
        out.insert(20035);
    }
    Ok(out.into_iter().collect())
}

/// Every nucleus at the addresses of `text`, on any of `ports`. Stopped, it
/// tells what it found so far.
pub fn search(text: &str, ports: &[u16], p: &Progress) -> Result<Vec<Found>, String> {
    let all = addresses(text)?;
    let n = all.len() * ports.len();
    if n > MOST_ASKED {
        return Err(format!(
            "{} addresses with {} ports each are too many for one search: name fewer of either",
            all.len(),
            ports.len()
        ));
    }
    p.of.store(n as u64, Relaxed);
    let (next, found) = (AtomicUsize::new(0), Mutex::new(Vec::new()));
    std::thread::scope(|s| {
        for _ in 0..TOGETHER.min(n) {
            s.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Relaxed);
                    if i >= n || p.stop.load(Relaxed) {
                        return;
                    }
                    let (host, port) = (&all[i / ports.len()], ports[i % ports.len()]);
                    if let Some(one) = probe(host, port, WAIT) {
                        found.lock().unwrap_or_else(|e| e.into_inner()).push((i, one));
                    }
                    p.done.fetch_add(1, Relaxed);
                }
            });
        }
    });
    let mut found = found.into_inner().unwrap_or_else(|e| e.into_inner());
    found.sort_by_key(|(i, _)| *i);
    Ok(found.into_iter().map(|(_, f)| f).collect())
}

/// Those that announce themselves on this network (`nucleus server
/// --announce`), each asked too: what is announced may be anybody's word.
pub fn announced(wait: Duration) -> Vec<Found> {
    let heard = nearby::listen(wait);
    let mut out: Vec<Found> = std::thread::scope(|s| {
        let all: Vec<_> = heard
            .into_iter()
            .map(|a| {
                s.spawn(move || {
                    // This machine's own is known by its nearest address.
                    let here = nearby::own(*a.ip()).then(|| probe("127.0.0.1", a.port(), WAIT)).flatten();
                    here.or_else(|| probe(&a.ip().to_string(), a.port(), WAIT))
                })
            })
            .collect();
        all.into_iter().filter_map(|t| t.join().ok()?).collect()
    });
    out.sort_by(|a, b| (&a.host, a.port).cmp(&(&b.host, b.port)));
    out.dedup_by(|a, b| (&a.host, a.port) == (&b.host, b.port));
    out
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Base {
    pub name: String,
    pub current: bool,
}

/// A node of the cluster this server is in.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Node {
    /// As text: it is longer than a number of JSON's may be.
    pub id: String,
    pub address: String,
    pub locality: String,
    pub state: String,
    /// The server asked.
    pub own: bool,
    /// It is the one that is asked to let a node go.
    pub driver: bool,
    /// The ranges it is needed for.
    pub voters: Option<u64>,
    pub leaders: Option<u64>,
    pub silent_ms: Option<u64>,
    pub release: String,
}

/// What a server tells of itself and the others.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Seen {
    pub kind: Option<Engine>,
    pub server: String,
    /// None: it does not tell which it has.
    pub databases: Option<Vec<Base>>,
    pub nodes: Vec<Node>,
    /// Whom it is a copy of.
    pub follows: Option<String>,
    /// How far behind, in seconds.
    pub behind: Option<f64>,
    /// How many are copies of it.
    pub followers: usize,
    /// Copies being filled: their names, and how many bytes each was sent.
    pub filling: Vec<(String, u64)>,
    pub reads: Vec<Reads>,
    /// They are the whole server's, not of the database asked.
    pub wide: bool,
}

/// Asks; what this server, or this login, does not know is left out.
pub fn look(s: &mut dyn Session, kind: Option<Kind>) -> Seen {
    let server = s.server();
    let engine = Engine::of(kind, &server);
    let mut out = Seen { kind: engine, server, wide: engine.is_some_and(Engine::wide), ..Seen::default() };
    match kind {
        Some(Kind::Nucleus) => nucleus(s, &mut out),
        Some(Kind::Postgres) => postgres(s, &mut out),
        Some(k @ (Kind::Mysql | Kind::Mariadb)) => out.databases = listed(s, k),
        _ => {}
    }
    others(&mut |sql| texts(s, sql), &mut out);
    out
}

/// The same of a DuckDB, which has it in the page's own session only.
pub fn look_here(ask: &mut links::Ask, server: &str) -> Seen {
    let mut out = Seen { kind: Engine::of(None, server), server: server.into(), ..Seen::default() };
    others(ask, &mut out);
    out
}

fn others(ask: &mut links::Ask, out: &mut Seen) {
    let Some(engine) = out.kind.filter(|e| !matches!(e, Engine::Nucleus | Engine::Postgres)) else { return };
    out.reads = links::seen(ask, engine);
    if let Some(all) = links::databases(ask, engine) {
        out.databases = Some(all.into_iter().map(|(name, current)| Base { name, current }).collect());
    }
}

fn listed(s: &mut dyn Session, kind: Kind) -> Option<Vec<Base>> {
    let all = databases::list(s, kind).ok()?;
    Some(all.into_iter().map(|d| Base { name: d.name, current: d.current }).collect())
}

/// Told as `true` or `t`.
fn yes(s: &str) -> bool {
    s.starts_with('t')
}

fn nucleus(s: &mut dyn Session, out: &mut Seen) {
    // From 0.5.0.
    if let Ok(all) = texts(s, "SELECT name, current FROM nc_catalog.databases ORDER BY name") {
        out.databases =
            Some(all.into_iter().map(|r| Base { current: yes(&r[1]), name: r[0].clone() }).collect());
    }
    let nodes = "SELECT address, locality, state, self, leaders, silent_ms, release, \
                 node_id, driver, voters FROM nc_catalog.nodes";
    for r in texts(s, nodes).unwrap_or_default() {
        out.nodes.push(Node {
            id: r[7].clone(),
            driver: yes(&r[8]),
            voters: r[9].parse().ok(),
            address: r[0].clone(),
            locality: r[1].clone(),
            state: r[2].clone(),
            own: yes(&r[3]),
            leaders: r[4].parse().ok(),
            silent_ms: r[5].parse().ok(),
            release: r[6].clone(),
        });
    }
    let copies = "SELECT role, peer, connected, lag_seconds FROM nc_catalog.replication";
    for r in texts(s, copies).unwrap_or_default() {
        if r[0] == "replica" {
            out.follows = Some(r[1].clone()).filter(|p| !p.is_empty());
            out.behind = r[3].parse().ok();
        } else if yes(&r[2]) {
            out.followers += 1;
        }
    }
    // From 0.5.0; none once the copy has all of it.
    let filling = "SELECT slot, seeded_bytes FROM nc_catalog.replication \
                   WHERE seeded_bytes IS NOT NULL AND branch = 'main' ORDER BY slot";
    for r in texts(s, filling).unwrap_or_default() {
        out.filling.extend(r[1].parse().ok().map(|n| (r[0].clone(), n)));
    }
    // How each is secured, from 0.5.0.
    let mut servers = |secured: &str| {
        let sql =
            format!("SELECT name, wrapper, options, {secured} FROM nc_catalog.foreign_servers ORDER BY name");
        texts(s, &sql)
    };
    for r in servers("secured").or_else(|_| servers("''")).unwrap_or_default() {
        out.reads.push(Reads { secured: r[3].clone(), ..reads(&r[0], &r[1], &items(&r[2])) });
    }
    let attached = texts(s, "SELECT server, name, options FROM nc_catalog.attached ORDER BY name");
    for r in attached.unwrap_or_default() {
        if let Some(of) = out.reads.iter_mut().find(|x| x.name == r[0]) {
            of.attached.push(r[1].clone());
            of.writable |= items(&r[2]).iter().any(|o| o == "writable=true");
        }
    }
}

/// How one server came to another, tried from the first.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Tried {
    pub reached: bool,
    /// Where it failed, in nucleus's word.
    pub at: String,
    pub message: String,
    pub ms: Option<f64>,
}

/// Whether nucleus reaches an address, asked of nucleus itself: that this
/// machine reaches both says nothing of the way between them. From 0.5.0,
/// and for its administrators.
pub fn reaches(ask: &mut links::Ask, address: &str) -> Result<Tried, String> {
    let sql = format!(
        "SELECT reached, failed_at, message, hint, time_ms FROM nc_try_address({})",
        links::nucleus_text(address)
    );
    let got = ask(&sql).map_err(|e| match &*e.code {
        "42883" => "This needs nucleus 0.5.0 or later: this server is older.".into(),
        _ => e.message,
    })?;
    let r = got.first().ok_or("the server told nothing")?;
    Ok(Tried {
        reached: yes(&r[0]),
        at: r[1].clone(),
        message: format!("{}\n{}", r[2], r[3]).trim().into(),
        ms: r[4].parse().ok(),
    })
}

/// Has a node hand over what it keeps and leave the cluster. Asked of the
/// server whose node is the driver; any other refuses, naming it.
pub fn take_out(s: &mut dyn Session, id: &str) -> Result<(), String> {
    let id: u64 = id.parse().map_err(|_| "no such node")?;
    texts(s, &format!("SELECT nc_decommission({id})")).map(|_| ()).map_err(|e| e.message)
}

/// One thing looked at, in servers that are to have the same.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Checked {
    /// `answers`, `nodes`, `ranges`, `written`, `read`, `removed`.
    pub what: &'static str,
    pub server: String,
    pub ok: bool,
    pub ms: Option<u64>,
    /// How many, where it is a number that tells; or what was wrong.
    pub count: Option<u64>,
    pub message: String,
}

impl Checked {
    fn new(what: &'static str, server: &str, ok: bool) -> Self {
        Self { what, server: server.into(), ok, ms: None, count: None, message: String::new() }
    }

    fn bad(what: &'static str, server: &str, message: String) -> Self {
        Self { message, ..Self::new(what, server, false) }
    }
}

/// A server's name, and a session at it, or why there is none.
pub type Reached = (String, Result<Box<dyn Session>, String>);

/// How long a row may take to be seen in the others.
const SEEN: Duration = Duration::from_secs(10);

/// Whether servers of one cluster, or a server and its copies, work
/// together. With `write`, a row written through one is read through each of
/// the others, in a table of its own, dropped afterwards.
pub fn check(servers: Vec<Reached>, write: bool) -> Vec<Checked> {
    let mut out = Vec::new();
    let mut live: Vec<(String, Box<dyn Session>)> = Vec::new();
    for (name, s) in servers {
        let since = Instant::now();
        match s.and_then(|mut s| texts(&mut *s, "SELECT 1").map(|_| s).map_err(|e| e.message)) {
            Ok(s) => {
                let ms = Some(since.elapsed().as_millis() as u64);
                out.push(Checked { ms, ..Checked::new("answers", &name, true) });
                live.push((name, s));
            }
            Err(e) => out.push(Checked::bad("answers", &name, e)),
        }
    }
    let count =
        |s: &mut dyn Session, sql: &str| -> Option<u64> { texts(s, sql).ok()?.first()?[0].parse().ok() };
    for (name, s) in &mut live {
        let silent = "SELECT count(*) FROM nc_catalog.nodes WHERE state <> 'gone' AND NOT self \
                      AND silent_ms > 5000";
        let all = count(&mut **s, "SELECT count(*) FROM nc_catalog.nodes WHERE state <> 'gone'");
        let Some(all) = all.filter(|n| *n > 1) else { continue };
        let quiet = count(&mut **s, silent).unwrap_or(0);
        out.push(Checked { count: Some(quiet), ..Checked::new("nodes", name, quiet == 0) });
        // One is enough to tell of the ranges, which are the whole cluster's.
        if out.iter().any(|c| c.what == "ranges") {
            continue;
        }
        let ranges = texts(&mut **s, "SELECT voters, leader::text FROM nc_catalog.cluster_ranges");
        let Ok(ranges) = ranges else { continue };
        let wanted = all.min(3) as usize;
        let short = ranges.iter().filter(|r| r[1].is_empty() || r[0].split(',').count() < wanted).count();
        out.push(Checked { count: Some(short as u64), ..Checked::new("ranges", name, short == 0) });
    }
    if write && live.len() > 1 {
        written(&mut live, &mut out);
    }
    for (_, s) in live {
        s.leave();
    }
    out
}

fn written(live: &mut [(String, Box<dyn Session>)], out: &mut Vec<Checked>) {
    let mut n = [0; 6];
    getrandom::fill(&mut n).expect("random numbers");
    let table = format!("workbench_check_{}", n.iter().map(|b| format!("{b:02x}")).collect::<String>());
    let (mut by, mut why) = (None, String::new());
    for (i, (_, s)) in live.iter_mut().enumerate() {
        match texts(&mut **s, &format!("CREATE TABLE {table} (id bigint PRIMARY KEY)")) {
            Ok(_) => {
                by = Some(i);
                break;
            }
            // A copy takes none: the next is asked.
            Err(e) => why = e.message,
        }
    }
    let Some(by) = by else {
        return out.push(Checked::bad("written", "", why));
    };
    let since = Instant::now();
    let name = live[by].0.clone();
    match texts(&mut *live[by].1, &format!("INSERT INTO {table} VALUES (1)")) {
        Ok(_) => {
            let ms = Some(since.elapsed().as_millis() as u64);
            out.push(Checked { ms, ..Checked::new("written", &name, true) });
            for (i, (name, s)) in live.iter_mut().enumerate() {
                if i == by {
                    continue;
                }
                let since = Instant::now();
                let seen = loop {
                    match texts(&mut **s, &format!("SELECT id FROM {table}")) {
                        Ok(r) if r.len() == 1 => break Ok(()),
                        _ if since.elapsed() < SEEN => std::thread::sleep(Duration::from_millis(50)),
                        Ok(_) => break Err(String::new()),
                        Err(e) => break Err(e.message),
                    }
                };
                let ms = Some(since.elapsed().as_millis() as u64);
                out.push(match seen {
                    Ok(()) => Checked { ms, ..Checked::new("read", name, true) },
                    Err(e) => Checked { ms, ..Checked::bad("read", name, e) },
                });
            }
        }
        Err(e) => out.push(Checked::bad("written", &name, e.message)),
    }
    if let Err(e) = texts(&mut *live[by].1, &format!("DROP TABLE {table}")) {
        out.push(Checked::bad("removed", &name, format!("{table}: {}", e.message)));
    }
}

fn postgres(s: &mut dyn Session, out: &mut Seen) {
    out.databases = listed(s, Kind::Postgres);
    let follows = "SELECT sender_host::text, sender_port::text FROM pg_stat_wal_receiver";
    if let Some(r) = texts(s, follows).unwrap_or_default().first() {
        out.follows = (!r[0].is_empty()).then(|| format!("{}:{}", r[0], r[1]));
    }
    let copies = texts(s, "SELECT count(*)::text FROM pg_stat_replication");
    out.followers = copies.ok().and_then(|r| r.first()?[0].parse().ok()).unwrap_or(0);
    let servers = "SELECT s.srvname::text, w.fdwname::text, array_to_string(s.srvoptions, chr(10)) \
                   FROM pg_foreign_server s JOIN pg_foreign_data_wrapper w ON w.oid = s.srvfdw ORDER BY 1";
    for r in texts(s, servers).unwrap_or_default() {
        out.reads.push(reads(&r[0], &r[1], &r[2].lines().map(String::from).collect::<Vec<_>>()));
    }
}

fn reads(name: &str, wrapper: &str, options: &[String]) -> Reads {
    let of = |k: &str| {
        options.iter().find_map(|o| o.split_once('=').filter(|(n, _)| *n == k)).map_or("", |(_, v)| v)
    };
    let (mut host, mut port, mut database) =
        (of("host").to_string(), of("port").parse().ok(), of("dbname").to_string());
    // What each wrapper calls it; by its usual name, which it may not have.
    let kind = [
        ("mysql", Engine::Mysql),
        ("tds", Engine::Sqlserver),
        ("sqlserver", Engine::Sqlserver),
        ("oracle", Engine::Oracle),
        ("postgres", Engine::Postgres),
        ("clickhouse", Engine::Clickhouse),
        ("trino", Engine::Trino),
        ("nucleus", Engine::Nucleus),
    ]
    .into_iter()
    .find(|(n, _)| wrapper.contains(n))
    .map(|(_, k)| k);
    match kind {
        // Nucleus's own is called `sqlserver`, and says it as the others do.
        Some(Engine::Sqlserver) if wrapper != "sqlserver" => {
            (host, database) = (of("servername").into(), of("database").into())
        }
        Some(Engine::Oracle) => (host, port, database) = links::oracle_at(of("dbserver")),
        // Nucleus's bridge: what is behind it, it does not say.
        None if wrapper == "odbc" => (host, port, database) = Default::default(),
        // Nucleus takes the port by whether the link is encrypted.
        Some(k @ (Engine::Clickhouse | Engine::Trino)) if port.is_none() => {
            let near = matches!(&*host, "localhost" | "::1") || host.starts_with("127.");
            let open = of("tls") == "off" || of("tls").is_empty() && near;
            port = Some(match (k, open) {
                (Engine::Trino, true) => 8080,
                (Engine::Trino, false) => 443,
                (_, true) => 8123,
                (_, false) => 8443,
            });
        }
        _ => {}
    }
    Reads { name: name.into(), wrapper: wrapper.into(), kind, host, port, database, ..Reads::default() }
}

/// An array's texts, as it is shown: `{a,"b, c"}` or `[a, b]`.
fn items(array: &str) -> Vec<String> {
    let inner = array.trim().trim_start_matches(['{', '[']).trim_end_matches(['}', ']']);
    let (mut out, mut one, mut quoted) = (Vec::new(), String::new(), false);
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => quoted = !quoted,
            '\\' if quoted => one.extend(chars.next()),
            ',' if !quoted => out.push(std::mem::take(&mut one)),
            ' ' if !quoted && one.is_empty() => {}
            c => one.push(c),
        }
    }
    if !one.is_empty() {
        out.push(one);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn where_to_search() {
        assert_eq!(addresses("10.0.0.0/30").unwrap(), ["10.0.0.1", "10.0.0.2"]);
        assert_eq!(addresses("10.0.0.7/32, db-1.local").unwrap(), ["10.0.0.7", "db-1.local"]);
        assert_eq!(addresses("10.0.0.254-10.0.1.1").unwrap().len(), 4);
        assert_eq!(addresses("10.0.0.5-7 10.0.0.6").unwrap(), ["10.0.0.5", "10.0.0.6", "10.0.0.7"]);
        assert_eq!(addresses("::1").unwrap(), ["::1"]);
        for wrong in ["", "10.0.0.0/8", "0.0.0.0/0", "10.0.0.9-3", "10.0.0.0/33", "a/24", "x y$"] {
            assert!(addresses(wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn which_ports() {
        assert_eq!(ports(" ").unwrap(), [20035]);
        assert_eq!(ports("20036, 20035 20036").unwrap(), [20035, 20036]);
        let range = |t: &str| ports(t).map(|p| (p[0], p[p.len() - 1], p.len()));
        assert_eq!(range("20130-20150").unwrap(), (20130, 20150, 21));
        assert_eq!(range("201*").unwrap(), (20100, 20199, 100));
        assert_eq!(range("2013*, 20035").unwrap(), (20035, 20139, 11));
        assert_eq!(range("6553*").unwrap(), (65530, 65535, 6));
        for wrong in ["0", "65536", "20150-20130", "80*", "*", "20135*", "01*", "2x*", "+1", "a", "1-2-3"] {
            assert!(ports(wrong).is_err(), "{wrong}");
        }
        let many = search("10.0.0.0/20", &ports("20*").unwrap(), &Progress::default());
        assert!(many.unwrap_err().contains("too many"));
    }

    #[test]
    fn known_by_its_answer() {
        let older = b"E\x20\0\0\0\x05\0\0\x0008P01\x0e\0\0\0expected Hello";
        assert_eq!(identity(older), Some(Found::default()));
        let mut new = b"i\x19\0\0\0\x07\0\0\0nucleus\x01\0\x12\0\x01\x05\0\0\x000.5.0".to_vec();
        assert!(whole(&new) && !whole(&new[..new.len() - 1]));
        let said = Found { tls: Some(true), release: "0.5.0".into(), ..Found::default() };
        assert_eq!(identity(&new), Some(said.clone()));
        // A later one may say more.
        new.extend_from_slice(b"more");
        assert_eq!(identity(&new), Some(said));
        assert_eq!(identity(b"HTTP/1.1 400 Bad Request"), None);
        assert_eq!(identity(b"i\x04\0\0\0\xff\xff\xff\xff"), None);
        assert_eq!(identity(b""), None);
    }

    #[test]
    fn where_a_link_leads() {
        let of = |w: &str, o: &[&str]| {
            let r = reads("x", w, &o.iter().map(|s| s.to_string()).collect::<Vec<_>>());
            (r.kind, r.host, r.port, r.database)
        };
        let erp = (Some(Engine::Sqlserver), "db".into(), Some(1433), "erp".into());
        assert_eq!(of("sqlserver", &["host=db", "port=1433", "dbname=erp"]), erp);
        assert_eq!(of("tds_fdw", &["servername=db", "port=1433", "database=erp"]), erp);
        assert_eq!(of("trino", &["host=t", "dbname=hive"]).2, Some(443));
        assert_eq!(of("clickhouse", &["host=127.0.0.1"]).2, Some(8123));
        assert_eq!(of("clickhouse", &["host=c", "tls=unverified"]).2, Some(8443));
    }

    #[test]
    fn tried_from_there() {
        let mut said = String::new();
        let row = ["f", "tls", "no certificate", "give it one", "3.5"].map(String::from).to_vec();
        let got = reaches(
            &mut |sql| {
                said = sql.into();
                Ok(vec![row.clone()])
            },
            "it's:1",
        );
        assert!(said.ends_with("nc_try_address('it''s:1')"), "{said}");
        let message = "no certificate\ngive it one".into();
        assert_eq!(got, Ok(Tried { reached: false, at: "tls".into(), message, ms: Some(3.5) }));
    }

    #[test]
    fn options_told() {
        assert_eq!(items(r#"{host=db,"dbname=a, \"b\""}"#), ["host=db", r#"dbname=a, "b""#]);
        assert_eq!(items("[host=db, port=1]"), ["host=db", "port=1"]);
        assert!(items("{}").is_empty());
    }
}
