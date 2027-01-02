// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! The workbench without its window: exports, scripts, backups, comparisons
//! and migrations from a shell or CI. What was asked for goes to the output,
//! all else to the error output, and no password into an argument.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use serde_json::{Value, json};
use wb_core::design::{self, Kind};
use wb_core::driver::{Failure, Session, Target};
use wb_core::export::{self, Options};
use wb_core::home::{Home, Keychain};
use wb_core::library::{Library, data_dir};
use wb_core::session::{Conn, Limits, Link};
use wb_core::sort::Progress;
use wb_core::sql::{Syntax, statements_in};
use wb_core::{compare, fetch, guard, known, migrations, params, rows, script};

const HELP: &str = include_str!("help.txt");
/// Those that are followed by a value, and those that are not.
const VALUED: &[&str] = &[
    "-f",
    "-o",
    "--as",
    "--table",
    "--param",
    "--schema",
    "--only",
    "--there",
    "--to-schema",
    "--to-table",
    "--key",
    "--leave",
    "--driver",
];
const PLAIN: &[&str] = &["--no-header", "--show-private", "--go-on", "--apply", "--json", "--yes"];

type Done = Result<ExitCode, String>;

fn why(e: Failure) -> String {
    match e.hint {
        Some(h) => format!("{}\n{h}", e.message),
        None => e.message,
    }
}

// ------------------------------------------------------------------ asked

#[derive(Default)]
struct Args {
    plain: Vec<String>,
    options: Vec<(String, String)>,
}

impl Args {
    fn read(all: impl Iterator<Item = String>) -> Result<Self, String> {
        let mut out = Self::default();
        let mut all = all;
        while let Some(a) = all.next() {
            // `--schema=x` as well.
            let (name, given) = match a.split_once('=') {
                Some((n, v)) if n.starts_with("--") => (n.to_string(), Some(v.to_string())),
                _ => (a.clone(), None),
            };
            if a == "--" {
                out.plain.extend(all);
                break;
            } else if VALUED.contains(&&*name) {
                let v = given.or_else(|| all.next()).ok_or_else(|| format!("{name} needs a value"))?;
                out.options.push((name, v));
            } else if PLAIN.contains(&&*name) && given.is_none() {
                out.options.push((name, String::new()));
            } else if a.len() > 1 && a.starts_with('-') {
                return Err(format!("{name} is not known: workbench-cli --help"));
            } else {
                out.plain.push(a);
            }
        }
        Ok(out)
    }

    fn all(&self, name: &str) -> Vec<String> {
        self.options.iter().filter(|(n, _)| n == name).map(|(_, v)| v.clone()).collect()
    }

    fn one(&self, name: &str) -> Option<&str> {
        self.options.iter().rev().find(|(n, _)| n == name).map(|(_, v)| &**v)
    }

    fn has(&self, name: &str) -> bool {
        self.one(name).is_some()
    }

    /// Those without a name, which must be as many as `names`.
    fn named<const N: usize>(&self, names: [&str; N]) -> Result<[&str; N], String> {
        if let Some(n) = names.get(self.plain.len()) {
            return Err(format!("{n} is missing: workbench-cli --help"));
        }
        if let Some(more) = self.plain.get(N) {
            return Err(format!("{more} is one too many: workbench-cli --help"));
        }
        Ok(std::array::from_fn(|i| &*self.plain[i]))
    }

    /// Refuses the options that mean nothing here.
    fn only(&self, known: &[&str]) -> Result<(), String> {
        let general = ["--driver", "--json", "--yes"];
        match self.options.iter().find(|(n, _)| !known.contains(&&**n) && !general.contains(&&**n)) {
            Some((n, _)) => Err(format!("{n} is not for this command: workbench-cli --help")),
            None => Ok(()),
        }
    }
}

// ------------------------------------------------------------- a database

/// Where it is, and what the workbench keeps of it.
struct Place {
    target: Target,
    name: String,
    read_only: bool,
    production: bool,
    notes: Vec<known::Note>,
}

fn variable(name: &str, second: bool) -> Option<String> {
    let get = |n: String| std::env::var(n).ok().filter(|v| !v.is_empty());
    second.then(|| get(format!("{name}_TO"))).flatten().or_else(|| get(name.into()))
}

/// `%40` as `@`.
fn decoded(s: &str) -> Result<String, String> {
    let mut out = Vec::new();
    let mut rest = s.as_bytes();
    while let [first, more @ ..] = rest {
        rest = more;
        if *first != b'%' {
            out.push(*first);
            continue;
        }
        let code = more.get(..2).and_then(|h| std::str::from_utf8(h).ok());
        let byte = code.and_then(|h| u8::from_str_radix(h, 16).ok());
        out.push(byte.ok_or("a % in the address that is no code: % itself is %25")?);
        rest = &more[2..];
    }
    String::from_utf8(out).map_err(|_| "the address is not UTF-8".into())
}

/// Of `user:password@host:port/database?…`. No message repeats any of it: it
/// may hold a password.
fn address(text: &str, second: bool) -> Result<Target, String> {
    let (text, query) = text.split_once('?').unwrap_or((text, ""));
    let (server, database) = text.split_once('/').unwrap_or((text, ""));
    let (login, server) = server.rsplit_once('@').unwrap_or(("", server));
    let (user, password) = login.split_once(':').map_or((login, None), |(u, p)| (u, Some(p)));
    let (host, port) = match server.strip_prefix('[').and_then(|s| s.split_once(']')) {
        Some((h, p)) => (h, p.strip_prefix(':')),
        None => server.split_once(':').map_or((server, None), |(h, p)| (h, Some(p))),
    };
    if host.is_empty() {
        return Err("the address has no server: nucleus://user@host:port/database".into());
    }
    let port: u16 = port.unwrap_or("20035").parse().map_err(|_| "the address's port is no number")?;
    let user = Some(decoded(user)?).filter(|u| !u.is_empty()).or_else(|| variable("WORKBENCH_USER", second));
    let mut t = json!({
        "driver": "nucleus",
        "host": host,
        "port": port,
        "user": user.unwrap_or_else(|| "nucleus".into()),
        "password": password.map(decoded).transpose()?.or_else(|| variable("WORKBENCH_PASSWORD", second)),
        "database": Some(decoded(database)?).filter(|d| !d.is_empty()).unwrap_or_else(|| "nucleus".into()),
    });
    for one in query.split('&').filter(|q| !q.is_empty()) {
        let (k, v) = one.split_once('=').unwrap_or((one, ""));
        t[k] = match (k, v) {
            ("tls", "true" | "false") => json!(v == "true"),
            ("ca" | "certificate" | "key", _) => json!(decoded(v)?),
            _ => return Err("after ? an address may have tls=true|false, ca, certificate and key".into()),
        };
    }
    serde_json::from_value(t).map_err(|e| e.to_string())
}

/// The driver added for such an address, by its class: `jdbc:mysql:` is of
/// `com.mysql…`.
fn driver(url: &str, library: &Library) -> Result<String, String> {
    let of = url.split(':').nth(1).unwrap_or_default().to_lowercase();
    let found = library.list().into_iter().rfind(|d| d.class.to_lowercase().split('.').any(|p| p == of));
    found.map(|d| d.id).ok_or_else(|| {
        format!(
            "there is no driver for jdbc:{of}: give its --driver <file.jar>, or: workbench-cli driver <name>"
        )
    })
}

/// Lists the drivers, or adds one: from files, or fetched by its name.
fn drivers(args: &Args) -> Done {
    args.only(&[])?;
    let data = data_dir()?;
    let library = Library::open(&data)?;
    let told = |all: &[wb_core::library::Installed]| {
        if args.has("--json") {
            say(&format!("{}\n", serde_json::to_string_pretty(all).expect("plain data")));
        } else {
            for d in all {
                say(format!("{} {}\t{}\n", d.name, d.version, d.class).trim_start());
            }
        }
    };
    if args.plain.is_empty() {
        told(&library.list());
        return Ok(ExitCode::SUCCESS);
    }
    if args.plain.iter().all(|a| a.to_lowercase().ends_with(".jar")) {
        let jars: Vec<PathBuf> = args.plain.iter().map(PathBuf::from).collect();
        told(&library.add_all(&jars)?);
        return Ok(ExitCode::SUCCESS);
    }
    let progress = Default::default();
    let mut added = Vec::new();
    for what in &args.plain {
        let plan = fetch::plan(&data, what, &progress)?;
        for f in &plan.files {
            eprintln!("{}", f.urls.first().map_or(&*f.name, |u| u));
        }
        for m in &plan.missing {
            eprintln!("not found, and it may be needed: {m}");
        }
        added.push(fetch::driver(&library, &plan, &progress)?);
    }
    told(&added);
    Ok(ExitCode::SUCCESS)
}

fn place(text: &str, second: bool, args: &Args) -> Result<Place, String> {
    if let Some(name) = text.strip_prefix("env:") {
        let v = std::env::var(name).map_err(|_| format!("the variable {name} is not set"))?;
        if v.starts_with("env:") {
            return Err(format!("the variable {name} names another"));
        }
        return Ok(Place { name: name.into(), ..place(&v, second, args)? });
    }
    let new =
        |target| Place { target, name: String::new(), read_only: false, production: false, notes: vec![] };
    if let Some(rest) = text.strip_prefix("nucleus://") {
        return address(rest, second).map(new);
    }
    if text.starts_with("jdbc:") {
        let library = Library::open(&data_dir()?)?;
        let jars: Vec<PathBuf> = args.all("--driver").into_iter().map(PathBuf::from).collect();
        if !jars.is_empty() {
            library.add_all(&jars)?;
        }
        return Ok(new(Target::Jdbc {
            id: driver(text, &library)?,
            url: text.into(),
            user: variable("WORKBENCH_USER", second).unwrap_or_default(),
            password: variable("WORKBENCH_PASSWORD", second).unwrap_or_default(),
            ssh: None,
        }));
    }
    if text.contains(['/', '\\']) || text.starts_with('.') {
        if !Path::new(text).is_dir() {
            return Err(format!("{text}: there is no such folder"));
        }
        return Ok(new(Target::Local { path: text.into(), database: None }));
    }
    let home = home()?;
    let all = home.connections()?;
    let mut found = all.iter().filter(|c| c.name == text || c.id == text);
    let c = found.next().ok_or_else(|| {
        format!("no connection called {text} is saved in the workbench: see workbench-cli connections")
    })?;
    if found.next().is_some() {
        return Err(format!("more than one saved connection is called {text}: give its number"));
    }
    Ok(Place {
        target: home.target(&c.id).map_err(why)?,
        name: c.name.clone(),
        read_only: c.target["read_only"] == true,
        production: c.target["mark"] == "production",
        notes: home.notes(&known::place(&c.target))?,
    })
}

/// What the workbench keeps. Not made if it is not there.
fn home() -> Result<Home, String> {
    let data = data_dir()?;
    if !data.join("home").is_dir() {
        return Err("the workbench has nothing saved here: give an address (workbench-cli --help)".into());
    }
    Home::open(&data, Box::new(Keychain)).map_err(|e| {
        format!("what the workbench keeps cannot be read: {e}\nIs it open? Close it, or give an address.")
    })
}

impl Place {
    /// To read only: the server refuses writes too, where it can.
    fn read(&self) -> Result<Box<dyn Session>, String> {
        let mut s = self.open()?;
        guard::protect(&mut *s).map_err(why)?;
        Ok(s)
    }

    fn write(&self, args: &Args) -> Result<Box<dyn Session>, String> {
        if self.read_only {
            return Err(format!("{} only reads: that is set where it is saved", self.name));
        }
        if self.production && !args.has("--yes") {
            return Err(format!("{} is marked as production: add --yes if it is meant", self.name));
        }
        self.open()
    }

    fn open(&self) -> Result<Box<dyn Session>, String> {
        wb_core::connect(&self.target, &data_dir()?).map_err(why)
    }
}

fn schema(s: &mut dyn Session, name: Option<&str>) -> Result<(), String> {
    name.map_or(Ok(()), |n| s.choose_schema(n).map_err(why))
}

fn kind(s: &dyn Session) -> Result<Kind, String> {
    s.caps().design.map(|d| d.kind).ok_or_else(|| "this is not for such a database yet".into())
}

// --------------------------------------------------------------- the rest

/// Removed when it is let go.
struct Folder(PathBuf);

impl Folder {
    fn new() -> Result<Self, String> {
        let p = std::env::temp_dir().join(format!("workbench-cli-{}", std::process::id()));
        // One that is there already may be somebody else's.
        std::fs::create_dir(&p).map_err(|e| format!("{}: {e}", p.display()))?;
        #[cfg(unix)]
        std::fs::set_permissions(&p, std::os::unix::fs::PermissionsExt::from_mode(0o700))
            .map_err(|e| e.to_string())?;
        Ok(Self(p))
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// To the output; a reader that has had enough is no failure.
fn say(text: &str) {
    let mut out = std::io::stdout().lock();
    if out.write_all(text.as_bytes()).and_then(|()| out.flush()).is_err() {
        std::process::exit(0);
    }
}

fn tell(args: &Args, v: &Value, words: impl FnOnce() -> String) {
    if args.has("--json") {
        say(&format!("{v:#}\n"));
    } else {
        say(&words());
    }
}

fn code(differs: bool) -> ExitCode {
    ExitCode::from(u8::from(differs))
}

/// The statements as a script, each ended as its database wants it.
fn written(path: &str, kind: Kind, all: &[String], notes: &[String]) -> Result<(), String> {
    let mut text: String = notes.iter().flat_map(|n| n.lines()).map(|n| format!("-- {n}\n")).collect();
    for s in all {
        text += s.trim_end().trim_end_matches(';');
        // A block ends with its own, and with a line of its own.
        text += match kind {
            Kind::Oracle if wb_core::sql::block(s, &kind.syntax()) => ";\n/\n",
            Kind::Sqlserver => ";\nGO\n",
            _ => ";\n",
        };
    }
    std::fs::write(path, text).map_err(|e| format!("{path}: {e}"))
}

fn export(args: &Args) -> Done {
    args.only(&["-f", "-o", "--as", "--table", "--param", "--no-header", "--show-private"])?;
    let (db, sql) = match args.one("-f") {
        Some(f) => (args.named(["<db>"])?[0], params::from_file(&script::open(Path::new(f))?.text, f).sql),
        None => {
            let [db, sql] = args.named(["<db>", "<sql> or -f <file>"])?;
            (db, sql.to_string())
        }
    };
    let to = args.one("-o");
    let form = args.one("--as").map(str::to_lowercase).unwrap_or_else(|| {
        let end = to.and_then(|t| Path::new(t).extension()).map(|e| e.to_string_lossy().to_lowercase());
        end.filter(|e| ["tsv", "json", "jsonl", "xlsx", "sql"].contains(&&**e)).unwrap_or("csv".into())
    });
    let mut o = Options { header: !args.has("--no-header"), ..Options::default() };
    o.kind = match &*form {
        "csv" => export::Kind::Csv,
        "tsv" => {
            o.separator = "\t".into();
            export::Kind::Csv
        }
        "json" => export::Kind::Json,
        "jsonl" => {
            o.json_lines = true;
            export::Kind::Json
        }
        "xlsx" => export::Kind::Xlsx,
        "sql" => export::Kind::Sql,
        _ => return Err("--as is one of csv, tsv, json, jsonl, xlsx, sql".into()),
    };
    if let Some(t) = args.one("--table") {
        o.table = t.into();
    }
    let at = place(db, false, args)?;
    let temp = Folder::new()?;
    let mut s = Some(at.read()?);
    let caps = s.as_ref().expect("it is there").caps();
    let syntax: &Syntax = &caps.syntax;
    let dialect = caps.design.as_ref().map(|d| d.kind);
    if let Some(k) = dialect {
        o.dialect = k;
    }
    let all = statements_in(&sql, syntax);
    if all.len() != 1 {
        return Err(format!("one statement is exported, not {}", all.len()));
    }
    if !guard::reads(&sql, syntax, &[]) {
        return Err("only a statement that reads is exported: use run for others".into());
    }
    let catalog = s.as_mut().expect("it is there").catalog().map_err(why)?;
    let mut given = params::find(&sql, syntax, &catalog);
    for p in args.all("--param") {
        let (name, value) = p.split_once('=').ok_or("--param is <name>=<value>")?;
        let one = given.iter_mut().find(|p| p.name == name);
        one.ok_or_else(|| format!("the query has no :{name}"))?.value = Some(value.into());
    }
    let sql = params::fill(&sql, syntax, dialect.unwrap_or(Kind::Postgres), &given).map_err(|wrong| {
        let all: Vec<_> = wrong.iter().map(|(n, w)| format!(":{n}: {w} (--param {n}=…)")).collect();
        all.join("\n")
    })?;

    let limits = Limits { spill: temp.0.clone(), memory: 64 << 20 };
    // This session, once: another in its place would not be guarded.
    let own = std::sync::Mutex::new(s);
    let again = || Failure::new("the connection was lost");
    let opener = move || own.lock().unwrap_or_else(|e| e.into_inner()).take().ok_or_else(again);
    let c = Conn::open(Box::new(opener), limits);
    while matches!(c.status().link, Link::Connecting) {
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    let run = c.run(&sql, u64::MAX);
    while !run.status().phase.over() {
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    if let Some(e) = run.status().error {
        return Err(why(e));
    }
    let set = run.result().ok_or("the statement gives no rows")?;
    // Only where somebody said what is about people: a script is not to lose
    // values by what a column happens to be called.
    if !args.has("--show-private") && at.notes.iter().any(|n| n.private == Some(true)) {
        let veil = known::Veil::new(&sql, syntax, &catalog, &at.notes);
        o.hide = (0..set.columns.len())
            .filter(|&i| veil.hides(&set.columns[i].name, set.columns[i].numeric))
            .collect();
        if !o.hide.is_empty() {
            eprintln!(
                "{} columns may be about people: their values are hidden (--show-private)",
                o.hide.len()
            );
        }
    }
    let path = to.map_or_else(|| temp.0.join("result"), PathBuf::from);
    let w = export::export(&set, &o, &path, &Progress::default())?;
    if to.is_none() {
        let mut f = std::fs::File::open(&path).map_err(|e| e.to_string())?;
        // A reader that has had enough, as `head`, is no failure.
        match std::io::copy(&mut f, &mut std::io::stdout().lock()) {
            Err(e) if e.kind() != std::io::ErrorKind::BrokenPipe => return Err(e.to_string()),
            _ => {}
        }
    }
    eprintln!("{} rows", w.rows);
    Ok(ExitCode::SUCCESS)
}

/// How a script or a restore ended.
fn ran(args: &Args, r: &script::Ran) -> Done {
    let v = serde_json::to_value(r).map_err(|e| e.to_string())?;
    if args.has("--json") {
        say(&format!("{v:#}\n"));
    }
    for n in &r.notes {
        eprintln!("{n}");
    }
    for f in &r.failures {
        eprintln!("line {}: {}\n  {}", f.line, f.message, f.at);
    }
    if let Some(e) = &r.error {
        let kept = if r.undone { "nothing of it is in effect" } else { "what was done before it stays" };
        return Err(format!("line {}: {}\n  {}\n{kept}", r.line, e.message, r.at));
    }
    eprintln!("{} statements, {} failed", r.statements, r.failed);
    Ok(if r.failed > 0 { ExitCode::from(2) } else { ExitCode::SUCCESS })
}

fn run(args: &Args) -> Done {
    args.only(&["--go-on", "--schema"])?;
    let [db, file] = args.named(["<db>", "<file.sql>"])?;
    let mut s = place(db, false, args)?.write(args)?;
    schema(&mut *s, args.one("--schema"))?;
    let kind = s.caps().design.map(|d| d.kind);
    let r = script::run(&mut *s, kind, Path::new(file), args.has("--go-on"), &Progress::default());
    ran(args, &r.map_err(why)?)
}

fn backup(args: &Args) -> Done {
    args.only(&["-o", "--schema", "--table", "--only"])?;
    let [db] = args.named(["<db>"])?;
    let to = args.one("-o").ok_or("-o <file.sql> is missing")?;
    let at = place(db, false, args)?;
    let mut s = at.read()?;
    let kind = kind(&*s)?;
    let schemas = args.all("--schema");
    let mut choice = script::Choice { schemas: schemas.clone(), ..script::Choice::default() };
    choice.what = match args.one("--only") {
        None => script::What::All,
        Some("structure") => script::What::Structure,
        Some("rows") => script::What::Rows,
        Some(_) => return Err("--only is structure or rows".into()),
    };
    let tables = args.all("--table");
    if !tables.is_empty() {
        let there = script::tables(&mut *s, kind, &schemas).map_err(why)?;
        let there: Vec<(String, String)> =
            there.into_iter().flat_map(|(x, all)| all.into_iter().map(move |t| (x.clone(), t))).collect();
        if let Some(t) = tables.iter().find(|t| there.iter().all(|(_, n)| n != *t)) {
            return Err(format!("there is no table {t}"));
        }
        choice.tables = Some(there.into_iter().filter(|(_, n)| tables.contains(n)).collect());
    }
    let of = if at.name.is_empty() { format!("{:?}", at.target) } else { at.name.clone() };
    let b = script::backup(&mut *s, kind, &of, Path::new(to), &choice, &Progress::default()).map_err(why)?;
    for n in &b.notes {
        eprintln!("{n}");
    }
    tell(args, &json!(b), || format!("{to}: {} tables, {} rows, {} bytes\n", b.tables, b.rows, b.bytes));
    Ok(ExitCode::SUCCESS)
}

fn restore(args: &Args) -> Done {
    args.only(&["--there", "--schema"])?;
    let [db, file] = args.named(["<db>", "<file>"])?;
    let there = match args.one("--there").unwrap_or("stop") {
        "stop" => script::Meeting::Stop,
        "skip" => script::Meeting::Skip,
        "add" => script::Meeting::Add,
        "replace" => script::Meeting::Replace,
        _ => return Err("--there is stop, skip, add or replace".into()),
    };
    let mut s = place(db, false, args)?.write(args)?;
    schema(&mut *s, args.one("--schema"))?;
    let kind = kind(&*s)?;
    let how = script::How { there, ..script::How::default() };
    ran(args, &script::restore(&mut *s, kind, Path::new(file), &how, &Progress::default()).map_err(why)?)
}

fn both(args: &Args, from: &str, to: &str) -> Result<[Box<dyn Session>; 2], String> {
    let mut a = place(from, false, args)?.read()?;
    let mut b = place(to, true, args)?.read()?;
    schema(&mut *a, args.one("--schema"))?;
    schema(&mut *b, args.one("--to-schema").or_else(|| args.one("--schema")))?;
    Ok([a, b])
}

fn structure(args: &Args) -> Done {
    args.only(&["-o", "--schema", "--to-schema", "--table"])?;
    let [from, to] = args.named(["<from>", "<to>"])?;
    let [mut a, mut b] = both(args, from, to)?;
    let kind = kind(&*b)?;
    if self::kind(&*a)? != kind {
        return Err("tables are compared between databases of one kind".into());
    }
    let (was, is) = (design::read(&mut *a, kind).map_err(why)?, design::read(&mut *b, kind).map_err(why)?);
    let only = Some(args.all("--table")).filter(|t| !t.is_empty());
    if let Some(t) = only.iter().flatten().find(|t| was.iter().chain(&is).all(|x| x.name != **t)) {
        return Err(format!("neither has a table {t}"));
    }
    let mut c = compare::compare(kind, &b.caps().syntax, &was, &is, only.as_deref())?;
    c.tables.retain(|t| only.as_ref().is_none_or(|o| o.contains(&t.name)));
    let differ = c.tables.iter().filter(|t| t.state != "same").count();
    if let Some(path) = args.one("-o") {
        written(path, kind, &c.script.statements, &c.script.warnings)?;
    }
    tell(args, &json!(c), || {
        let mut out = String::new();
        for t in c.tables.iter().filter(|t| t.state != "same") {
            out += &format!("{:8} {}", t.state, t.name);
            if !t.what.is_empty() {
                out += &format!(": {}", t.what.join("; "));
            }
            if !t.problem.is_empty() {
                out += &format!(" ({})", t.problem);
            }
            out.push('\n');
        }
        out + &format!("{differ} of {} tables differ\n", c.tables.len())
    });
    Ok(code(differ > 0))
}

fn content(args: &Args) -> Done {
    args.only(&["-o", "--schema", "--to-schema", "--to-table", "--key", "--leave"])?;
    let [from, to, table] = args.named(["<from>", "<to>", "<table>"])?;
    let [mut a, mut b] = both(args, from, to)?;
    let of = |table: &str| rows::Of { schema: String::new(), table: table.into() };
    let ask = rows::Ask {
        from: of(table),
        to: of(args.one("--to-table").unwrap_or(table)),
        key: args.all("--key"),
        leave: args.all("--leave"),
    };
    let temp = Folder::new()?;
    let mut r = rows::compare(&mut *a, &mut *b, &ask, &temp.0, &Progress::default()).map_err(why)?;
    let differ = r.new + r.gone + r.changed;
    if let Some(path) = args.one("-o") {
        if r.more {
            r.notes.push(format!("only the first {} rows that differ are in the script", r.rows.len()));
        }
        // What is gone first: a new row may have its key.
        let gone = |x: &&rows::Row| x.state == rows::State::Gone;
        let (first, then): (Vec<_>, Vec<_>) = r.rows.iter().partition(gone);
        let all: Vec<String> =
            first.into_iter().chain(then).map(|x| x.sql.clone()).filter(|s| !s.is_empty()).collect();
        written(path, kind(&*b)?, &all, &r.notes)?;
    }
    for n in &r.notes {
        eprintln!("{n}");
    }
    tell(args, &json!(r), || {
        format!("{} same, {} new, {} changed, {} gone\n", r.same, r.new, r.changed, r.gone)
    });
    Ok(code(differ > 0))
}

fn migrate(args: &Args) -> Done {
    args.only(&["--apply", "--schema"])?;
    let [db, folder] = args.named(["<db>", "<folder>"])?;
    let (at, folder) = (place(db, false, args)?, Path::new(folder));
    let mut s = if args.has("--apply") { at.write(args)? } else { at.read()? };
    schema(&mut *s, args.one("--schema"))?;
    let all = migrations::look(&mut *s, folder).map_err(why)?;
    let waiting: Vec<String> = all.iter().filter(|m| m.state == "waiting").map(|m| m.name.clone()).collect();
    // A file that is not what was applied is for a person to look at.
    let odd: Vec<_> = all.iter().filter(|m| matches!(m.state, "changed" | "missing")).collect();
    if !args.has("--apply") {
        tell(args, &json!(all), || all.iter().map(|m| format!("{:8} {}\n", m.state, m.name)).collect());
        return Ok(code(!waiting.is_empty() || !odd.is_empty()));
    }
    if !odd.is_empty() {
        let odd: Vec<_> = odd.iter().map(|m| format!("{} is {}", m.name, m.state)).collect();
        return Err(format!("{}\nnothing was applied", odd.join("\n")));
    }
    if waiting.is_empty() {
        tell(args, &json!({"done": 0, "of": 0}), || "nothing waits\n".into());
        return Ok(ExitCode::SUCCESS);
    }
    let kind = kind(&*s)?;
    let r = migrations::apply(&mut *s, kind, folder, &waiting).map_err(why)?;
    if let Some(e) = r.error {
        return Err(format!("{}\n  {}", e.message, r.at.unwrap_or_default()));
    }
    tell(args, &json!({"done": waiting.len(), "names": waiting}), || {
        waiting.iter().map(|n| format!("applied  {n}\n")).collect()
    });
    Ok(ExitCode::SUCCESS)
}

fn connections(args: &Args) -> Done {
    args.only(&[])?;
    let [] = args.named([])?;
    let all = home()?.connections()?;
    let told: Vec<_> = all
        .iter()
        .map(|c| {
            // Its address as a target tells it: never with a password.
            let at = serde_json::from_value::<Target>(c.target.clone()).map(|t| format!("{t:?}"));
            json!({"id": c.id, "name": c.name, "address": at.unwrap_or_default()})
        })
        .collect();
    tell(args, &json!(told), || {
        told.iter()
            .map(|c| {
                format!(
                    "{}\t{}\t{}\n",
                    c["name"].as_str().unwrap(),
                    c["address"].as_str().unwrap(),
                    c["id"].as_str().unwrap()
                )
            })
            .collect()
    });
    Ok(ExitCode::SUCCESS)
}

fn main() -> ExitCode {
    let mut all = std::env::args().skip(1);
    let command = all.next().unwrap_or_default();
    let rest: Vec<String> = all.collect();
    if matches!(&*command, "" | "help" | "-h" | "--help") || rest.iter().any(|a| a == "--help" || a == "-h") {
        say(HELP);
        return ExitCode::SUCCESS;
    }
    if matches!(&*command, "-V" | "--version" | "version") {
        say(&format!("workbench-cli {}\n", env!("CARGO_PKG_VERSION")));
        return ExitCode::SUCCESS;
    }
    let done = Args::read(rest.into_iter()).and_then(|args| match &*command {
        "connections" => connections(&args),
        "export" => export(&args),
        "run" => run(&args),
        "backup" => backup(&args),
        "restore" => restore(&args),
        "compare" => structure(&args),
        "rows" => content(&args),
        "migrate" => migrate(&args),
        "driver" => drivers(&args),
        c => Err(format!("{c} is not a command: workbench-cli --help")),
    });
    done.unwrap_or_else(|e| {
        eprintln!("{e}");
        ExitCode::from(2)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address() {
        let t = address("anna:p%40ss%25@db.example:20200/shop@dev?tls=true", false).unwrap();
        let Target::Nucleus { host, port, user, password, database, tls, .. } = t else { panic!() };
        assert_eq!((&*host, port, &*user, &*database), ("db.example", 20200, "anna", "shop@dev"));
        assert_eq!((password.as_deref(), tls), (Some("p@ss%"), Some(true)));
        let Target::Nucleus { host, port, database, .. } = address("[::1]", false).unwrap() else { panic!() };
        assert_eq!((&*host, port, &*database), ("::1", 20035, "nucleus"));
        for wrong in ["", "u:secret@", "u:secret@h:x", "u:secret@h?secret=1", "u:%zz@h"] {
            let e = address(wrong, false).unwrap_err();
            assert!(!e.contains("secret") && !e.contains("zz"), "{e}");
        }
    }

    #[test]
    fn arguments() {
        let read = |all: &[&str]| Args::read(all.iter().map(ToString::to_string));
        let a = read(&["db", "--schema=x", "--table", "a", "--table", "b", "--json", "--", "-1"]).unwrap();
        assert_eq!(a.named(["db", "n"]).unwrap(), ["db", "-1"]);
        assert_eq!((a.one("--schema"), a.all("--table").len(), a.has("--json")), (Some("x"), 2, true));
        assert!(a.only(&["--schema"]).is_err() && a.only(&["--schema", "--table"]).is_ok());
        assert!(read(&["--tabel", "x"]).is_err() && read(&["--table"]).is_err());
        assert!(a.named(["db"]).is_err() && a.named(["a", "b", "c"]).is_err());
    }
}
