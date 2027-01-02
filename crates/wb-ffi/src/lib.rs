// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! The core's C interface. Requests and answers are JSON, windows of rows
//! are binary ([`wb_core::store::ResultSet::window`]). Everything returns
//! at once but `value`, the drivers' library and what is remembered, which use the disk and
//! are called off the UI's thread. Text positions are UTF-16 units, as Dart's.

use std::collections::{HashMap, HashSet};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use wb_core::driver::{Failure, Session, TableColumn, Target};
use wb_core::export::{self, Options};
use wb_core::gate::{self, Gate};
use wb_core::home::{Entry, Forgetful, Home, Keychain, Saved, Vault};
use wb_core::library::Library;
use wb_core::session::{Conn, Limits, Link, Opener, Run};
use wb_core::sort::{self, Progress};
use wb_core::store::{ColumnInfo, ResultSet};
use wb_core::{
    admin, building, colour, compare, complete, databases, design, diagram, drawing, edit, filter, find,
    guard, import, known, links, network, objects, params, places, pretty, quality, renaming, routines, rows,
    schedules, script, seed, simulate, sql, stats, stepping, tunnel, types, update,
};
#[cfg(not(any(target_os = "android", target_os = "ios")))]
use wb_core::{fetch, maven};
use wb_core::{migrate, migrations};

type SharedOpener = Arc<dyn Fn() -> Result<Box<dyn Session>, Failure> + Send + Sync>;

#[derive(Default)]
struct App {
    conns: HashMap<u64, Arc<Conn>>,
    /// How each was opened: for a session beside it.
    openers: HashMap<u64, SharedOpener>,
    /// Those that are only to read.
    guarded: HashSet<u64>,
    runs: HashMap<u64, (u64, Arc<Run>)>,
    /// Runs shown in another order than theirs.
    sorted: HashMap<u64, Arc<ResultSet>>,
    /// Work under way, by the number the UI gave it.
    jobs: HashMap<u64, Arc<Progress>>,
    /// Disconnected, their sessions perhaps not closed yet.
    leaving: Vec<Arc<Conn>>,
    /// A newer version, to be put in place when this one ends.
    update: Option<update::Ready>,
}

fn app() -> MutexGuard<'static, App> {
    static A: OnceLock<Mutex<App>> = OnceLock::new();
    A.get_or_init(Mutex::default).lock().unwrap_or_else(|e| e.into_inner())
}

/// A run's rows in the order they are shown in.
fn shown(run: u64) -> Option<Arc<ResultSet>> {
    let a = app();
    a.sorted.get(&run).cloned().or_else(|| a.runs.get(&run).and_then(|(_, r)| r.result()))
}

/// Does `f`, its progress there to ask for and to stop by its number.
fn job<T>(id: u64, f: impl FnOnce(&Progress) -> T) -> T {
    let p = Arc::<Progress>::default();
    app().jobs.insert(id, Arc::clone(&p));
    let r = catch_unwind(AssertUnwindSafe(|| f(&p)));
    app().jobs.remove(&id);
    r.unwrap_or_else(|e| std::panic::resume_unwind(e))
}

/// Refuses what writes over a connection that is only to read.
fn may_write(conn: u64) -> Result<(), String> {
    if app().guarded.contains(&conn) {
        return Err("This connection only reads: that is set where it is saved.".into());
    }
    Ok(())
}

/// Whether every statement of `text` only reads.
fn only_reads(c: &Conn, text: &str) -> bool {
    let caps = c.status().caps;
    let also: Vec<&str> =
        [&caps.explain, &caps.measure, &caps.check].into_iter().flatten().map(|s| &**s).collect();
    sql::statements_in(text, &caps.syntax).into_iter().all(|s| guard::reads(&text[s], &caps.syntax, &also))
}

/// Has the server refuse writes too, where it can.
fn guarded(opener: SharedOpener) -> SharedOpener {
    Arc::new(move || {
        let mut s = opener()?;
        guard::protect(&mut *s)?;
        Ok(s)
    })
}

/// Runs a statement; how many rows it touched.
fn exec(c: &Conn, sql: &str) -> Result<u64, String> {
    let r = c.run(sql, 1);
    let mut pause = 1;
    loop {
        let s = r.status();
        if s.phase.over() {
            return s.error.map_or(Ok(s.count), |e| Err(e.message));
        }
        std::thread::sleep(std::time::Duration::from_millis(pause));
        pause = (pause * 2).min(50);
    }
}

fn next() -> u64 {
    static N: AtomicU64 = AtomicU64::new(1);
    N.fetch_add(1, Ordering::Relaxed)
}

fn to_byte(s: &str, utf16: usize) -> usize {
    let mut n = 0;
    for (i, c) in s.char_indices() {
        if n >= utf16 {
            return i;
        }
        n += c.len_utf16();
    }
    s.len()
}

fn to_utf16(s: &str, byte: usize) -> usize {
    s[..byte].encode_utf16().count()
}

/// The app's own folder, and whether passwords are kept in memory only: set
/// by `init`, for tests.
static DATA: Mutex<Option<(PathBuf, bool)>> = Mutex::new(None);

fn data() -> Result<(PathBuf, bool), String> {
    match &*DATA.lock().unwrap_or_else(|e| e.into_inner()) {
        Some(d) => Ok(d.clone()),
        None => Ok((wb_core::library::data_dir()?, false)),
    }
}

fn library() -> Result<Library, String> {
    Library::open(&data()?.0)
}

/// What the workbench remembers; opened when first asked for, and again
/// after a failure (another window may have had it).
fn home() -> Result<Arc<Home>, String> {
    static H: Mutex<Option<Arc<Home>>> = Mutex::new(None);
    let mut h = H.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(h) = &*h {
        return Ok(Arc::clone(h));
    }
    let (data, forgetful) = data()?;
    let vault: Box<dyn Vault> = if forgetful { Box::new(Forgetful::default()) } else { Box::new(Keychain) };
    let new = Arc::new(Home::open(&data, vault)?);
    *h = Some(Arc::clone(&new));
    Ok(new)
}

/// For the log's own thread: an entry, or whom to tell that all before is in.
enum Logged {
    Entry(Box<Entry>),
    Till(std::sync::mpsc::Sender<()>),
}

fn to_log(m: Logged) {
    static T: OnceLock<std::sync::mpsc::Sender<Logged>> = OnceLock::new();
    let _ = T
        .get_or_init(|| {
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                for m in rx {
                    match m {
                        Logged::Entry(e) => {
                            if let Err(why) = home().and_then(|h| h.log(&e)) {
                                eprintln!("the log: {why}");
                            }
                        }
                        Logged::Till(done) => drop(done.send(())),
                    }
                }
            });
            tx
        })
        .send(m);
}

/// Hands an entry to the log's own thread.
fn log(e: Entry) {
    to_log(Logged::Entry(Box::new(e)));
}

/// What ran, with what was handed to the log before; not waited for longer
/// than a user would.
fn ran() -> Result<Vec<String>, String> {
    let (tx, rx) = std::sync::mpsc::channel();
    to_log(Logged::Till(tx));
    let _ = rx.recv_timeout(std::time::Duration::from_secs(2));
    home()?.ran()
}

/// Opens a session with the drivers of [`library`].
fn open(target: &Target) -> Result<Box<dyn Session>, Failure> {
    wb_core::connect(target, &data().map_err(Failure::lost)?.0)
}

/// The gate for agents, while it is open.
fn gate() -> MutexGuard<'static, Option<Gate>> {
    static G: Mutex<Option<Gate>> = Mutex::new(None);
    G.lock().unwrap_or_else(|e| e.into_inner())
}

/// What agents reach: what the workbench remembers.
struct ForAgents;

const BRANCHES: &str = "agent_branches";

impl gate::Host for ForAgents {
    fn connections(&self) -> Result<Vec<Saved>, String> {
        home()?.connections()
    }
    fn open(&self, id: &str, branch: Option<&str>) -> Result<Box<dyn Session>, Failure> {
        let t = home().map_err(Failure::lost)?.target(id)?;
        open_in(t, branch, None)
    }
    fn queries(&self) -> Result<Vec<params::Query>, String> {
        home()?.queries()
    }
    fn notes(&self, place: &str) -> Vec<known::Note> {
        home().and_then(|h| h.notes(place)).unwrap_or_default()
    }
    fn log(&self, e: Entry) {
        log(e);
    }
    fn branches(&self) -> HashMap<String, Vec<String>> {
        let kept = home().and_then(|h| h.setting(BRANCHES)).ok().flatten();
        kept.and_then(|b| serde_json::from_value(b).ok()).unwrap_or_default()
    }
    fn keep_branches(&self, all: &HashMap<String, Vec<String>>) {
        if let Err(why) = home().and_then(|h| h.set_setting(BRANCHES, &json!(all))) {
            eprintln!("the agents' branches: {why}");
        }
    }
}

/// Opens it on a branch, or in another database of the same server with the
/// same login.
fn open_in(t: Target, branch: Option<&str>, to: Option<&str>) -> Result<Box<dyn Session>, Failure> {
    wb_core::connect_in(t, branch, to, &data().map_err(Failure::lost)?.0)
}

/// A session of its own where a question about a network says: a page's
/// connection, a saved one, or a server of a simulated network.
fn reach(q: &Value, changes: bool) -> Result<Box<dyn Session>, String> {
    if let Some(id) = q["conn"].as_u64() {
        if changes {
            may_write(id)?;
        }
        let opener = app().openers.get(&id).cloned().ok_or("no such connection")?;
        return opener().map_err(|e| e.message);
    }
    if q["target"].is_object() {
        let target: Target = serde_json::from_value(q["target"].clone()).map_err(|e| e.to_string())?;
        return open(&target).map_err(|e| e.message);
    }
    let id = q["saved"].as_str().ok_or("no `saved`")?;
    let reads = home()?.connections()?.iter().any(|c| c.id == id && c.target["read_only"] == true);
    if reads && changes {
        return Err("This connection only reads: that is set where it is saved.".into());
    }
    let mut s = open(&home()?.target(id).map_err(|e| e.message)?).map_err(|e| e.message)?;
    if reads {
        guard::protect(&mut *s).map_err(|e| e.message)?;
    }
    Ok(s)
}

/// The statements of a change of a role, or of a database.
fn steps(kind: design::Kind, change: &Value) -> Result<Vec<admin::Step>, String> {
    let wrong = |e: serde_json::Error| e.to_string();
    if change["on"] == "databases" {
        return databases::statements(kind, &serde_json::from_value(change.clone()).map_err(wrong)?);
    }
    admin::statements(kind, &serde_json::from_value(change.clone()).map_err(wrong)?)
}

fn kind_of(c: &Conn) -> Result<design::Kind, String> {
    c.status().caps.admin.map(|a| a.kind).ok_or_else(|| "this server cannot be looked after here".into())
}

/// A link made or dropped, or what is asked for it, in the database `run`
/// runs in.
fn linking(q: &Value, engine: links::Engine, run: &mut links::Ask) -> Result<Value, String> {
    let given = |k: &str| q[k].as_str().unwrap_or_default();
    match given("op") {
        "network_tables" => {
            let got = links::tables(run, engine, given("database"), given("schema"));
            Ok(json!(got.map_err(|e| e.message)?))
        }
        // Told: that it cannot be tried, that it is reached, or why it is not.
        "network_try" => Ok(match links::tried(run, engine, given("name")) {
            None => json!({"known": false}),
            Some(got) => json!({"known": true, "failed": got.err()}),
        }),
        "network_reaches" => Ok(json!(network::reaches(run, given("address"))?)),
        "network_drop" => {
            let steps = links::unlink(run, engine, given("name"))?;
            if q["go"] == true {
                links::apply(run, engine, &steps)?;
            }
            Ok(json!(steps.into_iter().map(|s| s.shown).collect::<Vec<_>>()))
        }
        _ => {
            let link = serde_json::from_value(q["link"].clone()).map_err(|e| e.to_string())?;
            links::make(run, engine, &link)?;
            // Made, but is the other one reached from there?
            Ok(json!(links::reached(run, engine, &link).err()))
        }
    }
}

/// The columns' names, in small letters; the rows, null where NULL.
type Answer = (Vec<String>, Vec<Vec<Option<String>>>);

/// Runs a statement and waits for all of its rows.
fn ask(c: &Conn, sql: &str, most: u64) -> Result<Answer, String> {
    let (columns, rows) = whole(&c.run(sql, most))?;
    Ok((columns.iter().map(|c| c.name.to_lowercase()).collect(), rows))
}

type Line = Vec<Option<String>>;

/// Waits until it is connected: before that nothing is known of its database,
/// neither how its SQL is read nor what it can do.
fn connected(c: &Conn, stop: impl Fn() -> bool) -> Result<(), String> {
    loop {
        let s = c.status();
        match s.link {
            Link::Connecting if stop() => return Err("stopped".into()),
            Link::Connecting => std::thread::sleep(Duration::from_millis(3)),
            Link::Lost | Link::Closed => {
                return Err(s.error.map_or_else(|| "it is not connected".into(), |e| e.message));
            }
            _ => return Ok(()),
        }
    }
}

/// Waits for a run's end, stopping it when `p` says so.
fn over(c: &Conn, r: &Arc<Run>, p: &Progress) -> Result<(), String> {
    loop {
        let s = r.status();
        if s.phase.over() {
            return s.error.map_or(Ok(()), |e| Err(e.message));
        }
        if p.stop.load(std::sync::atomic::Ordering::Relaxed) {
            c.cancel(r);
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// All a run gives, once it is over.
fn whole(r: &Run) -> Result<(Vec<ColumnInfo>, Vec<Line>), String> {
    let mut pause = 1;
    let s = loop {
        let s = r.status();
        if s.phase.over() {
            break s;
        }
        std::thread::sleep(std::time::Duration::from_millis(pause));
        pause = (pause * 2).min(50);
    };
    if let Some(e) = s.error {
        return Err(e.message);
    }
    let Some(set) = r.result() else { return Ok(Default::default()) };
    let mut rows = Vec::new();
    for row in 0..s.usage.map_or(0, |u| u.rows) {
        let line: Result<Vec<_>, _> = (0..set.columns.len()).map(|c| set.value(row, c)).collect();
        rows.push(line.map_err(|e| e.to_string())?);
    }
    Ok((set.columns.clone(), rows))
}

fn answer(q: &Value) -> Result<Value, String> {
    let text = |k: &str| q[k].as_str().ok_or_else(|| format!("{k}: a text is needed"));
    let number = |k: &str| q[k].as_u64().ok_or_else(|| format!("{k}: a number is needed"));
    let conn = || {
        let id = number("conn")?;
        app().conns.get(&id).cloned().ok_or_else(|| "no such connection".to_string())
    };
    let syntax = || Ok::<_, String>(conn()?.status().caps.syntax);
    let run = || {
        let id = number("run")?;
        app().runs.get(&id).cloned().ok_or_else(|| "no such run".to_string())
    };
    let json = |v: &dyn erased::Json| v.json();
    let table = |k: &str| {
        serde_json::from_value::<Option<design::TableDesign>>(q[k].clone()).map_err(|e| e.to_string())
    };
    macro_rules! given {
        ($k:expr) => {
            serde_json::from_value(q[$k].clone()).map_err(|e| e.to_string())?
        };
    }
    Ok(match text("op")? {
        "connect" => {
            let branch = q["branch"].as_str().map(str::to_string);
            let database = q["database"].as_str().map(str::to_string);
            let opener: SharedOpener = if let Some(id) = q["saved"].as_str() {
                // On the connection's thread: the keychain may ask the user.
                let id = id.to_string();
                Arc::new(move || {
                    let t = home().map_err(Failure::lost)?.target(&id)?;
                    open_in(t, branch.as_deref(), database.as_deref())
                })
            } else {
                let target: Target =
                    serde_json::from_value(q["target"].clone()).map_err(|e| e.to_string())?;
                Arc::new(move || open_in(target.clone(), branch.as_deref(), database.as_deref()))
            };
            let limits = Limits { spill: PathBuf::from(text("temp")?), memory: number("memory")? as usize };
            let id = next();
            let reads = q["read_only"] == true;
            let opener = if reads { guarded(opener) } else { opener };
            let own = Arc::clone(&opener);
            let own = Box::new(move || own()) as Opener;
            let c = if q["later"] == true { Conn::later(own, limits) } else { Conn::open(own, limits) };
            let mut a = app();
            a.conns.insert(id, Arc::new(c));
            a.openers.insert(id, opener);
            if reads {
                a.guarded.insert(id);
            }
            drop(a);
            json!(id)
        }
        // What `sql` would do here, before it is run.
        "check" => {
            let (c, sql) = (conn()?, text("sql")?);
            json!({
                "writes": !only_reads(&c, sql),
                "dangers": json(&guard::dangers(sql, &c.status().caps.syntax)),
            })
        }
        "conn" => json(&conn()?.status()),
        "catalog" => {
            let c = conn()?;
            let (mut out, syntax) = (json(&*c.catalog()), c.status().caps.syntax);
            for t in out["tables"].as_array_mut().into_iter().flatten() {
                let path = syntax.path(t["schema"].as_str().unwrap_or(""), t["name"].as_str().unwrap_or(""));
                t["sql"] = path.into();
            }
            out
        }
        "refresh" => {
            conn()?.refresh();
            Value::Null
        }
        "schema" => {
            conn()?.choose_schema(text("name")?);
            Value::Null
        }
        "init" => {
            let d = (PathBuf::from(text("data")?), q["forgetful"].as_bool() == Some(true));
            *DATA.lock().unwrap_or_else(|e| e.into_inner()) = Some(d);
            Value::Null
        }
        "log" => {
            let e: Entry = serde_json::from_value(q["entry"].clone()).map_err(|e| e.to_string())?;
            let shown = sql::redacted(&e.sql);
            log(e);
            json!(shown)
        }
        "disconnect" => {
            let id = number("conn")?;
            let c = {
                let mut a = app();
                a.leaving.retain(|c| !c.is_gone());
                a.openers.remove(&id);
                a.guarded.remove(&id);
                a.conns.remove(&id)
            };
            if let Some(c) = c {
                c.abandon();
                app().leaving.push(c);
            }
            Value::Null
        }
        // The app ends: every connection is closed, those left just before
        // too; what does not answer is not waited for long.
        "leave" => {
            *gate() = None;
            let all = {
                let mut a = app();
                a.runs.clear();
                a.sorted.clear();
                a.openers.clear();
                a.jobs.values().for_each(|j| j.stop.store(true, Ordering::Relaxed));
                let open: Vec<_> = a.conns.drain().map(|(_, c)| c).collect();
                open.iter().for_each(|c| c.abandon());
                a.leaving.drain(..).chain(open).collect::<Vec<_>>()
            };
            let until = Instant::now() + Duration::from_secs(3);
            let left = || all.iter().filter(|c| !c.is_gone()).count();
            while left() > 0 && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(10));
            }
            json!(left())
        }
        "run" => {
            let (c, sql) = (conn()?, text("sql")?);
            if !only_reads(&c, sql) {
                may_write(number("conn")?)?;
            }
            let r =
                if q["live"].as_bool() == Some(true) { c.live(sql) } else { c.run(sql, number("limit")?) };
            let id = next();
            app().runs.insert(id, (number("conn")?, r));
            json!(id)
        }
        "status" => {
            let (_, r) = run()?;
            let mut s = json(&r.status());
            s["columns"] = r.result().map_or(Value::Null, |set| json(&set.columns));
            s
        }
        "progress" => match app().jobs.get(&number("job")?) {
            Some(p) => json!([
                p.done.load(Ordering::Relaxed),
                p.of.load(Ordering::Relaxed),
                *p.note.lock().unwrap_or_else(|e| e.into_inner())
            ]),
            None => Value::Null,
        },
        "stop" => {
            if let Some(p) = app().jobs.get(&number("job")?) {
                p.stop.store(true, Ordering::Relaxed);
            }
            Value::Null
        }
        "cancel" => {
            let (c, r) = run()?;
            let c = app().conns.get(&c).cloned();
            if let Some(c) = c {
                c.cancel(&r);
            }
            Value::Null
        }
        "gate_open" => {
            let limits = Limits { spill: PathBuf::from(text("temp")?), memory: 16 << 20 };
            // The old one's port is free only when it is gone.
            *gate() = None;
            let port = q["port"].as_u64().and_then(|p| u16::try_from(p).ok()).unwrap_or(gate::PORT);
            let new = Gate::open(Arc::new(ForAgents), &data()?.0, port, limits)?;
            let s = new.status();
            *gate() = Some(new);
            s
        }
        "gate_close" => {
            *gate() = None;
            Value::Null
        }
        "gate" => gate().as_ref().map_or(Value::Null, Gate::status),
        "gate_version" => json!(gate().as_ref().map_or(0, Gate::version)),
        "gate_answer" | "gate_dismiss" | "gate_renew" => {
            let g = gate();
            let g = g.as_ref().ok_or("agents are not let in now")?;
            match text("op")? {
                "gate_answer" => {
                    g.answer(text("id")?, q["yes"] == true, q["words"].as_str().unwrap_or(""))?
                }
                "gate_renew" => g.renew()?,
                _ => g.dismiss(text("id")?),
            }
            Value::Null
        }
        "gate_drop_branch" => {
            // It talks to the server: not while others wait for the gate.
            let handle = gate().as_ref().map(Gate::handle).ok_or("agents are not let in now")?;
            handle.drop_branch(text("saved")?, text("name")?)?;
            Value::Null
        }
        "forget" => {
            let id = number("run")?;
            let gone = {
                let mut a = app();
                (a.runs.remove(&id), a.sorted.remove(&id))
            };
            // Large results take a moment to free.
            std::thread::spawn(move || drop(gone));
            Value::Null
        }
        "value" => {
            let set = shown(number("run")?).ok_or("no result")?;
            let v = set.value(number("row")?, number("column")? as usize);
            json!(v.map_err(|e| e.to_string())?)
        }
        // Off the UI's thread, as what follows.
        "sort" => {
            let id = number("run")?;
            let (_, r) = run()?;
            let set = r.result().ok_or("no result")?;
            let conditions: Vec<filter::Condition> = match &q["filter"] {
                Value::Null => Vec::new(),
                f => serde_json::from_value(f.clone()).map_err(|e| e.to_string())?,
            };
            let (memory, temp) = (number("memory")? as usize, PathBuf::from(text("temp")?));
            let down = q["descending"].as_bool() == Some(true);
            // Without a column: as the server gave it.
            let new = job(number("job")?, |p| {
                let mut new = None;
                if !conditions.is_empty() {
                    new = Some(filter::filtered(&set, &conditions, memory, temp.clone(), p)?);
                    p.done.store(0, Ordering::Relaxed);
                }
                if let Some(c) = q["column"].as_u64() {
                    let of = new.as_ref().unwrap_or(&set);
                    new = Some(sort::sorted(of, c as usize, down, memory, temp, p)?);
                }
                Ok::<_, std::io::Error>(new)
            })
            .map_err(|e| e.to_string())?;
            let rows = new.as_ref().unwrap_or(&set).usage().rows;
            let mut a = app();
            // Forgotten meanwhile: nothing keeps it.
            let old = match new {
                Some(s) if a.runs.contains_key(&id) => a.sorted.insert(id, s),
                _ => a.sorted.remove(&id),
            };
            drop(a);
            drop(old);
            json!(rows)
        }
        // A result's cells changed: of which table it is, the statements,
        // and their running. The last waits for the server.
        "related" => {
            let (id, _) = run()?;
            let c = app().conns.get(&id).cloned().ok_or("the connection is closed")?;
            let set = shown(number("run")?).ok_or("no result")?;
            let caps = c.status().caps;
            let db = caps.design.as_ref().map_or(design::Kind::Postgres, |d| d.kind);
            let at = (number("row")?, number("column")? as usize);
            json(&edit::related(db, &caps.syntax, &c.catalog(), text("sql")?, &set, at)?)
        }
        "source" | "given" | "edit_script" | "edit_apply" => {
            let (id, _) = run()?;
            let c = app().conns.get(&id).cloned().ok_or("the connection is closed")?;
            may_write(id)?;
            let set = shown(number("run")?).ok_or("no result")?;
            let caps = c.status().caps;
            if text("op")? == "given" {
                return Ok(json(&edit::given(text("sql")?, &caps.syntax, &c.catalog(), &set.columns)?));
            }
            let of = edit::source(text("sql")?, &caps.syntax, &c.catalog(), &set.columns)?;
            if text("op")? == "source" {
                return Ok(json(&of));
            }
            let changes: Vec<edit::Change> =
                serde_json::from_value(q["changes"].clone()).map_err(|e| e.to_string())?;
            let kind = caps.design.as_ref().map(|d| d.kind);
            let db = kind.unwrap_or(design::Kind::Postgres);
            let all = edit::statements(db, &caps.syntax, &of, &set, &changes)?;
            if text("op")? == "edit_apply" {
                let open = c.status().txn != wb_core::driver::Txn::Idle;
                edit::apply(kind, open, &all, &mut |sql| exec(&c, sql))?;
            }
            json!(all)
        }
        // Where on the earth a result's rows are.
        "places" => {
            let set = shown(number("run")?).ok_or("no result")?;
            if q["of"].is_null() {
                return Ok(json(&places::offered(&set)?));
            }
            let of: places::Of = given!("of");
            json(&job(number("job")?, |p| places::read(&set, of, p))?)
        }
        "export" => {
            let set = shown(number("run")?).ok_or("no result")?;
            let o: Options = serde_json::from_value(q["options"].clone()).map_err(|e| e.to_string())?;
            let path = PathBuf::from(text("path")?);
            json(&job(number("job")?, |p| export::export(&set, &o, &path, p))?)
        }
        // A schema as a script, and a script run, each in a session of its own.
        "import_look" => {
            let options: import::Options =
                serde_json::from_value(q["options"].clone()).map_err(|e| e.to_string())?;
            let path = PathBuf::from(text("path")?);
            json(&job(number("job")?, |p| import::look(&path, &options, p))?)
        }
        "backup" | "run_file" | "restore" | "backup_tables" | "look_backup" | "losing" | "import"
        | "seed" | "quality" | "keep" | "migrations" | "migrations_apply" | "migrations_have"
        | "migrations_back" => {
            if !matches!(
                text("op")?,
                "quality" | "backup" | "backup_tables" | "look_backup" | "losing" | "migrations"
            ) {
                may_write(number("conn")?)?;
            }
            let opener = app()
                .openers
                .get(&number("conn")?)
                .cloned()
                .ok_or_else(|| "no such connection".to_string())?;
            let path = PathBuf::from(q["path"].as_str().unwrap_or_default());
            let mut s = opener().map_err(|e| e.message)?;
            if let Some(name) = q["schema"].as_str().filter(|n| !n.is_empty()) {
                s.choose_schema(name).map_err(|e| e.message)?;
            }
            let kind = s.caps().design.map(|d| d.kind);
            if text("op")? == "run_file" {
                let go_on = q["go_on"] == true;
                let r = job(number("job")?, |p| script::run(&mut *s, kind, &path, go_on, p));
                return Ok(json(&r.map_err(|e| e.message)?));
            }
            if text("op")? == "quality" {
                let (of, table) = (text("of")?.to_string(), text("table")?.to_string());
                let r = job(number("job")?, |p| quality::look(&mut *s, kind, &of, &table, seed::today(), p));
                return Ok(json(&r.map_err(|e| e.message)?));
            }
            if text("op")? == "seed" {
                let kind = kind.ok_or("rows cannot be made up for this database yet")?;
                let (wants, from): (Vec<seed::Want>, u64) = (given!("wants"), number("seed")?);
                let r = job(number("job")?, |p| seed::fill(&mut *s, kind, &wants, from, seed::today(), p));
                return Ok(json(&r.map_err(|e| e.message)?));
            }
            if text("op")? == "keep" {
                let set = shown(number("run")?).ok_or("no result")?;
                let table = text("table")?.to_string();
                let r = job(number("job")?, |p| wb_core::gather::keep(&set, &mut *s, &table, p));
                return Ok(json(&r.map_err(|e| e.message)?));
            }
            if let Some(what) = text("op")?.strip_prefix("migrations") {
                let kind = kind.ok_or("migrations are not for this database yet")?;
                if what.is_empty() {
                    return Ok(json(&migrations::look(&mut *s, &path).map_err(|e| e.message)?));
                }
                let names: Vec<String> = given!("names");
                let r = match what {
                    "_apply" => migrations::apply(&mut *s, kind, &path, &names),
                    "_have" => migrations::have(&mut *s, kind, &path, &names),
                    _ => migrations::back(&mut *s, kind, &path, names.first().ok_or("which one?")?),
                };
                return Ok(json(&r.map_err(|e| e.message)?));
            }
            let kind = kind.ok_or("this database cannot be backed up here yet")?;
            match text("op")? {
                "backup" => {
                    let (of, choice): (_, script::Choice) = (text("of")?.to_string(), given!("choice"));
                    let r = job(number("job")?, |p| script::backup(&mut *s, kind, &of, &path, &choice, p));
                    json(&r.map_err(|e| e.message)?)
                }
                "restore" => {
                    let how: script::How = given!("how");
                    let r = job(number("job")?, |p| script::restore(&mut *s, kind, &path, &how, p));
                    json(&r.map_err(|e| e.message)?)
                }
                "import" => {
                    let (o, plan): (import::Options, import::Plan) = (given!("options"), given!("plan"));
                    let r = job(number("job")?, |p| import::load(&mut *s, &path, &o, &plan, p));
                    json(&r.map_err(|e| e.message)?)
                }
                "backup_tables" => {
                    let schemas: Vec<String> = given!("schemas");
                    json(&script::tables(&mut *s, kind, &schemas).map_err(|e| e.message)?)
                }
                "look_backup" => json(&script::look(&mut *s, kind, &path).map_err(|e| e.message)?),
                _ => {
                    let tables: Vec<(String, String)> = given!("tables");
                    json(&script::losing(&mut *s, kind, &path, &tables).map_err(|e| e.message)?)
                }
            }
        }
        "migration" => {
            let down = q["down"].as_str().unwrap_or_default();
            json!(migrations::write(&PathBuf::from(text("path")?), text("title")?, text("sql")?, down)?)
        }
        "open_sql" => json(&script::open(&PathBuf::from(text("path")?))?),
        "whose_backup" => json!(script::about(&PathBuf::from(text("path")?)).map(|a| a.kind)),
        "migrate" => {
            may_write(number("to")?)?;
            let opener = |k: &str| {
                let id = number(k)?;
                app().openers.get(&id).cloned().ok_or_else(|| "no such connection".to_string())
            };
            let plan: migrate::Plan = serde_json::from_value(q["plan"].clone()).map_err(|e| e.to_string())?;
            // Sessions of their own: the pages stay free.
            let session = |k: &str, schema: &str| {
                let mut s = opener(k)?().map_err(|e| e.message)?;
                if let Some(name) = q[schema].as_str().filter(|n| !n.is_empty()) {
                    s.choose_schema(name).map_err(|e| e.message)?;
                }
                Ok::<_, String>(s)
            };
            let (mut from, mut to) = (session("from", "from_schema")?, session("to", "to_schema")?);
            let r = job(number("job")?, |p| migrate::migrate(&mut *from, &mut *to, &plan, p));
            json(&r.map_err(|e| e.message)?)
        }
        "rows_compare" | "rows_apply" => {
            // Sessions of their own: the pages stay free.
            let session = |k: &str| {
                let opener = app().openers.get(&number(k)?).cloned().ok_or("no such connection")?;
                let mut s = opener().map_err(|e| e.message)?;
                if let Some(name) = q[format!("{k}_schema")].as_str().filter(|n| !n.is_empty()) {
                    s.choose_schema(name).map_err(|e| e.message)?;
                }
                Ok::<_, String>(s)
            };
            if text("op")? == "rows_apply" {
                may_write(number("to")?)?;
                let all: Vec<String> = given!("statements");
                let mut to = session("to")?;
                job(number("job")?, |p| rows::apply(&mut *to, &all, p))?;
                return Ok(Value::Null);
            }
            let (ask, temp): (rows::Ask, _) = (given!("ask"), PathBuf::from(text("temp")?));
            let (mut from, mut to) = (session("from")?, session("to")?);
            json(
                &job(number("job")?, |p| rows::compare(&mut *from, &mut *to, &ask, &temp, p))
                    .map_err(|e| e.message)?,
            )
        }
        // A routine's run, recorded step by step and undone.
        "steps" => {
            may_write(number("conn")?)?;
            let opener = app().openers.get(&number("conn")?).cloned().ok_or("no such connection")?;
            let mut s = opener().map_err(|e| e.message)?;
            if let Some(name) = q["schema"].as_str().filter(|n| !n.is_empty()) {
                s.choose_schema(name).map_err(|e| e.message)?;
            }
            let ask: stepping::Ask = given!("ask");
            let r = job(number("job")?, |p| stepping::run(&mut *s, &ask, p));
            s.leave();
            json(&r.map_err(|e| e.message)?)
        }
        "rename_look" | "rename_apply" => {
            let opener = app().openers.get(&number("conn")?).cloned().ok_or("no such connection")?;
            let mut s = opener().map_err(|e| e.message)?;
            if let Some(name) = q["schema"].as_str().filter(|n| !n.is_empty()) {
                s.choose_schema(name).map_err(|e| e.message)?;
            }
            let ask: renaming::Ask = given!("ask");
            if text("op")? == "rename_look" {
                // Those of this connection, and of any.
                let mut kept = home()?.queries()?;
                let own = q["saved"].as_str().unwrap_or("");
                kept.retain(|k| k.connection.is_empty() || k.connection == own);
                return Ok(json(
                    &job(number("job")?, |p| renaming::look(&mut *s, &ask, &kept, p))
                        .map_err(|e| e.message)?,
                ));
            }
            may_write(number("conn")?)?;
            let caps = s.caps();
            let kind = caps.design.ok_or("tables of this database cannot be renamed from here")?.kind;
            let scripts: Vec<String> = given!("scripts");
            let all = design::rename(kind, &caps.syntax, &ask.table, &ask.column, ask.to.trim());
            let r = design::run(&mut *s, kind, &renaming::statements(&all, &scripts, &caps.syntax), true);
            // The table has its new name, whatever became of the rest.
            if r.done >= all.len() {
                let changed: Vec<(String, String)> = given!("queries");
                for mut k in home()?.queries()? {
                    if let Some((_, sql)) = changed.iter().find(|(id, _)| *id == k.id) {
                        k.sql.clone_from(sql);
                        home()?.save_query(k)?;
                    }
                }
                let schema = s.catalog().map_err(|e| e.message)?.schema;
                home()?.rename_notes(
                    &known::place(&q["target"]),
                    &schema,
                    &ask.table,
                    &ask.column,
                    ask.to.trim(),
                )?;
            }
            json(&r)
        }
        // A text in every table; stopped, it tells what it found so far.
        "find" => {
            let opener = app().openers.get(&number("conn")?).cloned().ok_or("no such connection")?;
            let mut s = opener().map_err(|e| e.message)?;
            if let Some(name) = q["schema"].as_str().filter(|n| !n.is_empty()) {
                s.choose_schema(name).map_err(|e| e.message)?;
            }
            let ask: find::Ask = given!("ask");
            json(&job(number("job")?, |p| find::find(&mut *s, &ask, p)).map_err(|e| e.message)?)
        }
        // What each view reads from: of any database, in a session of its own.
        "views" => {
            let opener = app()
                .openers
                .get(&number("conn")?)
                .cloned()
                .ok_or_else(|| "no such connection".to_string())?;
            let mut s = opener().map_err(|e| e.message)?;
            if let Some(name) = q["schema"].as_str().filter(|n| !n.is_empty()) {
                s.choose_schema(name).map_err(|e| e.message)?;
            }
            let all = s.catalog().map_err(|e| e.message)?;
            json(&wb_core::views::reads(&mut *s, &all).map_err(|e| e.message)?)
        }
        // Tables designed: in a session of its own, off the UI's thread.
        "design" | "design_apply" | "create" | "compare_apply" | "types" | "objects" | "object_text"
        | "object_drop" | "drawing" | "drawing_apply" | "routines" | "routine_switch" | "schedules"
        | "schedule_history" | "schedule_apply" => {
            if !matches!(
                text("op")?,
                "design"
                    | "types"
                    | "objects"
                    | "object_text"
                    | "drawing"
                    | "routines"
                    | "schedules"
                    | "schedule_history"
            ) {
                may_write(number("conn")?)?;
            }
            let opener = app()
                .openers
                .get(&number("conn")?)
                .cloned()
                .ok_or_else(|| "no such connection".to_string())?;
            let mut s = opener().map_err(|e| e.message)?;
            if let Some(name) = q["schema"].as_str().filter(|n| !n.is_empty()) {
                s.choose_schema(name).map_err(|e| e.message)?;
            }
            let caps = s.caps();
            let kind = caps.design.ok_or("tables of this database cannot be designed here")?.kind;
            match text("op")? {
                "design" => json(&design::read(&mut *s, kind).map_err(|e| e.message)?),
                // A diagram's plan: several schemas, and views.
                "drawing" => {
                    let schemas: Vec<String> = given!("schemas");
                    json(&drawing::read(&mut *s, kind, &schemas).map_err(|e| e.message)?)
                }
                "drawing_apply" => {
                    let (to, all): (drawing::Drawing, Vec<String>) = (given!("to"), given!("statements"));
                    let schemas: Vec<String> = given!("schemas");
                    if drawing::read(&mut *s, kind, &schemas).map_err(|e| e.message)? != to {
                        return Err("The tables were changed meanwhile: compare them again.".into());
                    }
                    json(&design::run(&mut *s, kind, &all, true))
                }
                "types" => json(&types::read(&mut *s, kind).map_err(|e| e.message)?),
                "objects" => json(&objects::list(&mut *s).map_err(|e| e.message)?),
                "object_text" => {
                    json(&objects::definition(&mut *s, &given!("object")).map_err(|e| e.message)?)
                }
                "routines" => json(&routines::list(&mut *s).map_err(|e| e.message)?),
                "schedules" => json(&schedules::list(&mut *s).map_err(|e| e.message)?),
                "schedule_history" => {
                    json(&schedules::history(&mut *s, q["id"].as_str()).map_err(|e| e.message)?)
                }
                "schedule_apply" => {
                    let change: schedules::Change =
                        serde_json::from_value(q.clone()).map_err(|e| e.to_string())?;
                    let all = schedules::statements(kind, &caps.syntax, &change)?;
                    json(&design::run(&mut *s, kind, &all, false))
                }
                "routine_switch" => {
                    let on = q["on"].as_bool().ok_or("on or off?")?;
                    let sql = routines::switched(kind, &caps.syntax, &given!("object"), on)?;
                    json(&design::run(&mut *s, kind, &[sql], false))
                }
                "object_drop" => {
                    let sql = objects::dropped(kind, &given!("object"))?;
                    json(&design::run(&mut *s, kind, &[sql], false))
                }
                "compare_apply" => {
                    let (to, all): (Vec<design::TableDesign>, Vec<String>) =
                        (given!("to"), given!("statements"));
                    if design::read(&mut *s, kind).map_err(|e| e.message)? != to {
                        return Err("The tables were changed meanwhile: compare them again.".into());
                    }
                    json(&design::run(&mut *s, kind, &all, true))
                }
                "create" => {
                    let what = if text("what")? == "schema" { "SCHEMA" } else { "DATABASE" };
                    let sql = format!("CREATE {what} {}", caps.syntax.name(text("name")?.trim()));
                    json(&design::run(&mut *s, kind, &[sql], false))
                }
                _ => {
                    let (before, after) = (table("before")?, table("after")?);
                    let r = design::apply(&mut *s, kind, before.as_ref(), after.as_ref());
                    json(&r.map_err(|e| e.message)?)
                }
            }
        }
        "compare" => {
            let caps = conn()?.status().caps;
            let kind = caps.design.ok_or("tables of this database cannot be compared here")?.kind;
            let (from, to): (Vec<design::TableDesign>, Vec<design::TableDesign>) =
                (given!("from"), given!("to"));
            let only: Option<Vec<String>> = given!("only");
            // A diagram's plan, or another schema.
            let by = if q["plan"] == true { compare::planned } else { compare::compare };
            json(&by(kind, &caps.syntax, &from, &to, only.as_deref())?)
        }
        "query_text" => {
            let (c, asked): (_, building::Query) = (conn()?, given!("query"));
            let caps = c.status().caps;
            json!(building::text(&asked, caps.design.map(|d| d.kind), &caps.syntax, &c.catalog())?)
        }
        "query_joins" => {
            let tables: Vec<building::Of> = given!("tables");
            json(&building::joins(&tables, number("at")? as usize, &conn()?.catalog()))
        }
        "drawing_compare" | "drawing_shapes" | "drawing_join" => {
            let caps = conn()?.status().caps;
            let kind = caps.design.ok_or("tables of this database cannot be designed here")?.kind;
            let plan: drawing::Drawing = given!("plan");
            let home = text("home")?;
            match text("op")? {
                "drawing_shapes" => json(&drawing::shapes(&plan, home, &caps.syntax)),
                "drawing_join" => {
                    let names: Vec<(String, String)> = given!("names");
                    json!(drawing::joined(&plan, home, &names, &caps.syntax))
                }
                _ => {
                    let there: drawing::Drawing = given!("there");
                    let only: Option<Vec<String>> = given!("only");
                    json(&drawing::compare(kind, &caps.syntax, &plan, &there, home, only.as_deref())?)
                }
            }
        }
        "cron_next" => json!(schedules::next(
            text("line")?,
            &text("now")?.replace('T', " "),
            usize::try_from(number("most")?).unwrap_or(1).min(100)
        )?),
        "schedule_text" => {
            let caps = conn()?.status().caps;
            let kind = caps.design.ok_or("this database's schedules are not known here")?.kind;
            let change: schedules::Change = serde_json::from_value(q.clone()).map_err(|e| e.to_string())?;
            json!(schedules::statements(kind, &caps.syntax, &change)?)
        }
        // Written, not run.
        "routine_call" | "routine_switched" | "trigger_text" => {
            let caps = conn()?.status().caps;
            let kind = caps.design.ok_or("this database's routines are not known here")?.kind;
            match text("op")? {
                "routine_call" => {
                    let (r, args): (routines::Routine, Vec<routines::Given>) =
                        (given!("routine"), given!("args"));
                    json!(routines::call(kind, &caps.syntax, &r, &args)?)
                }
                "routine_switched" => {
                    let on = q["on"].as_bool().ok_or("on or off?")?;
                    json!(routines::switched(kind, &caps.syntax, &given!("object"), on)?)
                }
                _ => json!(routines::trigger(kind, &caps.syntax, &given!("trigger"))?),
            }
        }
        "format" => json!(pretty::format(text("sql")?, &syntax()?)),
        "design_script" => {
            let caps = conn()?.status().caps;
            let kind = caps.design.ok_or("tables of this database cannot be designed here")?.kind;
            let all: Vec<design::TableDesign> =
                serde_json::from_value(q["all"].clone()).map_err(|e| e.to_string())?;
            let (before, after) = (table("before")?, table("after")?);
            json(&design::script(kind, &caps.syntax, &all, before.as_ref(), after.as_ref())?)
        }
        // A server looked after, over a session of its own.
        "beside" => {
            let opener = app()
                .openers
                .get(&number("conn")?)
                .cloned()
                .ok_or_else(|| "no such connection".to_string())?;
            let limits = Limits { spill: PathBuf::from(text("temp")?), memory: 16 << 20 };
            let own = Arc::clone(&opener);
            let c = Conn::open(Box::new(move || own()) as Opener, limits);
            connected(&c, || false)?;
            let id = next();
            let mut a = app();
            a.conns.insert(id, Arc::new(c));
            a.openers.insert(id, opener);
            if a.guarded.contains(&number("conn")?) {
                a.guarded.insert(id);
            }
            drop(a);
            json!(id)
        }
        // These wait for the server: off the UI's thread.
        "admin" => {
            let c = conn()?;
            let a = c.status().caps.admin.as_deref().cloned();
            json(&match a {
                Some(a) if a.kind == design::Kind::Nucleus && ask(&c, admin::TELLS, 1).is_ok() => {
                    Some(a.telling())
                }
                a => a,
            })
        }
        "ask" => {
            let c = conn()?;
            let sql = match q["grants_of"].as_str() {
                Some(role) => kind_of(&c)?.grants(role),
                None => text("sql")?.to_string(),
            };
            let (columns, rows) = ask(&c, &sql, 5000)?;
            json!({ "columns": columns, "rows": rows })
        }
        // A statement that reads, whole: for alerts and notebooks.
        // A statement's rows into a file, over a session of its own.
        "export_sql" => {
            let id = number("conn")?;
            let opener = app().openers.get(&id).cloned().ok_or("no such connection")?;
            let limits = Limits { spill: PathBuf::from(text("temp")?), memory: 64 << 20 };
            let c = Conn::open(Box::new(move || opener()) as Opener, limits);
            let schema = q["schema"].as_str().unwrap_or_default().to_string();
            let (sql, path) = (text("sql")?, PathBuf::from(text("path")?));
            let mut o: Options = given!("options");
            let r = job(number("job")?, |p| {
                connected(&c, || p.stop.load(std::sync::atomic::Ordering::Relaxed))?;
                if !schema.is_empty() {
                    c.choose_schema(&schema);
                }
                if !only_reads(&c, sql) {
                    return Err("only statements that read are run here".to_string());
                }
                let r = c.run(sql, u64::MAX);
                over(&c, &r, p)?;
                let set = r.result().ok_or("the statement gives no rows")?;
                if q["hide"] == true {
                    let notes = home()?.notes(&known::place(&q["target"]))?;
                    let veil = known::Veil::new(sql, &c.status().caps.syntax, &c.catalog(), &notes);
                    o.hide = (0..set.columns.len())
                        .filter(|&i| veil.hides(&set.columns[i].name, set.columns[i].numeric))
                        .collect();
                }
                export::export(&set, &o, &path, p)
            });
            json(&r?)
        }
        "cell" => {
            let (c, sql) = (conn()?, text("sql")?);
            if !only_reads(&c, sql) {
                return Err("only statements that read are run here".into());
            }
            let most = q["most"].as_u64().unwrap_or(5000);
            let r = c.run(sql, most + 1);
            let (columns, mut rows) = whole(&r)?;
            let more = rows.len() as u64 > most;
            rows.truncate(most as usize);
            let hidden: Vec<usize> = if q["hide"] == true {
                let notes = home()?.notes(&known::place(&q["target"]))?;
                let veil = known::Veil::new(sql, &c.status().caps.syntax, &c.catalog(), &notes);
                (0..columns.len()).filter(|&i| veil.hides(&columns[i].name, columns[i].numeric)).collect()
            } else {
                Vec::new()
            };
            let us = r.status().elapsed_us;
            json!({ "columns": columns, "rows": rows, "more": more, "hidden": hidden, "us": us })
        }
        // Whether the database understands a statement, which is not run: it is
        // asked for its plan. Null: this one cannot be asked that way.
        "understands" => {
            let (c, text) = (conn()?, text("sql")?);
            let caps = c.status().caps;
            let all = sql::statements_in(text, &caps.syntax);
            let (Some(how), [one]) = (&caps.explain, &all[..]) else { return Ok(Value::Null) };
            let one = text[one.clone()].trim().trim_end_matches(';');
            let first = sql::first_word(one).to_lowercase();
            if !["select", "with", "values", "insert", "update", "delete"].contains(&&*first) {
                return Ok(Value::Null);
            }
            match ask(&c, &format!("{how} {one}"), 1000) {
                Ok(_) => json!({ "wrong": null }),
                // Lost on the way: that says nothing of the statement.
                Err(e) if c.is_gone() => return Err(e),
                Err(e) => json!({ "wrong": e }),
            }
        }
        // What a server's databases have; null: they are not looked after here.
        "database_rules" => {
            let admin = conn()?.status().caps.admin.ok_or("this server cannot be looked after here")?;
            // A nucleus before 0.5.0 is one database.
            let one = admin.kind == design::Kind::Nucleus && !admin.role.createdb;
            json(&databases::abilities(admin.kind).filter(|_| !one))
        }
        // Whether a kind of server has databases to go between, before one is
        // connected to.
        "databases_apart" => {
            let kind = serde_json::from_value::<design::Kind>(q["kind"].clone()).ok();
            json(&kind.and_then(databases::abilities).is_some_and(|a| a.apart))
        }
        "databases" | "database_entries" => {
            let id = number("conn")?;
            let kind = kind_of(&*conn()?)?;
            let opener = app().openers.get(&id).cloned().ok_or("no such connection")?;
            let mut s = opener().map_err(|e| e.message)?;
            match q["name"].as_str() {
                Some(name) => json(&databases::entries(&mut *s, kind, name).map_err(|e| e.message)?),
                None => json(&databases::list(&mut *s, kind).map_err(|e| e.message)?),
            }
        }
        // Servers beside each other. The session is one of its own, of a page's
        // connection or of a saved one.
        "network_search" => {
            let ports = network::ports(text("ports")?)?;
            let at = text("at")?;
            json(&job(number("job")?, |p| network::search(at, &ports, p))?)
        }
        // How many a text of ports names.
        "network_ports" => json(&network::ports(text("ports")?)?.len()),
        "network_probe" => {
            let port = u16::try_from(number("port")?).map_err(|e| e.to_string())?;
            json(&network::probe(text("host")?, port, Duration::from_secs(3)))
        }
        "network_announced" => json(&network::announced(Duration::from_millis(1500))),
        // What the first can do to see the second's tables; null: nothing.
        "network_ways" => {
            let (reader, other): (links::Engine, links::Engine) = (given!("reader"), given!("other"));
            json(&links::about(reader, other))
        }
        "network_script" => {
            let steps = links::link(given!("reader"), &given!("link"))?;
            json!(steps.into_iter().map(|s| s.shown).collect::<Vec<_>>())
        }
        "network_look" | "network_do" | "network_tables" | "network_drop" | "network_try"
        | "network_reaches" => {
            let op = text("op")?;
            let changes = op == "network_do" || op == "network_drop" && q["go"] == true;
            let from_page = q["conn"].as_u64();
            if let Some(id) = from_page {
                if changes {
                    may_write(id)?;
                }
                // A DuckDB file is one session's, and so is what it attaches.
                let c = conn()?;
                let server = c.status().server;
                if links::Engine::of(None, &server) == Some(links::Engine::Duckdb) {
                    let mut run = |sql: &str| {
                        let (_, rows) = ask(&c, sql, 10_000).map_err(Failure::new)?;
                        Ok(rows
                            .into_iter()
                            .map(|r| r.into_iter().map(Option::unwrap_or_default).collect())
                            .collect())
                    };
                    return match op {
                        "network_look" => Ok(json(&network::look_here(&mut run, &server))),
                        _ => linking(q, links::Engine::Duckdb, &mut run),
                    };
                }
            }
            let mut s = reach(q, changes)?;
            let caps = s.caps();
            let kind = caps.admin.as_ref().map(|a| a.kind).or(caps.design.as_ref().map(|d| d.kind));
            let out = if op == "network_look" {
                Ok(json(&network::look(&mut *s, kind)))
            } else {
                match links::Engine::of(kind, &s.server()) {
                    Some(engine) => linking(q, engine, &mut |sql| links::texts(&mut *s, sql)),
                    None => Err("links are not looked after here".into()),
                }
            };
            s.leave();
            out?
        }
        "network_take_out" => {
            let mut s = reach(q, true)?;
            let done = network::take_out(&mut *s, text("node")?);
            s.leave();
            done?.into()
        }
        // Each is reached first, all at once: one that is silent takes long.
        "network_check" => {
            let all = q["servers"].as_array().ok_or("no `servers`")?;
            let reached = std::thread::scope(|scope| {
                let each: Vec<_> = all.iter().map(|q| scope.spawn(move || reach(q, false))).collect();
                let each = each.into_iter().map(|t| t.join().unwrap_or_else(|_| Err("it failed".into())));
                each.collect::<Vec<_>>()
            });
            let names = all.iter().map(|q| q["name"].as_str().unwrap_or_default().to_string());
            json(&network::check(names.zip(reached).collect(), q["write"] == true))
        }
        // A network to try things on, on this machine.
        "simulate_program" => {
            json(&simulate::program(&data()?.0, q["chosen"].as_str().map(std::path::Path::new)))
        }
        "simulate_release" => simulate::release(text("path")?.as_ref())?.into(),
        "simulate_install" => json(&simulate::install(&data()?.0, text("path")?.as_ref())?),
        "simulate_sweep" => {
            simulate::sweep(&data()?.0);
            Value::Null
        }
        "simulate_start" => {
            let (kind, servers) = (given!("kind"), number("servers")? as usize);
            let (data, program) = (data()?.0, text("program")?);
            json(&job(number("job")?, |p| simulate::start(&data, program.as_ref(), kind, servers, p))?)
        }
        "simulate_state" => json(&simulate::now().map(|s| s.state())),
        "simulate_fault" => {
            let s = simulate::now().ok_or("there is no simulated network")?;
            s.fault(number("server")? as usize, given!("fault"))?;
            json(&s.state())
        }
        "simulate_trial" => {
            let s = simulate::now().ok_or("there is no simulated network")?;
            let faults: Vec<simulate::Fault> = given!("faults");
            let each = Duration::from_millis(number("each_ms")?);
            json(&job(number("job")?, |p| s.trial(&faults, each, p))?)
        }
        "simulate_stop" => {
            simulate::stop();
            Value::Null
        }
        "admin_script" => {
            let steps = steps(kind_of(&*conn()?)?, &q["change"])?;
            json!(steps.into_iter().map(|s| s.shown).collect::<Vec<_>>())
        }
        "admin_do" => {
            let c = conn()?;
            may_write(number("conn")?)?;
            let steps = steps(kind_of(&c)?, &q["change"])?;
            for (i, s) in steps.iter().enumerate() {
                ask(&c, &s.sql, 1).map_err(|e| match i {
                    0 => format!("{e}\n\nNothing was changed."),
                    _ => format!(
                        "{e}\n\nIn: {}\n\n{i} of {} statements took effect before it.",
                        s.shown,
                        steps.len()
                    ),
                })?;
            }
            Value::Null
        }
        "stop_session" | "end_session" => {
            let c = conn()?;
            may_write(number("conn")?)?;
            let kind = kind_of(&c)?;
            let id = text("session")?;
            let stop = text("op")? == "stop_session";
            let sql = if stop { kind.cancel(id)? } else { kind.end(id)? };
            let (_, rows) = ask(&c, &sql, 1)?;
            // nucleus and PostgreSQL answer whether there was anything to stop.
            if rows.iter().flatten().flatten().any(|v| v == "false" || v == "f") {
                return Err(if stop { "It runs nothing any more." } else { "It has ended already." }.into());
            }
            json!(sql)
        }
        "layout" => {
            let sizes: Vec<(f64, f64)> =
                serde_json::from_value(q["sizes"].clone()).map_err(|e| e.to_string())?;
            let links: Vec<(usize, usize)> =
                serde_json::from_value(q["links"].clone()).map_err(|e| e.to_string())?;
            let groups: Vec<usize> = serde_json::from_value(q["groups"].clone()).unwrap_or_default();
            json(&diagram::grouped(&sizes, &links, &groups))
        }
        "copy" => {
            let set = shown(number("run")?).ok_or("no result")?;
            let hide: Vec<usize> = serde_json::from_value(q["hide"].clone()).unwrap_or_default();
            json!(export::text(&set, q["header"].as_bool() == Some(true), &hide, 32 << 20)?)
        }
        "setting" => home()?.setting(text("name")?)?.unwrap_or_default(),
        "set_setting" => {
            home()?.set_setting(text("name")?, &q["value"])?;
            Value::Null
        }
        "saved" => json(&home()?.connections()?),
        "save" => {
            let c = serde_json::from_value(q["connection"].clone()).map_err(|e| e.to_string())?;
            let (id, warning) = home()?.save(c, q["password"].as_str())?;
            json!({ "id": id, "warning": warning })
        }
        // Whether it can be connected to; what is not given of its secrets is
        // as the saved one has it.
        "try" => {
            let mut t = q["target"].clone();
            let failed = |e: Failure| json!({ "error": json(&e) });
            if let Some(id) = q["saved"].as_str()
                && let Err(e) = home()?.complete(id, &mut t)
            {
                return Ok(failed(e));
            }
            let t: Target = serde_json::from_value(t).map_err(|e| e.to_string())?;
            let since = std::time::Instant::now();
            match open(&t) {
                Ok(s) => json!({ "server": s.server(), "ms": since.elapsed().as_millis() as u64 }),
                Err(e) => failed(e),
            }
        }
        // Which of the types `typed` the database does not have.
        "no_types" => {
            let (all, typed): (Vec<types::Type>, Vec<String>) = (given!("types"), given!("typed"));
            json(&typed.into_iter().filter(|t| !types::is_one(&all, t)).collect::<Vec<_>>())
        }
        "ssh_trust" => {
            let port = u16::try_from(number("port")?).map_err(|e| e.to_string())?;
            tunnel::trust(&data()?.0, text("host")?, port, text("fingerprint")?)?;
            Value::Null
        }
        "favourite" => {
            home()?.favourite(text("id")?, q["yes"].as_bool() == Some(true))?;
            Value::Null
        }
        "unsave" => {
            home()?.remove(text("id")?)?;
            Value::Null
        }
        "entries" => json(&home()?.entries(text("search")?, number("most")? as i64)?),
        "notes" => json(&home()?.notes(&known::place(&q["target"]))?),
        "note" => {
            let n: known::Note = serde_json::from_value(q["note"].clone()).map_err(|e| e.to_string())?;
            home()?.note(&known::place(&q["target"]), &n)?;
            Value::Null
        }
        // Which columns of each table are about people, by its place in the catalog.
        // What an AI is told of the database: its tables, never a row.
        "about" => {
            let c = conn()?;
            let notes = home()?.notes(&known::place(&q["target"]))?;
            known::told(&notes, &c.catalog(), text("near")?, 60_000).into()
        }
        "this_version" => {
            json!({"version": update::VERSION, "engine": update::engine(), "system": update::system()})
        }
        // Why it cannot, or null.
        "update_able" => update::able().err().into(),
        "update_finish" => update::finish().into(),
        "update_offer" => {
            json(&update::offer(text("news")?, text("key").ok(), q["change"].as_bool() == Some(true))?)
        }
        "update_prepare" => {
            let package = serde_json::from_value(q["package"].clone()).map_err(|e| e.to_string())?;
            let ready = update::prepare(text("path")?.as_ref(), &package)?;
            app().update = Some(ready);
            Value::Null
        }
        "update_take_over" => {
            app().update.as_ref().ok_or("no new version is ready")?.take_over()?;
            Value::Null
        }
        "secret" => home()?.secret(text("name")?)?.into(),
        "set_secret" => {
            home()?.set_secret(text("name")?, text("secret")?)?;
            Value::Null
        }
        "private" => {
            let (c, notes) = (conn()?.catalog(), home()?.notes(&known::place(&q["target"]))?);
            json!(
                c.tables
                    .iter()
                    .map(|t| {
                        let is = |x: &&TableColumn| known::is_private(&notes, &c, t, &x.name);
                        t.columns.iter().filter(is).map(|x| &x.name).collect::<Vec<_>>()
                    })
                    .collect::<Vec<_>>()
            )
        }
        // The columns of an answer that are not to be seen by others.
        "hidden" => {
            let c = conn()?;
            let notes = home()?.notes(&known::place(&q["target"]))?;
            let veil = known::Veil::new(text("sql")?, &c.status().caps.syntax, &c.catalog(), &notes);
            let columns: Vec<(String, bool)> =
                serde_json::from_value(q["columns"].clone()).map_err(|e| e.to_string())?;
            json!(columns.iter().map(|(n, number)| veil.hides(n, *number)).collect::<Vec<_>>())
        }
        "own_costs" => {
            let syntax = conn().map(|c| c.status().caps.syntax).unwrap_or_default();
            json(&stats::costs(&home()?.entries("", 5000)?, q["connection"].as_str(), &syntax))
        }
        "queries" => json(&home()?.queries()?),
        "save_query" => {
            let query = serde_json::from_value(q["query"].clone()).map_err(|e| e.to_string())?;
            json!(home()?.save_query(query)?)
        }
        "unsave_query" => {
            home()?.remove_query(text("id")?)?;
            Value::Null
        }
        "write_queries" => {
            let all: Vec<params::Query> =
                serde_json::from_value(q["queries"].clone()).map_err(|e| e.to_string())?;
            json!(params::write_files(&all, &PathBuf::from(text("path")?))?)
        }
        "read_queries" => {
            let files: Vec<PathBuf> =
                serde_json::from_value(q["files"].clone()).map_err(|e| e.to_string())?;
            json(&params::read_files(&files)?)
        }
        // Reads the log: off the UI's thread.
        "offer" => {
            let c = conn()?;
            json(&params::offer(text("sql")?, &syntax()?, &c.catalog(), ran()?))
        }
        "params" => json(&params::find(text("sql")?, &syntax()?, &conn()?.catalog())),
        "fill" => {
            let caps = conn()?.status().caps;
            let given: Vec<params::Param> =
                serde_json::from_value(q["given"].clone()).map_err(|e| e.to_string())?;
            let kind = caps.design.map_or(design::Kind::Postgres, |d| d.kind);
            match params::fill(text("sql")?, &caps.syntax, kind, &given) {
                Ok(s) => json!({ "sql": s }),
                Err(wrong) => json!({ "wrong": wrong.into_iter().collect::<HashMap<_, _>>() }),
            }
        }
        "clear_log" => {
            home()?.clear_log()?;
            Value::Null
        }
        // The drivers' library: these read files, and are called off the UI's thread.
        "drivers" => json!({
            "installed": json(&library()?.list()),
            "profiles": json(&wb_core::jdbc::profiles()),
        }),
        "driver_add" => {
            let files: Vec<PathBuf> =
                serde_json::from_value(q["files"].clone()).map_err(|e| e.to_string())?;
            json(&library()?.add(&files, q["class"].as_str())?)
        }
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        "driver_sources" => {
            let s = fetch::sources(&data()?.0)?;
            json!({ "known": json(&s.drivers), "maven": s.maven })
        }
        // Apart: it starts the Javas there are, to ask for their version.
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        "java" => json(&fetch::java_state(&library()?)?),
        // These ask servers on the internet: only when the user said so.
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        "driver_search" => json(&maven::search(&fetch::sources(&data()?.0)?, text("text")?)?),
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        "driver_versions" => json(&maven::versions(&fetch::sources(&data()?.0)?, text("maven")?)?),
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        "driver_plan" => {
            let (data, what) = (data()?.0, text("what")?);
            json(&job(number("job")?, |p| fetch::plan(&data, what, p))?)
        }
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        "driver_fetch" => {
            let plan: fetch::Plan = given!("plan");
            let library = library()?;
            json(&job(number("job")?, |p| fetch::driver(&library, &plan, p))?)
        }
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        "java_fetch" => {
            let library = library()?;
            json(&job(number("job")?, |p| fetch::java(&library, p))?)
        }
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        "java_remove" => {
            fetch::remove_java(&data()?.0)?;
            Value::Null
        }
        "driver_remove" => {
            library()?.remove(text("id")?)?;
            Value::Null
        }
        "complete" => {
            let s = text("sql")?;
            let c =
                complete::complete(s, to_byte(s, number("caret")? as usize), &conn()?.catalog(), &syntax()?);
            json!({ "from": to_utf16(s, c.from), "items": json(&c.items) })
        }
        "statement" => {
            let s = text("sql")?;
            match sql::statement_at(s, to_byte(s, number("caret")? as usize), &syntax()?) {
                Some(r) => json!({ "start": to_utf16(s, r.start), "end": to_utf16(s, r.end) }),
                None => Value::Null,
            }
        }
        "statements" => {
            let s = text("sql")?;
            json!(sql::statements_in(s, &syntax()?).into_iter().map(|r| &s[r]).collect::<Vec<_>>())
        }
        "tokens" => {
            // What it is, start and end of each, in one pass over the text.
            let s = text("sql")?;
            let (mut byte, mut unit) = (0, 0);
            let mut at = |b: usize| {
                unit += s[byte..b].encode_utf16().count();
                byte = b;
                unit
            };
            let mut out = Vec::new();
            // Without a connection, what any SQL says by itself.
            let (catalog, syntax) = match conn() {
                Ok(c) => (c.catalog(), c.status().caps.syntax),
                Err(_) => Default::default(),
            };
            for (class, span) in colour::classes(s, &catalog, &syntax) {
                out.extend([class as usize, at(span.start), at(span.end)]);
            }
            json!(out)
        }
        other => return Err(format!("no operation {other:?}")),
    })
}

mod erased {
    /// Anything serde writes, as a JSON value.
    pub trait Json {
        fn json(&self) -> serde_json::Value;
    }
    impl<T: serde::Serialize> Json for T {
        fn json(&self) -> serde_json::Value {
            serde_json::to_value(self).unwrap_or_default()
        }
    }
}

/// Gives `bytes` to the caller, who gives them back to [`wb_free`].
fn give(bytes: Vec<u8>, len: *mut usize) -> *mut u8 {
    let b = bytes.into_boxed_slice();
    // SAFETY: the caller gives a valid pointer for the length.
    unsafe { *len = b.len() };
    Box::into_raw(b).cast()
}

/// Answers a JSON request: `{"ok": …}` or `{"error": "…"}`.
///
/// # Safety
/// `request` points to `request_len` readable bytes, `len` to a writable one.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wb_call(request: *const u8, request_len: usize, len: *mut usize) -> *mut u8 {
    // SAFETY: as the caller promises.
    let request = unsafe { std::slice::from_raw_parts(request, request_len) };
    let r = catch_unwind(AssertUnwindSafe(|| {
        let q: Value = serde_json::from_slice(request).map_err(|e| e.to_string())?;
        answer(&q)
    }))
    .unwrap_or_else(|_| Err("the core failed (a bug)".into()));
    let a = match r {
        Ok(v) => json!({ "ok": v }),
        Err(e) => json!({ "error": e }),
    };
    give(a.to_string().into_bytes(), len)
}

/// A window of a run's rows; null when there is no result.
///
/// # Safety
/// `columns` points to `column_count` readable `u32`s, `len` to a writable
/// length.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wb_window(
    run: u64,
    first: u64,
    count: u32,
    columns: *const u32,
    column_count: usize,
    len: *mut usize,
) -> *mut u8 {
    // SAFETY: as the caller promises.
    let columns = unsafe { std::slice::from_raw_parts(columns, column_count) };
    let set = shown(run);
    let w = set.and_then(|set| {
        let columns: Vec<usize> = columns.iter().map(|&c| c as usize).collect();
        catch_unwind(AssertUnwindSafe(|| set.window(first, count as usize, &columns))).ok()
    });
    match w {
        Some(w) => give(w, len),
        None => std::ptr::null_mut(),
    }
}

/// Frees what the calls above gave.
///
/// # Safety
/// `data` and `len` are as given, once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wb_free(data: *mut u8, len: usize) {
    if !data.is_null() {
        // SAFETY: made by `give`, from a boxed slice of this length.
        drop(unsafe { Box::from_raw(std::ptr::slice_from_raw_parts_mut(data, len)) });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(q: Value) -> Value {
        answer(&q).unwrap()
    }

    #[test]
    fn positions_are_utf16() {
        // `𝄞` is two UTF-16 units and four bytes.
        let c = call(json!({"op": "connect", "target": {"driver": "local", "path": ":memory:"},
            "temp": std::env::temp_dir(), "memory": 1 << 20}));
        let s = call(json!({"op": "statement", "conn": c, "sql": "SELECT '𝄞'; é x", "caret": 13}));
        assert_eq!(s, json!({"start": 13, "end": 16}));
        let t = call(json!({"op": "tokens", "conn": c, "sql": "'𝄞' é"}));
        assert_eq!(t, json!([9, 0, 4, 0, 5, 6]));
        let t = call(json!({"op": "tokens", "sql": "'𝄞' é"}));
        assert_eq!(t[0], 9, "without a connection: {t}");
    }

    /// What a session beside another can do is known as soon as it is there.
    #[test]
    fn beside_is_connected() {
        let temp = std::env::temp_dir();
        let c = call(json!({"op": "connect", "target": {"driver": "local", "path": ":memory:"},
            "temp": temp, "memory": 1 << 20}));
        for _ in 0..40 {
            let b = call(json!({"op": "beside", "conn": c, "temp": temp}));
            let said = call(json!({"op": "understands", "conn": b, "sql": "SELECT nothing"}));
            assert!(said["wrong"].is_string(), "{said}");
            call(json!({"op": "disconnect", "conn": b}));
        }
    }

    #[test]
    fn a_statement_from_end_to_end() {
        let c = call(json!({"op": "connect", "target": {"driver": "local", "path": ":memory:"},
            "temp": std::env::temp_dir(), "memory": 1 << 20}));
        let r = call(json!({"op": "run", "conn": c, "sql": "SELECT 7 AS n", "limit": 0}));
        let s = loop {
            let s = call(json!({"op": "status", "run": r}));
            if ["done", "failed"].contains(&s["phase"].as_str().unwrap()) {
                break s;
            }
            std::thread::yield_now();
        };
        assert_eq!(s["columns"][0]["name"], "n", "{s}");
        let mut len = 0;
        // SAFETY: valid pointers, freed once.
        unsafe {
            let w = wb_window(r.as_u64().unwrap(), 0, 10, [0].as_ptr(), 1, &mut len);
            let bytes = std::slice::from_raw_parts(w, len).to_vec();
            wb_free(w, len);
            assert_eq!(bytes.last(), Some(&b'7'));
        }
        call(json!({"op": "disconnect", "conn": c}));
        assert!(answer(&json!({"op": "conn", "conn": c})).is_err());
    }

    /// This very version is offered where another edition was asked for alone.
    #[test]
    fn an_edition_of_this_version_only_when_asked() {
        use ring::signature::{Ed25519KeyPair, KeyPair};
        let hex = |b: &[u8]| b.iter().map(|b| format!("{b:02x}")).collect::<String>();
        let k = Ed25519KeyPair::from_seed_unchecked(&[7; 32]).unwrap();
        let text = json!({"version": update::VERSION, "files": {}}).to_string();
        let news = json!({"text": text, "signature": hex(k.sign(text.as_bytes()).as_ref())}).to_string();
        let mut q = json!({"op": "update_offer", "news": news, "key": hex(k.public_key().as_ref())});
        assert_eq!(call(q.clone()), Value::Null);
        q["change"] = true.into();
        assert_eq!(call(q.clone())["version"], update::VERSION);
        q["key"] = Value::Null;
        assert!(answer(&q).is_err());
    }

    /// What ran just before counts, though the log has a thread of its own.
    #[test]
    fn an_offer_knows_what_just_ran() {
        let data = std::env::temp_dir().join(format!("wb-offer-{}", std::process::id()));
        call(json!({"op": "init", "data": data, "forgetful": true}));
        let c = call(json!({"op": "connect", "target": {"driver": "local", "path": ":memory:"},
            "temp": std::env::temp_dir(), "memory": 1 << 20}));
        for round in 0..20 {
            let sql = |i: i32| format!("SELECT a{round} FROM t WHERE id > {i}");
            for i in 1..=3 {
                call(json!({"op": "log", "entry": {"connection": "c", "outcome": "done", "sql": sql(i)}}));
            }
            let o = call(json!({"op": "offer", "conn": c, "sql": sql(3)}));
            assert_eq!(o["times"], 3, "round {round}: {o}");
        }
        call(json!({"op": "disconnect", "conn": c}));
    }
}
