// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! Every pair of real databases that can be linked, linked: read and written
//! through, found again, dropped. `WORKBENCH_TEST_LINKS` names a file with a
//! database a line, parted by bars: what it is (`postgres`), its driver's
//! jars (semicolons between them), its JDBC address, user, password, the host and port the others reach
//! it at, its database, its schema. A nucleus has no jars, and `host:port` for
//! its address. Without the file there is nothing to test.

use std::sync::atomic::{AtomicUsize, Ordering};

use wb_core::driver::{Certificates, Failure, Session};
use wb_core::jdbc::Jdbc;
use wb_core::library::Library;
use wb_core::links::{self, Engine, Link, Way, Writes};
use wb_core::network;
use wb_core::nucleus::Nucleus;

#[derive(Clone)]
struct Server {
    engine: Engine,
    jar: String,
    url: String,
    user: String,
    password: String,
    host: String,
    port: u16,
    database: String,
    schema: String,
}

impl Server {
    fn read(line: &str) -> Self {
        let f: Vec<&str> = line.split('|').map(str::trim).collect();
        Server {
            engine: serde_json::from_value(f[0].into()).unwrap(),
            jar: f[1].into(),
            url: f[2].into(),
            user: f[3].into(),
            password: f[4].into(),
            host: f[5].into(),
            port: f[6].parse().unwrap(),
            database: f[7].into(),
            schema: f[8].into(),
        }
    }

    fn open(&self, library: &Library) -> Box<dyn Session> {
        if self.engine == Engine::Nucleus {
            let (host, port) = self.url.rsplit_once(':').unwrap();
            let (port, password) = (port.parse().unwrap(), Some(self.password.clone()));
            let files = Certificates::default();
            let s =
                Nucleus::connect(host, port, &self.user, password, &self.database, Some(false), &files, None);
            return Box::new(s.unwrap_or_else(|e| panic!("{}: {}", self.url, e.message)));
        }
        let jars: Vec<_> = self.jar.split(';').map(Into::into).collect();
        let d = library.add(&jars, None).unwrap();
        let s = Jdbc::connect(library, &d.id, &self.url, &self.user, &self.password);
        Box::new(s.unwrap_or_else(|e| panic!("{:?}: {}", self.engine, e.message)))
    }

    /// As its own database calls a table of it.
    fn own(&self, table: &str) -> String {
        match self.engine {
            Engine::Mysql | Engine::Mariadb | Engine::Clickhouse => format!("{}.{table}", self.database),
            Engine::Trino => format!("{}.{}.{table}", self.database, self.schema),
            _ => format!("{}.{table}", self.schema),
        }
    }
}

fn run(s: &mut dyn Session, sql: &str) -> Result<Vec<Vec<String>>, Failure> {
    links::texts(s, sql)
}

#[test]
fn every_pair() {
    let Ok(file) = std::env::var("WORKBENCH_TEST_LINKS") else {
        eprintln!("skipped: WORKBENCH_TEST_LINKS is not set");
        return;
    };
    let text = std::fs::read_to_string(file).unwrap();
    let all: Vec<Server> =
        text.lines().filter(|l| !l.trim().is_empty() && !l.starts_with('#')).map(Server::read).collect();
    let data = std::env::temp_dir().join(format!("wb-links-{}", std::process::id()));
    let library = Library::open(&data).unwrap();
    for (i, s) in all.iter().enumerate() {
        let mut to = s.open(&library);
        let (table, more) = match s.engine {
            Engine::Clickhouse => ("(id Int32, name String)", " ENGINE = MergeTree ORDER BY id"),
            Engine::Trino => ("(id integer, name varchar)", ""),
            Engine::Oracle => ("(id int PRIMARY KEY, name varchar(20))", ""),
            _ => ("(id int NOT NULL PRIMARY KEY, name varchar(20))", ""),
        };
        if s.engine == Engine::Duckdb || s.schema.is_empty() && s.engine == Engine::Trino {
            continue;
        }
        if s.engine == Engine::Trino {
            let _ = run(&mut *to, &format!("CREATE CATALOG {} USING memory", s.database));
        }
        let t = s.own(&format!("far{i}"));
        let _ = run(&mut *to, &format!("DROP TABLE {t}"));
        run(&mut *to, &format!("CREATE TABLE {t} {table}{more}"))
            .unwrap_or_else(|e| panic!("{t}: {}", e.message));
        run(&mut *to, &format!("INSERT INTO {t} VALUES (1, 'egy')")).unwrap();
    }
    // A login ends a nucleus's open change of the schema (nucleus #78): one at a time.
    let turn = std::sync::Mutex::new(());
    let (tried, failed) = (AtomicUsize::new(0), std::sync::Mutex::new(Vec::new()));
    std::thread::scope(|scope| {
        for (r, reader) in all.iter().enumerate() {
            let (all, library, tried, failed, turn) = (&all, &library, &tried, &failed, &turn);
            scope.spawn(move || {
                for (o, other) in all.iter().enumerate() {
                    let Some(about) = links::about(reader.engine, other.engine) else { continue };
                    // A nucleus does not read itself.
                    if reader.engine == Engine::Nucleus && (r == o || other.schema.is_empty() && about.schema)
                    {
                        continue;
                    }
                    for (way, reads_only) in about.ways.iter().flat_map(|w| [(*w, true), (*w, false)]) {
                        tried.fetch_add(1, Ordering::Relaxed);
                        let ours = other.engine == Engine::Nucleus;
                        let _alone = ours.then(|| turn.lock().unwrap_or_else(|e| e.into_inner()));
                        if let Err(why) = pair(library, reader, other, (r, o), way, reads_only) {
                            // Told before anything is done: right on that machine.
                            if why.contains("runs on Linux") {
                                eprintln!(
                                    "{:?} <- {:?}: refused, as it is on Linux",
                                    reader.engine, other.engine
                                );
                                continue;
                            }
                            let which = format!("{:?} <- {:?}", reader.engine, other.engine);
                            failed.lock().unwrap().push(format!("{which} ({way:?}, {reads_only}): {why}"));
                        }
                    }
                }
            });
        }
    });
    let failed = failed.into_inner().unwrap();
    eprintln!("{} tried, {} failed", tried.load(Ordering::Relaxed), failed.len());
    assert!(failed.is_empty(), "\n{}", failed.join("\n\n"));
}

fn pair(
    library: &Library,
    reader: &Server,
    other: &Server,
    (r, o): (usize, usize),
    way: Way,
    reads_only: bool,
) -> Result<(), String> {
    let about = links::about(reader.engine, other.engine).unwrap();
    let say = |what: &str, e: Failure| format!("{what}: {}", e.message);
    let (mut here, mut there) = (reader.open(library), other.open(library));
    let mut link = Link {
        name: format!("l{r}_{o}"),
        kind: other.engine,
        host: other.host.clone(),
        port: other.port,
        database: other.database.clone(),
        user: other.user.clone(),
        password: other.password.clone(),
        tls: false,
        trust: String::new(),
        way,
        schema: other.schema.clone(),
        // The schema of an import stays: no attachment may be called so then.
        into: format!("{}{r}_{o}", if way == Way::Attach { "a" } else { "i" }),
        reads_only,
        tables: Vec::new(),
        version: String::new(),
    };
    // From this machine the containers are elsewhere.
    if matches!(reader.engine, Engine::Duckdb | Engine::Nucleus) {
        let at = other.url.rsplit("//").next().unwrap().split(['/', ';']).next().unwrap();
        let (host, port) = at.split_once(':').unwrap();
        (link.host, link.port) = (host.into(), port.parse().unwrap());
    }
    if about.tables {
        let got = links::tables(&mut |q| run(&mut *there, q), other.engine, &other.database, &other.schema)
            .map_err(|e| say("its tables", e))?;
        (link.tables, link.version) = (got.tables, got.version);
        // Of those only ours: another thread makes and drops its own there.
        link.tables.retain(|t| t.name.eq_ignore_ascii_case(&format!("far{o}")));
    }
    let mut ask = |q: &str| run(&mut *here, q);
    // What a try before this left.
    if let Ok(acts) = links::unlink(&mut ask, reader.engine, &link.name) {
        let _ = links::apply(&mut ask, reader.engine, &acts);
    }
    links::make(&mut ask, reader.engine, &link).map_err(|e| format!("making it: {e}"))?;
    let done = (|| {
        links::reached(&mut ask, reader.engine, &link).map_err(|e| format!("not reached: {}", e.message))?;
        // By its name alone, and one that is not there.
        if let Some(got) = links::tried(&mut ask, reader.engine, &link.name) {
            got.map_err(|e| format!("tried: {}", e.message))?;
            if !matches!(links::tried(&mut ask, reader.engine, "nobody_there"), Some(Err(_))) {
                return Err("a link that is not there was reached".into());
            }
        }
        let table = about
            .path
            .replace("{name}", &link.name)
            .replace("{into}", &link.into)
            .replace("{database}", &other.database)
            .replace("SCHEMA", &other.schema)
            .replace(".schema.", &format!(".{}.", other.schema))
            .replace("schema.", &format!("{}.", other.schema))
            .replace("TABLE", &format!("FAR{o}"))
            .replace("table", &format!("far{o}"));
        let got = ask(&format!("SELECT name FROM {table} WHERE id = 1")).map_err(|e| say(&table, e))?;
        if got != [["egy"]] {
            return Err(format!("{table} read as {got:?}"));
        }
        let id = 10 + r * 4 + usize::from(way == Way::Attach) * 2 + usize::from(reads_only);
        let wrote = ask(&format!("INSERT INTO {table} VALUES ({id}, 'new')"));
        let may = match about.writing(way) {
            Writes::Never => false,
            Writes::Choice => !reads_only,
            Writes::Login => true,
        };
        match (may, wrote) {
            (true, Err(e)) => return Err(say("it should take a row", e)),
            (false, Ok(_)) => return Err("it took a row, and should only read".into()),
            _ => {}
        }
        let n = run(
            &mut *there,
            &format!("SELECT count(*) FROM {} WHERE id = {id}", other.own(&format!("far{o}"))),
        )
        .map_err(|e| say("counting there", e))?;
        if n[0][0] != if may { "1" } else { "0" } {
            return Err(format!("{} rows are there of the one written", n[0][0]));
        }
        Ok(())
    })();
    // Found again, as the page draws it.
    let seen = if reader.engine == Engine::Duckdb {
        network::look_here(&mut |q| run(&mut *here, q), "DuckDB")
    } else {
        let kind = here.caps().admin.map(|a| a.kind).or(here.caps().design.map(|d| d.kind));
        network::look(&mut *here, kind)
    };
    let found = seen.reads.iter().find(|x| x.name.eq_ignore_ascii_case(&link.name)).cloned();
    let mut ask = |q: &str| run(&mut *here, q);
    let gone = links::unlink(&mut ask, reader.engine, &link.name)
        .and_then(|acts| links::apply(&mut ask, reader.engine, &acts))
        .map_err(|e| format!("dropping it: {e}"));
    done?;
    let found = found.ok_or_else(|| format!("not found again, but {:?}", seen.reads))?;
    if reader.engine == Engine::Nucleus
        && found.writable != (way == Way::Attach && !reads_only && about.writing(way) == Writes::Choice)
    {
        return Err(format!("told as writable or not, wrongly: {found:?}"));
    }
    // Trino does not tell where it leads.
    if reader.engine != Engine::Trino && (&found.host, found.port) != (&link.host, Some(link.port)) {
        return Err(format!("found as {found:?}"));
    }
    if reader.engine != Engine::Trino && found.database != other.database && !found.database.is_empty() {
        return Err(format!("found as of another database: {found:?}"));
    }
    gone?;
    // The other's rows stay.
    let left = run(&mut *there, &format!("SELECT name FROM {} WHERE id = 1", other.own(&format!("far{o}"))));
    if left.map_err(|e| say("after it", e))? != [["egy"]] {
        return Err("the other's table lost its rows".into());
    }
    Ok(())
}
