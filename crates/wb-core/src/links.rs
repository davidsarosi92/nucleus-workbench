// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! One database made to see the tables of another, each system in its own
//! way: a foreign server, a linked server, a database link, a catalog. What
//! the pairs can do is in `about`; a form shows no more than that.

use serde::{Deserialize, Serialize};

use crate::design::Kind;
use crate::driver::Failure;
use crate::script;

/// Those that link or are linked to: more than those with a designer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Engine {
    Nucleus,
    Postgres,
    Mysql,
    Mariadb,
    Sqlserver,
    Oracle,
    Db2,
    Duckdb,
    Clickhouse,
    Trino,
}

use Engine::*;

/// Runs a statement in the database that is looked at or changed.
pub type Ask<'a> = dyn FnMut(&str) -> Result<Vec<Vec<String>>, Failure> + 'a;

/// A text as nucleus takes it.
pub(crate) fn nucleus_text(s: &str) -> String {
    Nucleus.text(s)
}

/// For those that run in a session.
pub fn texts(s: &mut dyn crate::driver::Session, sql: &str) -> Result<Vec<Vec<String>>, Failure> {
    crate::design::texts(s, sql)
}

impl Engine {
    /// By what the workbench knows of it, or else by what it calls itself.
    pub fn of(kind: Option<Kind>, server: &str) -> Option<Self> {
        Some(match kind {
            Some(Kind::Nucleus) => Nucleus,
            Some(Kind::Postgres) => Postgres,
            Some(Kind::Mysql) => Mysql,
            Some(Kind::Mariadb) => Mariadb,
            Some(Kind::Sqlserver) => Sqlserver,
            Some(Kind::Oracle) => Oracle,
            None => {
                let s = server.to_lowercase();
                [("db2", Db2), ("duckdb", Duckdb), ("clickhouse", Clickhouse), ("trino", Trino)]
                    .into_iter()
                    .find(|(n, _)| s.starts_with(n))?
                    .1
            }
        })
    }

    fn kind(self) -> Option<Kind> {
        Some(match self {
            Nucleus => Kind::Nucleus,
            Postgres => Kind::Postgres,
            Mysql => Kind::Mysql,
            Mariadb => Kind::Mariadb,
            Sqlserver => Kind::Sqlserver,
            Oracle => Kind::Oracle,
            _ => return None,
        })
    }

    fn name(self, n: &str) -> String {
        self.kind().map(Kind::syntax).unwrap_or_default().quoted(n)
    }

    fn text(self, s: &str) -> String {
        let mut out = String::new();
        match self.kind() {
            Some(k) => script::text(&mut out, k, s),
            None => {
                let s = if self == Clickhouse { s.replace('\\', "\\\\") } else { s.into() };
                out = format!("'{}'", s.replace('\'', "''"));
            }
        }
        out
    }

    fn mysql(self) -> bool {
        matches!(self, Mysql | Mariadb)
    }

    /// Links are the server's, whichever of its databases made them.
    pub fn wide(self) -> bool {
        self.mysql() || matches!(self, Sqlserver | Clickhouse | Trino)
    }

    /// Several statements happen all or none.
    fn together(self) -> bool {
        matches!(self, Nucleus | Postgres | Db2)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Way {
    /// The other's tables are seen as they are there, new ones too.
    Attach,
    /// Those there are now become tables of a schema here.
    Import,
}

/// Whether rows can be written through a link.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Writes {
    Never,
    /// As the link is made: reading only, or not.
    Choice,
    /// Whatever the login may do there: a link cannot say less.
    Login,
}

/// What a pair can do, the first the one that reads.
#[derive(Clone, Copy, Debug, Serialize)]
pub struct About {
    pub ways: &'static [Way],
    /// The tables go into a schema (a database, for MySQL) of a name of its own.
    pub into: bool,
    /// It has to be said whose tables, there.
    pub schema: bool,
    /// The link can be encrypted and the certificate checked.
    pub tls: bool,
    /// It can be told which certificate to trust.
    pub trust: bool,
    pub writes: Writes,
    /// Attached, the tables are only read unless the link says otherwise.
    pub attached_choice: bool,
    /// Through nucleus's bridge to ODBC drivers: host and port are the
    /// bridge's, and the database is what the bridge calls it.
    pub bridge: bool,
    /// They are made one by one: which there are is asked of the other first.
    pub tables: bool,
    /// Lost when the page it was made in is closed.
    pub passing: bool,
    /// How a table is read; `{name}`, `{into}`, `{schema}` and `{database}`
    /// are the link's.
    pub path: &'static str,
}

impl About {
    /// The same, of the way that was chosen.
    pub fn writing(&self, way: Way) -> Writes {
        match self.writes {
            Writes::Login if self.attached_choice && way == Way::Attach => Writes::Choice,
            w => w,
        }
    }
}

pub fn about(reader: Engine, other: Engine) -> Option<About> {
    let import = About {
        ways: &[Way::Import],
        into: true,
        schema: true,
        tls: false,
        trust: false,
        writes: Writes::Login,
        attached_choice: false,
        bridge: false,
        tables: false,
        passing: false,
        path: "{into}.table",
    };
    let attach = About { ways: &[Way::Attach], into: false, ..import };
    Some(match (reader, other) {
        (Nucleus, Nucleus | Postgres | Mysql | Mariadb | Sqlserver | Clickhouse | Trino) => About {
            ways: &[Way::Attach, Way::Import],
            // What is a database there is a schema here.
            schema: matches!(other, Nucleus | Postgres | Sqlserver | Trino),
            tls: true,
            trust: true,
            writes: if other == Nucleus { Writes::Never } else { Writes::Login },
            attached_choice: true,
            ..import
        },
        (Nucleus, Oracle | Db2) => About {
            ways: &[Way::Attach, Way::Import],
            tls: true,
            trust: true,
            attached_choice: true,
            bridge: true,
            ..import
        },
        (Postgres, Postgres) => About { tls: true, writes: Writes::Choice, ..import },
        // What is a database there is a schema here.
        (Postgres, Mysql | Mariadb) => About { schema: false, ..import },
        (Postgres, Sqlserver) => About { writes: Writes::Never, ..import },
        (Postgres, Oracle) => About { tls: true, writes: Writes::Choice, ..import },
        (Mysql | Mariadb, Mysql | Mariadb) => About { schema: false, tables: true, ..import },
        (Sqlserver, Sqlserver) => {
            About { schema: false, tls: true, path: "{name}.{database}.dbo.table", ..attach }
        }
        (Sqlserver, Oracle) => About { schema: false, tls: true, path: "{name}..SCHEMA.TABLE", ..attach },
        (Oracle, Oracle) => About { schema: false, tls: true, path: "schema.table@{name}", ..attach },
        (Db2, Db2) => About { tables: true, ..import },
        (Duckdb, Postgres) => About {
            schema: false,
            tls: true,
            writes: Writes::Choice,
            passing: true,
            path: "{name}.schema.table",
            ..attach
        },
        (Duckdb, Mysql | Mariadb) => About {
            schema: false,
            tls: true,
            writes: Writes::Choice,
            passing: true,
            path: "{name}.table",
            ..attach
        },
        (Clickhouse, Postgres) => About { path: "{name}.table", ..attach },
        (Clickhouse, Mysql | Mariadb) => About { schema: false, path: "{name}.table", ..attach },
        (Trino, Postgres | Sqlserver | Oracle) => {
            About { schema: false, tls: true, path: "{name}.schema.table", ..attach }
        }
        (Trino, Mysql | Mariadb | Clickhouse) => {
            About { schema: false, tls: true, path: "{name}.{database}.table", ..attach }
        }
        _ => return None,
    })
}

/// A table of the other, for those that make them one by one.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Table {
    pub name: String,
    /// Its columns and key as SQL, where they have to be said again.
    #[serde(default)]
    pub columns: String,
}

/// What the other tells of itself for that.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Tables {
    pub version: String,
    pub tables: Vec<Table>,
}

/// One database made to see the tables of another.
#[derive(Clone, Debug, Deserialize)]
pub struct Link {
    /// What the other server is called here.
    pub name: String,
    /// The other's.
    pub kind: Engine,
    pub host: String,
    pub port: u16,
    pub database: String,
    pub user: String,
    #[serde(default)]
    pub password: String,
    #[serde(default)]
    pub tls: bool,
    /// For a certificate no public authority issued: its authority's (PEM),
    /// or its own fingerprint (SHA-256).
    #[serde(default)]
    pub trust: String,
    pub way: Way,
    /// Whose tables, there.
    #[serde(default)]
    pub schema: String,
    /// Where they are seen, here.
    #[serde(default)]
    pub into: String,
    /// Kept from writing, where that can be chosen.
    #[serde(default)]
    pub reads_only: bool,
    #[serde(default)]
    pub tables: Vec<Table>,
    /// The other's version, where it has to be said.
    #[serde(default)]
    pub version: String,
}

/// One statement of a link.
#[derive(Clone, Debug)]
pub struct Act {
    pub sql: String,
    /// Without passwords.
    pub shown: String,
    /// What takes it back, where nothing is all or none.
    undo: Option<String>,
    /// Not needed if this gives a row.
    unless: Option<String>,
}

fn act(sql: impl Into<String>) -> Act {
    let sql = sql.into();
    Act { shown: sql.clone(), sql, undo: None, unless: None }
}

impl Act {
    /// `f` with the password, and with what is shown for it.
    fn hiding(password: &str, f: impl Fn(&str) -> String) -> Self {
        Self { shown: f("•••"), ..act(f(password)) }
    }

    fn undo(self, sql: impl Into<String>) -> Self {
        Self { undo: Some(sql.into()), ..self }
    }
}

/// The secret of a nucleus link's password; so that it goes with the link.
fn secret(name: &str) -> String {
    format!("{name}_password")
}

/// A name that needs no quotes anywhere, nor means anything in an address.
fn plain(n: &str) -> bool {
    n.len() <= 60
        && n.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Host and port, an IPv6 address in brackets.
fn at(l: &Link) -> String {
    let h = l.host.trim();
    if h.contains(':') { format!("[{h}]:{}", l.port) } else { format!("{h}:{}", l.port) }
}

/// Oracle's short address of a service.
fn service(l: &Link) -> String {
    format!("{}//{}/{}", if l.tls { "tcps:" } else { "" }, at(l), l.database.trim())
}

pub fn link(reader: Engine, l: &Link) -> Result<Vec<Act>, String> {
    let about = about(reader, l.kind)
        .filter(|a| a.ways.contains(&l.way))
        .ok_or("these two cannot be linked this way")?;
    let l = &Link {
        name: l.name.trim().into(),
        host: l.host.trim().into(),
        database: l.database.trim().into(),
        user: l.user.trim().into(),
        schema: l.schema.trim().into(),
        into: l.into.trim().into(),
        ..l.clone()
    };
    for (what, v) in
        [("a name", &l.name), ("a host", &l.host), ("a database", &l.database), ("a user", &l.user)]
    {
        if v.is_empty() {
            return Err(format!("{what} is needed"));
        }
    }
    if about.schema && l.schema.is_empty() || about.into && l.into.is_empty() {
        return Err("a schema is needed on both sides".into());
    }
    // A driver could read options of its own out of them.
    if about.bridge && [&l.user, &l.password].iter().any(|s| s.contains([';', '{', '}'])) {
        return Err("the bridge takes no user or password with ; or a brace".into());
    }
    if l.tls && !about.tls {
        return Err("this link cannot be encrypted from here".into());
    }
    let trusted = if about.trust && l.tls { trusted(&l.trust)? } else { None };
    if !matches!(reader, Nucleus | Postgres) && !(plain(&l.name) && (!about.into || plain(&l.into))) {
        return Err(
            "the name may only have letters without accents, digits and _, and begins with no digit".into()
        );
    }
    if l.host.contains(|c: char| c.is_whitespace() || "/?;,&#'\"@\\".contains(c)) {
        return Err(format!("“{}” is no host", l.host));
    }
    if about.tables && l.tables.is_empty() {
        return Err("the other database has no tables that this login sees".into());
    }
    match reader {
        Nucleus => Ok(nucleus(l, trusted)),
        Postgres => Ok(postgres(l)),
        Mysql | Mariadb => Ok(mysql(reader, l)),
        Sqlserver => Ok(sqlserver(l)),
        Oracle => oracle(l),
        Db2 => db2(l),
        Duckdb => Ok(duckdb(l)),
        Clickhouse => Ok(vec![clickhouse(l)]),
        Trino => Ok(vec![trino(l)?]),
    }
}

/// The option that says which certificate to trust, and its value.
fn trusted(s: &str) -> Result<Option<(&'static str, String)>, String> {
    let s = s.trim();
    if s.is_empty() {
        return Ok(None);
    }
    if s.starts_with("-----BEGIN CERTIFICATE-----") && s.contains("-----END CERTIFICATE-----") {
        return Ok(Some(("tls_ca", s.into())));
    }
    // As openssl writes it: `sha256 Fingerprint=A1:B2:…`.
    let hash = s.rsplit('=').next().unwrap_or(s).replace([':', ' '], "");
    if hash.len() == 64 && hash.chars().all(|c| c.is_ascii_hexdigit()) {
        return Ok(Some(("tls_pin", hash.to_uppercase())));
    }
    Err("this is neither a certificate (PEM) nor a SHA-256 fingerprint of one".into())
}

fn nucleus(l: &Link, trusted: Option<(&str, String)>) -> Vec<Act> {
    let (q, t) = (|n: &str| Nucleus.name(n), |s: &str| Nucleus.text(s));
    let name = q(&l.name);
    // Said either way: what it is unsaid has changed between releases.
    let (wrapper, on, off) = match l.kind {
        Nucleus => ("nucleus", "tls 'on'", "tls 'off'"),
        Postgres => ("postgres", "sslmode 'verify-full'", "sslmode 'disable'"),
        Clickhouse => ("clickhouse", "tls 'verify'", "tls 'off'"),
        Trino => ("trino", "tls 'verify'", "tls 'off'"),
        Sqlserver => ("sqlserver", "tls 'verify'", "tls 'off'"),
        Oracle | Db2 => ("odbc", "tls 'verify'", "tls 'off'"),
        _ => ("mysql", "tls 'verify'", "tls 'off'"),
    };
    let mut tls = if l.tls { on } else { off }.to_string();
    if let Some((option, value)) = trusted {
        tls += &format!(", {option} {}", t(&value));
    }
    let schema = if about(Nucleus, l.kind).is_some_and(|a| a.schema) { &l.schema } else { &l.database };
    let mut out = vec![act(format!(
        "CREATE SERVER {name} FOREIGN DATA WRAPPER {wrapper} OPTIONS (host {}, port {}, dbname {}, {tls})",
        t(&l.host),
        t(&l.port.to_string()),
        t(&l.database)
    ))];
    let mut by = format!("user {}", t(&l.user));
    if !l.password.is_empty() {
        let kept = secret(&l.name);
        out.push(Act::hiding(&l.password, |p| format!("CREATE SECRET {} VALUE {}", q(&kept), t(p))));
        by += &format!(", secret {}", t(&kept));
    }
    out.push(act(format!("CREATE USER MAPPING FOR CURRENT_USER SERVER {name} OPTIONS ({by})")));
    if l.way == Way::Attach {
        // From 0.5.1; said only where it is asked for, so that 0.5.0 attaches too.
        let write = about(Nucleus, l.kind).is_some_and(|a| a.writing(l.way) == Writes::Choice);
        let write = if write && !l.reads_only { ", writable 'true'" } else { "" };
        out.push(act(format!(
            "ATTACH SERVER {name} AS {} OPTIONS (schema {}{write})",
            q(&l.into),
            t(schema)
        )));
    } else {
        // Every nucleus has `public`; one before 0.5.0 makes no other.
        if l.into != "public" {
            out.push(act(format!("CREATE SCHEMA IF NOT EXISTS {}", q(&l.into))));
        }
        out.push(act(format!("IMPORT FOREIGN SCHEMA {} FROM SERVER {name} INTO {}", q(schema), q(&l.into))));
    }
    out
}

/// The extension of PostgreSQL's that reads another system.
fn wrapper(other: Engine) -> &'static str {
    match other {
        Mysql | Mariadb => "mysql_fdw",
        Sqlserver => "tds_fdw",
        Oracle => "oracle_fdw",
        _ => "postgres_fdw",
    }
}

fn postgres(l: &Link) -> Vec<Act> {
    let (q, t) = (|n: &str| Postgres.name(n), |s: &str| Postgres.text(s));
    let (name, fdw) = (q(&l.name), wrapper(l.kind));
    let (host, port) = (t(&l.host), t(&l.port.to_string()));
    let (server, user, schema, how) = match l.kind {
        Mysql | Mariadb => (format!("host {host}, port {port}"), "username", &l.database, ""),
        Sqlserver => (
            format!("servername {host}, port {port}, database {}", t(&l.database)),
            "username",
            &l.schema,
            "",
        ),
        Oracle => (
            format!("dbserver {}", t(&service(l))),
            "user",
            &l.schema,
            if l.reads_only { " OPTIONS (readonly 'true')" } else { "" },
        ),
        _ => {
            let mut o = format!("host {host}, port {port}, dbname {}", t(&l.database));
            if l.tls {
                o += ", sslmode 'verify-full'";
            }
            if l.reads_only {
                o += ", updatable 'false', truncatable 'false'";
            }
            (o, "user", &l.schema, "")
        }
    };
    let mut out = vec![
        act(format!("CREATE EXTENSION IF NOT EXISTS {fdw}")),
        act(format!("CREATE SERVER {name} FOREIGN DATA WRAPPER {fdw} OPTIONS ({server})")),
        Act::hiding(&l.password, |p| {
            let p = if l.password.is_empty() { String::new() } else { format!(", password {}", t(p)) };
            format!("CREATE USER MAPPING FOR CURRENT_USER SERVER {name} OPTIONS ({user} {}{p})", t(&l.user))
        }),
    ];
    if l.into != "public" {
        out.push(act(format!("CREATE SCHEMA IF NOT EXISTS {}", q(&l.into))));
    }
    out.push(act(format!("IMPORT FOREIGN SCHEMA {} FROM SERVER {name} INTO {}{how}", q(schema), q(&l.into))));
    out
}

fn mysql(reader: Engine, l: &Link) -> Vec<Act> {
    let (q, t) = (|n: &str| reader.name(n), |s: &str| reader.text(s));
    let (name, into) = (q(&l.name), q(&l.into));
    let mut out = vec![
        Act::hiding(&l.password, |p| {
            format!(
                "CREATE SERVER {name} FOREIGN DATA WRAPPER mysql OPTIONS \
                 (HOST {}, PORT {}, DATABASE {}, USER {}, PASSWORD {})",
                t(&l.host),
                l.port,
                t(&l.database),
                t(&l.user),
                t(p)
            )
        })
        .undo(format!("DROP SERVER {name}")),
        act(format!("CREATE DATABASE IF NOT EXISTS {into}")),
    ];
    for one in &l.tables {
        let here = format!("{into}.{}", q(&one.name));
        // Dropped, only the way to it is: the other's table stays.
        out.push(
            act(format!(
                "CREATE TABLE {here} ({}) ENGINE=FEDERATED CONNECTION={}",
                one.columns,
                t(&format!("{}/{}", l.name, one.name))
            ))
            .undo(format!("DROP TABLE {here}")),
        );
    }
    out
}

fn sqlserver(l: &Link) -> Vec<Act> {
    let t = |s: &str| Sqlserver.text(s);
    let name = t(&l.name);
    let to = if l.kind == Oracle {
        format!("@srvproduct = N'Oracle', @provider = N'OraOLEDB.Oracle', @datasrc = {}", t(&service(l)))
    } else {
        format!(
            "@srvproduct = N'', @provider = N'MSOLEDBSQL', @datasrc = {}, @catalog = {}, @provstr = N'Encrypt={}'",
            t(&format!("{},{}", l.host, l.port)),
            t(&l.database),
            if l.tls { "Yes" } else { "No" }
        )
    };
    vec![
        act(format!("EXEC sp_addlinkedserver @server = {name}, {to}"))
            .undo(format!("EXEC sp_dropserver {name}, N'droplogins'")),
        // It is made with everybody let through.
        act(format!("EXEC sp_droplinkedsrvlogin {name}, NULL")),
        Act::hiding(&l.password, |p| {
            format!(
                "DECLARE @me sysname = SUSER_SNAME(); EXEC sp_addlinkedsrvlogin @rmtsrvname = {name}, \
                 @useself = N'False', @locallogin = @me, @rmtuser = {}, @rmtpassword = {}",
                t(&l.user),
                t(p)
            )
        }),
    ]
}

/// A password or a user between double quotes, which cannot be in it.
fn between_quotes(what: &str, s: &str) -> Result<String, String> {
    if s.contains('"') {
        Err(format!("a {what} with \" in it cannot be told to this database"))
    } else {
        Ok(format!("\"{s}\""))
    }
}

fn oracle(l: &Link) -> Result<Vec<Act>, String> {
    between_quotes("password", &l.password)?;
    // Without quotes it is told in capitals, as users mostly are.
    let user = if plain(&l.user) { l.user.clone() } else { between_quotes("user", &l.user)? };
    let to = Oracle.text(&service(l));
    Ok(vec![Act::hiding(&l.password, |p| {
        format!("CREATE DATABASE LINK {} CONNECT TO {user} IDENTIFIED BY \"{p}\" USING {to}", l.name)
    })])
}

fn db2(l: &Link) -> Result<Vec<Act>, String> {
    between_quotes("password", &l.password)?;
    let (user, t) = (between_quotes("user", &l.user)?, |s: &str| Db2.text(s));
    let version = if l.version.is_empty() { "11.5" } else { &l.version };
    let mut out = vec![
        Act {
            unless: Some("SELECT WRAPNAME FROM SYSCAT.WRAPPERS WHERE WRAPNAME = 'DRDA'".into()),
            ..act("CREATE WRAPPER DRDA")
        },
        Act::hiding(&l.password, |p| {
            format!(
                "CREATE SERVER {} TYPE DB2/LUW VERSION {} WRAPPER DRDA AUTHORIZATION {user} PASSWORD \"{p}\" \
                 OPTIONS (HOST {}, PORT {}, DBNAME {})",
                l.name,
                t(version),
                t(&l.host),
                t(&l.port.to_string()),
                t(&l.database)
            )
        }),
        Act::hiding(&l.password, |p| {
            format!(
                "CREATE USER MAPPING FOR USER SERVER {} OPTIONS (REMOTE_AUTHID {}, REMOTE_PASSWORD {})",
                l.name,
                t(&l.user),
                t(p)
            )
        }),
    ];
    for one in &l.tables {
        let n = Db2.name(&one.name);
        out.push(act(format!("CREATE NICKNAME {}.{n} FOR {}.{}.{n}", l.into, l.name, Db2.name(&l.schema))));
    }
    Ok(out)
}

fn duckdb(l: &Link) -> Vec<Act> {
    let t = |s: &str| Duckdb.text(s);
    let name = &l.name;
    let ty = if l.kind == Postgres { "postgres" } else { "mysql" };
    let (in_secret, in_address) = match (l.kind, l.tls) {
        (Postgres, true) => (", SSLMODE 'verify-full'", ""),
        (_, true) => ("", "ssl_mode=verify_identity"),
        _ => ("", ""),
    };
    vec![
        act(format!("INSTALL {ty}")),
        act(format!("LOAD {ty}")),
        Act::hiding(&l.password, |p| {
            format!(
                "CREATE SECRET {name} (TYPE {ty}, HOST {}, PORT {}, DATABASE {}, USER {}, PASSWORD {}{in_secret})",
                t(&l.host),
                l.port,
                t(&l.database),
                t(&l.user),
                t(p)
            )
        })
        .undo(format!("DROP SECRET {name}")),
        act(format!(
            "ATTACH '{in_address}' AS {name} (TYPE {ty}, SECRET {name}{})",
            if l.reads_only { ", READ_ONLY" } else { "" }
        )),
    ]
}

fn clickhouse(l: &Link) -> Act {
    let t = |s: &str| Clickhouse.text(s);
    let (engine, schema) = match l.kind {
        Postgres => ("PostgreSQL", format!(", {}", t(&l.schema))),
        _ => ("MySQL", String::new()),
    };
    Act::hiding(&l.password, |p| {
        format!(
            "CREATE DATABASE {} ENGINE = {engine}({}, {}, {}, {}{schema})",
            l.name,
            t(&at(l)),
            t(&l.database),
            t(&l.user),
            t(p)
        )
    })
}

fn trino(l: &Link) -> Result<Act, String> {
    let base = &l.database;
    if base.contains(|c: char| c.is_whitespace() || "/?;&#%'".contains(c)) {
        return Err(format!("“{base}” cannot be told in an address"));
    }
    let (at, tls) = (at(l), l.tls);
    let when = |s: &'static str| if tls { s } else { "" };
    let (connector, url) = match l.kind {
        Postgres => {
            ("postgresql", format!("jdbc:postgresql://{at}/{base}{}", when("?ssl=true&sslmode=verify-full")))
        }
        Mysql => ("mysql", format!("jdbc:mysql://{at}{}", when("?sslMode=VERIFY_IDENTITY"))),
        Mariadb => ("mariadb", format!("jdbc:mariadb://{at}{}", when("?sslMode=verify-full"))),
        Sqlserver => {
            let how = if tls { "encrypt=true;trustServerCertificate=false" } else { "encrypt=false" };
            ("sqlserver", format!("jdbc:sqlserver://{at};databaseName={base};{how}"))
        }
        Oracle => ("oracle", format!("jdbc:oracle:thin:@{}", service(l))),
        // Newer ones compress in a way that Trino's driver cannot read.
        _ => ("clickhouse", format!("jdbc:clickhouse://{at}/?compress=0{}", when("&ssl=true"))),
    };
    let t = |s: &str| Trino.text(s);
    // Its texts may be any bytes, and are given as bytes unless told so.
    let more = if l.kind == Clickhouse { ", \"clickhouse.map-string-as-varchar\" = 'true'" } else { "" };
    Ok(Act::hiding(&l.password, |p| {
        format!(
            "CREATE CATALOG {} USING {connector} WITH (\"connection-url\" = {}, \"connection-user\" = {}, \
             \"connection-password\" = {}{more})",
            l.name,
            t(&url),
            t(&l.user),
            t(p)
        )
    }))
}

/// The tables the other has, for those that make them one by one.
pub fn tables(ask: &mut Ask, engine: Engine, database: &str, schema: &str) -> Result<Tables, Failure> {
    let mut out = Tables::default();
    if engine.mysql() {
        let of = engine.text(database);
        let mut keys: Vec<(String, Vec<String>, bool)> = Vec::new();
        for r in ask(&format!(
            "SELECT TABLE_NAME, COLUMN_NAME, COALESCE(SUB_PART, '') FROM information_schema.STATISTICS \
             WHERE TABLE_SCHEMA = {of} AND INDEX_NAME = 'PRIMARY' ORDER BY TABLE_NAME, SEQ_IN_INDEX"
        ))? {
            if keys.last().is_none_or(|k| k.0 != r[0]) {
                keys.push((r[0].clone(), Vec::new(), true));
            }
            let k = keys.last_mut().expect("just made");
            k.1.push(engine.name(&r[1]));
            // The beginning of a column as a key is not taken by the engine.
            k.2 &= r[2].is_empty();
        }
        for r in ask(&format!(
            "SELECT c.TABLE_NAME, c.COLUMN_NAME, c.COLUMN_TYPE, c.IS_NULLABLE, COALESCE(c.CHARACTER_SET_NAME, '') \
             FROM information_schema.COLUMNS c JOIN information_schema.TABLES t \
               ON t.TABLE_SCHEMA = c.TABLE_SCHEMA AND t.TABLE_NAME = c.TABLE_NAME \
             WHERE c.TABLE_SCHEMA = {of} AND t.TABLE_TYPE IN ('BASE TABLE', 'VIEW') \
             ORDER BY c.TABLE_NAME, c.ORDINAL_POSITION"
        ))? {
            if out.tables.last().is_none_or(|t| t.name != r[0]) {
                out.tables.push(Table { name: r[0].clone(), columns: String::new() });
            }
            let c = &mut out.tables.last_mut().expect("just made").columns;
            if !c.is_empty() {
                c.push_str(", ");
            }
            *c += &format!("{} {}", engine.name(&r[1]), r[2]);
            if !r[4].is_empty() {
                *c += &format!(" CHARACTER SET {}", r[4]);
            }
            *c += if r[3] == "YES" { " NULL" } else { " NOT NULL" };
        }
        for t in &mut out.tables {
            if let Some(k) = keys.iter().find(|k| k.0 == t.name && k.2) {
                t.columns += &format!(", PRIMARY KEY ({})", k.1.join(", "));
            }
        }
    } else if engine == Db2 {
        let of = Db2.text(schema);
        for r in ask(&format!(
            "SELECT TABNAME FROM SYSCAT.TABLES WHERE TABSCHEMA = {of} AND TYPE IN ('T', 'V') ORDER BY TABNAME"
        ))? {
            out.tables.push(Table { name: r[0].clone(), columns: String::new() });
        }
        let release = ask("SELECT SERVICE_LEVEL FROM SYSIBMADM.ENV_INST_INFO")
            .ok()
            .and_then(|r| Some(r.first()?.first()?.clone()))
            .unwrap_or_default();
        out.version = db2_version(&release);
    } else {
        return Err(Failure::new("this database's tables are not asked for"));
    }
    Ok(out)
}

/// `11.5` of `DB2 v11.5.8.0`.
fn db2_version(release: &str) -> String {
    let digits = release.trim_start_matches(|c: char| !c.is_ascii_digit());
    // The 2 of its name.
    let of = release.find(" v").map_or(digits, |i| &release[i + 2..]);
    of.split('.').take(2).collect::<Vec<_>>().join(".").trim().to_string()
}

/// Why the reader cannot make such a link at all, with what helps.
fn ready(ask: &mut Ask, reader: Engine, l: &Link) -> Result<(), String> {
    let other = l.kind;
    match reader {
        Nucleus if !matches!(other, Nucleus | Postgres) || !l.trust.trim().is_empty() => {
            // What tells how a link is secured came with the rest of these.
            let new = ask("SELECT secured FROM nc_catalog.foreign_servers LIMIT 1");
            if new.is_err_and(|e| e.code == "42703") {
                return Err("This needs nucleus 0.5.0 or later: this server is older.".into());
            }
        }
        Postgres => {
            let fdw = wrapper(other);
            let has = ask(&format!("SELECT name FROM pg_available_extensions WHERE name = '{fdw}'"));
            if has.is_ok_and(|r| r.is_empty()) {
                return Err(format!(
                    "The extension {fdw} is not on this PostgreSQL server. Install it on its machine first; \
                     the link can be made then."
                ));
            }
        }
        // Without this MySQL may quietly make empty tables of its own.
        Mysql | Mariadb => {
            let on = ask("SELECT SUPPORT FROM information_schema.ENGINES WHERE ENGINE = 'FEDERATED'")
                .map_err(|e| e.message)?;
            if !on.first().is_some_and(|r| matches!(&*r[0], "YES" | "DEFAULT")) {
                return Err(if reader == Mariadb {
                    "This server's FEDERATED engine is not installed. Its administrator can: \
                     INSTALL SONAME 'ha_federatedx'"
                } else {
                    "This server's FEDERATED engine is off. Put “federated” under [mysqld] in its my.cnf and \
                     start it again."
                }
                .into());
            }
        }
        // Oracle's provider is one of Windows.
        Sqlserver if other == Oracle => {
            let on = ask("SELECT host_platform FROM sys.dm_os_host_info");
            if on.is_ok_and(|r| r.first().is_some_and(|r| r[0].trim() == "Linux")) {
                return Err(
                    "This SQL Server runs on Linux, where it can be linked to SQL Servers only.".into()
                );
            }
        }
        Db2 => {
            let on = ask("SELECT VALUE FROM SYSIBMADM.DBMCFG WHERE NAME = 'federated'");
            if on.is_ok_and(|r| r.first().is_some_and(|r| r[0].eq_ignore_ascii_case("no"))) {
                return Err("Federation is off on this Db2. Its administrator can turn it on: \
                            db2 update dbm cfg using FEDERATED YES, then start it again."
                    .into());
            }
        }
        _ => {}
    }
    Ok(())
}

/// Makes the link; what fails is taken back.
pub fn make(ask: &mut Ask, reader: Engine, l: &Link) -> Result<(), String> {
    let acts = link(reader, l)?;
    ready(ask, reader, l)?;
    apply(ask, reader, &acts)
}

pub fn apply(ask: &mut Ask, engine: Engine, acts: &[Act]) -> Result<(), String> {
    // All or none can be begun again, if somebody changed the catalog meanwhile.
    for _ in 0..3 {
        let mut meanwhile = false;
        let mut noting = |sql: &str| ask(sql).inspect_err(|e| meanwhile |= e.code == "40001");
        let done = once(&mut noting, engine, acts);
        if done.is_ok() || !meanwhile || !engine.together() {
            return done;
        }
    }
    once(ask, engine, acts)
}

fn once(ask: &mut Ask, engine: Engine, acts: &[Act]) -> Result<(), String> {
    let together = engine.together();
    if together {
        ask("BEGIN").map_err(|e| e.message)?;
    }
    let mut undo: Vec<&str> = Vec::new();
    for (i, one) in acts.iter().enumerate() {
        if let Some(had) = &one.unless
            && !ask(had).map_err(|e| e.message)?.is_empty()
        {
            continue;
        }
        let Err(e) = ask(&one.sql) else {
            undo.extend(one.undo.as_deref());
            continue;
        };
        let after = if together {
            let _ = ask("ROLLBACK");
            "Nothing was changed.".to_string()
        } else {
            let left: Vec<_> = undo.iter().rev().filter(|u| ask(u).is_err()).copied().collect();
            match (i, left.is_empty()) {
                (0, _) => "Nothing was changed.".into(),
                (_, true) => "What was made before it was taken back.".into(),
                _ => format!(
                    "What was made before it could not all be taken back; still to do: {}",
                    left.join("; ")
                ),
            }
        };
        return Err(format!("{}\n\nIn: {}\n\n{after}", e.message, one.shown));
    }
    if together { ask("COMMIT").map(drop).map_err(|e| e.message) } else { Ok(()) }
}

/// The link gone, with the tables seen through it; the other server's stay.
/// Asked first is only what there is to drop.
pub fn unlink(ask: &mut Ask, reader: Engine, name: &str) -> Result<Vec<Act>, String> {
    let q = |n: &str| reader.name(n);
    // Names of others' making too, but nothing that would be more than a name.
    let bare = || {
        let ok = name.chars().all(|c| c.is_alphanumeric() || "_.$#".contains(c));
        if ok { Ok(name.to_string()) } else { Err(format!("“{name}” is a name this cannot write")) }
    };
    Ok(match reader {
        Nucleus => vec![
            act(format!("DROP SERVER {} CASCADE", q(name))),
            act(format!("DROP SECRET IF EXISTS {}", q(&secret(name)))),
        ],
        Postgres => vec![act(format!("DROP SERVER {} CASCADE", q(name)))],
        Mysql | Mariadb => {
            let all = ask(
                "SELECT TABLE_SCHEMA, TABLE_NAME FROM information_schema.TABLES WHERE ENGINE = 'FEDERATED'",
            )
            .map_err(|e| e.message)?;
            let through = format!("CONNECTION={}", reader.text(&format!("{name}/")));
            let through = through.trim_end_matches('\'');
            let mut out = Vec::new();
            for t in all {
                let one = format!("{}.{}", q(&t[0]), q(&t[1]));
                let made = ask(&format!("SHOW CREATE TABLE {one}")).map_err(|e| e.message)?;
                if made.first().is_some_and(|r| r.get(1).is_some_and(|m| m.contains(through))) {
                    out.push(act(format!("DROP TABLE {one}")));
                }
            }
            out.push(act(format!("DROP SERVER {}", q(name))));
            out
        }
        Sqlserver => vec![act(format!("EXEC sp_dropserver {}, N'droplogins'", reader.text(name)))],
        Oracle => vec![act(format!("DROP DATABASE LINK {}", bare()?))],
        Db2 => vec![act(format!("DROP SERVER {}", bare()?))],
        Duckdb => vec![act(format!("DETACH {}", q(name))), act(format!("DROP SECRET IF EXISTS {}", q(name)))],
        Clickhouse => {
            // Dropped, a database of its own would take its rows with it.
            let engine =
                ask(&format!("SELECT engine FROM system.databases WHERE name = {}", reader.text(name)))
                    .map_err(|e| e.message)?;
            if !engine.first().is_some_and(|r| matches!(&*r[0], "PostgreSQL" | "MySQL")) {
                return Err(format!("“{name}” is no link but a database of its own: it is not dropped here"));
            }
            vec![act(format!("DROP DATABASE {}", q(name)))]
        }
        Trino => vec![act(format!("DROP CATALOG {}", q(name)))],
    })
}

/// Why a link just made does not work.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Unreached {
    /// `refused`, `name`, `network`, `tls`, `protocol`, `login`; empty: it is
    /// not told.
    pub at: String,
    pub message: String,
}

/// Whether the reader itself reaches the other through the link just made.
pub fn reached(ask: &mut Ask, reader: Engine, l: &Link) -> Result<(), Unreached> {
    let q = |n: &str| reader.name(n);
    let got = match reader {
        Nucleus => {
            // From 0.5.0 it says where it failed.
            let tried = format!(
                "SELECT reached, failed_at, message, hint FROM nc_try_server({})",
                reader.text(&l.name)
            );
            if let Ok(r) = ask(&tried) {
                return match r.first() {
                    Some(r) if r[0].starts_with('f') => Err(Unreached {
                        at: r[1].clone(),
                        message: format!("{}\n{}", r[2], r[3]).trim().into(),
                    }),
                    _ => Ok(()),
                };
            }
            if l.way != Way::Attach {
                return Ok(());
            }
            // A table nobody has: only the other can say that it is not there.
            match ask(&format!("SELECT 1 FROM {}.\"nucleus workbench asks\" LIMIT 1", q(&l.into))) {
                Err(e) if e.code == "42P01" => return Ok(()),
                other => other,
            }
        }
        Mysql | Mariadb => match l.tables.first() {
            Some(t) => ask(&format!("SELECT 1 FROM {}.{} LIMIT 1", q(&l.into), q(&t.name))),
            None => return Ok(()),
        },
        Sqlserver => ask(&format!("EXEC sp_testlinkedserver {}", reader.text(&l.name))),
        Oracle => ask(&format!("SELECT 1 FROM DUAL@{}", l.name)),
        Clickhouse => ask(&format!("SHOW TABLES FROM {} LIMIT 1", l.name)),
        Trino => ask(&format!("SHOW SCHEMAS FROM {}", l.name)),
        // They were there to make the tables.
        Postgres | Db2 | Duckdb => return Ok(()),
    };
    got.map(drop).map_err(|e| Unreached { at: String::new(), message: e.message })
}

/// The same of a link that is there, by its name; none: this one's kind has
/// nothing to try it with.
pub fn tried(ask: &mut Ask, reader: Engine, name: &str) -> Option<Result<(), Unreached>> {
    let sql = match reader {
        Nucleus => {
            format!("SELECT reached, failed_at, message, hint FROM nc_try_server({})", reader.text(name))
        }
        Sqlserver => format!("EXEC sp_testlinkedserver {}", reader.text(name)),
        // A name that is more than one is not put into a statement.
        Oracle if name.chars().all(|c| c.is_alphanumeric() || "_.$#".contains(c)) => {
            format!("SELECT 1 FROM DUAL@{name}")
        }
        Clickhouse => format!("SHOW TABLES FROM {} LIMIT 1", reader.name(name)),
        Trino => format!("SHOW SCHEMAS FROM {}", reader.name(name)),
        _ => return None,
    };
    Some(match ask(&sql) {
        Ok(r) => match r.first() {
            Some(r) if reader == Nucleus && r[0].starts_with('f') => {
                Err(Unreached { at: r[1].clone(), message: format!("{}\n{}", r[2], r[3]).trim().into() })
            }
            _ => Ok(()),
        },
        Err(e) if e.code == "42883" => return None,
        Err(e) => Err(Unreached { at: String::new(), message: e.message }),
    })
}

/// Another server the one asked has a link to.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Reads {
    pub name: String,
    pub wrapper: String,
    /// None: what the other is, is not told.
    pub kind: Option<Engine>,
    /// Empty: it is not told, or this login may not see it.
    pub host: String,
    pub port: Option<u16>,
    pub database: String,
    /// Where its tables are seen as they are there.
    pub attached: Vec<String>,
    /// Those can be written too, where that is said of them (nucleus's).
    pub writable: bool,
    /// In nucleus's words; empty: it is not told.
    pub secured: String,
}

/// `host:port`, `[host]:port`, `host,port`.
fn host_port(s: &str) -> (String, Option<u16>) {
    let (h, p) = match s.rsplit_once([':', ',']) {
        Some((h, p)) if h.starts_with('[') || !h.contains(':') => (h, p.trim().parse().ok()),
        _ => (s, None),
    };
    (h.trim_matches(['[', ']']).trim().into(), p)
}

/// Where a database link or an address of Oracle's leads: `//host:port/x` or
/// `(DESCRIPTION=…(HOST=…)…)`.
pub(crate) fn oracle_at(s: &str) -> (String, Option<u16>, String) {
    if s.contains('(') {
        let low = s.to_lowercase().replace(' ', "");
        let of = |k: &str| {
            let from = low.find(&format!("({k}="))? + k.len() + 2;
            Some(low[from..].split(')').next()?.to_string())
        };
        let base = of("service_name").or_else(|| of("sid")).unwrap_or_default();
        return (of("host").unwrap_or_default(), of("port").and_then(|p| p.parse().ok()), base);
    }
    let s = s.split_once("//").map_or(s, |(_, s)| s);
    let (at, base) = s.split_once('/').unwrap_or((s, ""));
    let (host, port) = host_port(at);
    // A name of tnsnames.ora's alone says nothing of where it is.
    if base.is_empty() && port.is_none() {
        (String::new(), None, String::new())
    } else {
        (host, port, base.into())
    }
}

/// The texts between quotes of `PostgreSQL('host:5432', 'db', …)`.
fn between(s: &str) -> Vec<String> {
    let (mut out, mut one, mut chars) = (Vec::new(), None::<String>, s.chars().peekable());
    while let Some(c) = chars.next() {
        match (&mut one, c) {
            (Some(t), '\\') => t.extend(chars.next()),
            (Some(t), '\'') if chars.peek() == Some(&'\'') => t.extend(chars.next()),
            (Some(_), '\'') => out.extend(one.take()),
            (Some(t), c) => t.push(c),
            (None, '\'') => one = Some(String::new()),
            _ => {}
        }
    }
    out
}

/// The links the server tells of; for nucleus and PostgreSQL see `network`.
pub fn seen(ask: &mut Ask, engine: Engine) -> Vec<Reads> {
    let mut rows = |sql: &str| ask(sql).unwrap_or_default();
    match engine {
        Mysql | Mariadb => rows("SELECT Server_name, Host, Port, Db FROM mysql.servers ORDER BY 1")
            .into_iter()
            .map(|r| Reads {
                name: r[0].clone(),
                wrapper: "federated".into(),
                kind: Some(engine),
                host: r[1].clone(),
                port: r[2].parse().ok().filter(|p| *p != 0),
                database: r[3].clone(),
                ..Reads::default()
            })
            .collect(),
        Sqlserver => rows(
            "SELECT name, provider, COALESCE(data_source, ''), COALESCE(catalog, '') \
             FROM sys.servers WHERE is_linked = 1 ORDER BY 1",
        )
        .into_iter()
        .map(|r| {
            let of = r[1].to_lowercase();
            let (kind, (host, port, database)) = if of.contains("ora") {
                (Some(Oracle), oracle_at(&r[2]))
            } else if of.contains("sql") {
                let (h, p) = host_port(&r[2]);
                // `host\instance`
                (Some(Sqlserver), (h.split('\\').next().unwrap_or_default().into(), p, r[3].clone()))
            } else {
                (None, Default::default())
            };
            Reads {
                name: r[0].clone(),
                wrapper: r[1].clone(),
                kind,
                host,
                port,
                database,
                ..Reads::default()
            }
        })
        .collect(),
        Oracle => rows("SELECT DB_LINK, HOST FROM USER_DB_LINKS ORDER BY 1")
            .into_iter()
            .map(|r| {
                let (host, port, database) = oracle_at(&r[1]);
                Reads {
                    name: r[0].clone(),
                    wrapper: "link".into(),
                    kind: Some(Oracle),
                    host,
                    port,
                    database,
                    ..Reads::default()
                }
            })
            .collect(),
        Db2 => {
            let mut out: Vec<Reads> = Vec::new();
            for r in rows("SELECT SERVERNAME, OPTION, SETTING FROM SYSCAT.SERVEROPTIONS ORDER BY 1") {
                if out.last().is_none_or(|o| o.name != r[0]) {
                    out.push(Reads {
                        name: r[0].clone(),
                        wrapper: "drda".into(),
                        kind: Some(Db2),
                        ..Reads::default()
                    });
                }
                let o = out.last_mut().expect("just made");
                match &*r[1].trim().to_uppercase() {
                    "HOST" => o.host = r[2].clone(),
                    "PORT" => o.port = r[2].trim().parse().ok(),
                    "DBNAME" => o.database = r[2].clone(),
                    _ => {}
                }
            }
            out
        }
        Clickhouse => rows(
            "SELECT name, engine, engine_full FROM system.databases \
             WHERE engine IN ('PostgreSQL', 'MySQL') ORDER BY name",
        )
        .into_iter()
        .map(|r| {
            let told = between(&r[2]);
            let (host, port) = host_port(told.first().map_or("", |s| s));
            Reads {
                name: r[0].clone(),
                kind: Some(if r[1] == "MySQL" { Mysql } else { Postgres }),
                wrapper: r[1].clone(),
                host,
                port,
                database: told.get(1).cloned().unwrap_or_default(),
                attached: vec![r[0].clone()],
                ..Reads::default()
            }
        })
        .collect(),
        // Which connector it is, is all that is told; where it leads is not.
        Trino => rows("SELECT catalog_name, connector_name FROM system.metadata.catalogs ORDER BY 1")
            .into_iter()
            .filter_map(|r| {
                let kind = match &*r[1] {
                    "postgresql" => Postgres,
                    "mysql" => Mysql,
                    "mariadb" => Mariadb,
                    "sqlserver" => Sqlserver,
                    "oracle" => Oracle,
                    "clickhouse" => Clickhouse,
                    _ => return None,
                };
                let (name, wrapper) = (r[0].clone(), r[1].clone());
                Some(Reads {
                    attached: vec![name.clone()],
                    name,
                    wrapper,
                    kind: Some(kind),
                    ..Reads::default()
                })
            })
            .collect(),
        Duckdb => {
            let secrets = rows("SELECT name, secret_string FROM duckdb_secrets()");
            rows("SELECT database_name, type FROM duckdb_databases() WHERE type IN ('postgres', 'mysql') ORDER BY 1")
                .into_iter()
                .map(|r| {
                    let told = secrets.iter().find(|s| s[0] == r[0]).map_or("", |s| &s[1]);
                    let of = |k: &str| {
                        told.split(';').find_map(|p| p.split_once('=').filter(|(n, _)| *n == k)).map_or("", |p| p.1)
                    };
                    let base = if of("database").is_empty() { of("dbname") } else { of("database") };
                    Reads {
                        name: r[0].clone(),
                        wrapper: r[1].clone(),
                        kind: Some(if r[1] == "mysql" { Mysql } else { Postgres }),
                        host: of("host").into(),
                        port: of("port").parse().ok(),
                        database: base.into(),
                        attached: vec![r[0].clone()],
                        ..Reads::default()
                    }
                })
                .collect()
        }
        Nucleus | Postgres => Vec::new(),
    }
}

/// The databases of those not looked after elsewhere, and whether each is
/// the one in use.
pub fn databases(ask: &mut Ask, engine: Engine) -> Option<Vec<(String, bool)>> {
    let sql = match engine {
        Sqlserver => {
            "SELECT name, CASE WHEN name = DB_NAME() THEN 'y' ELSE '' END FROM sys.databases \
             WHERE database_id > 4 OR name = DB_NAME() ORDER BY 1"
        }
        // The links are databases as well; they are drawn as links.
        Clickhouse => {
            "SELECT name, if(name = currentDatabase(), 'y', '') FROM system.databases \
             WHERE lower(name) NOT IN ('system', 'information_schema') \
               AND engine NOT IN ('PostgreSQL', 'MySQL') ORDER BY name"
        }
        _ => return None,
    };
    Some(ask(sql).ok()?.into_iter().map(|r| (r[0].clone(), r[1] == "y")).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a_link(kind: Engine, way: Way) -> Link {
        Link {
            name: "sales".into(),
            kind,
            host: "db".into(),
            port: 1234,
            database: "shop".into(),
            user: "reader".into(),
            password: "s3cret".into(),
            tls: false,
            trust: String::new(),
            way,
            schema: "public".into(),
            into: "far".into(),
            reads_only: true,
            tables: vec![Table { name: "a".into(), columns: "`id` int".into() }],
            version: String::new(),
        }
    }

    const ALL: [Engine; 10] =
        [Nucleus, Postgres, Mysql, Mariadb, Sqlserver, Oracle, Db2, Duckdb, Clickhouse, Trino];

    #[test]
    fn a_password_is_never_shown() {
        let mut pairs = 0;
        for reader in ALL {
            for other in ALL {
                let Some(about) = about(reader, other) else { continue };
                for way in about.ways {
                    for tls in [false, about.tls] {
                        let acts = link(reader, &Link { tls, ..a_link(other, *way) }).unwrap();
                        assert!(acts.iter().any(|s| s.sql.contains("s3cret")), "{reader:?} {other:?}");
                        assert!(acts.iter().all(|s| !s.shown.contains("s3cret")), "{reader:?} {other:?}");
                        assert!(acts.iter().any(|s| s.shown.contains("•••")), "{reader:?} {other:?}");
                    }
                }
                pairs += 1;
            }
        }
        assert_eq!(pairs, 34);
        assert!(link(Mysql, &a_link(Oracle, Way::Import)).is_err());
        assert!(link(Clickhouse, &Link { tls: true, ..a_link(Postgres, Way::Attach) }).is_err());
    }

    #[test]
    fn what_would_be_more_than_a_name_is_refused() {
        for name in ["a b", "a;b", "9a", "a/b", "é", ""] {
            assert!(
                link(Trino, &Link { name: name.into(), ..a_link(Postgres, Way::Attach) }).is_err(),
                "{name}"
            );
        }
        assert!(link(Oracle, &Link { password: "a\"b".into(), ..a_link(Oracle, Way::Attach) }).is_err());
        assert!(link(Trino, &Link { database: "x?y=1".into(), ..a_link(Postgres, Way::Attach) }).is_err());
        assert!(link(Trino, &Link { host: "x/y".into(), ..a_link(Postgres, Way::Attach) }).is_err());
    }

    #[test]
    fn a_certificate_to_trust() {
        let hash = "a1".repeat(32);
        let with = |trust: &str| {
            let l = Link { tls: true, trust: trust.into(), ..a_link(Mysql, Way::Import) };
            link(Nucleus, &l).map(|a| a[0].sql.clone())
        };
        assert!(with("").unwrap().ends_with("dbname 'shop', tls 'verify')"));
        let pinned = format!("tls_pin '{}')", hash.to_uppercase());
        assert!(with(&hash).unwrap().ends_with(&pinned));
        let told: Vec<String> = (0..32).map(|_| "A1".to_string()).collect();
        assert!(with(&format!("sha256 Fingerprint={}", told.join(":"))).unwrap().ends_with(&pinned));
        let pem = "-----BEGIN CERTIFICATE-----\nMII=\n-----END CERTIFICATE-----";
        assert!(with(pem).unwrap().contains("tls_ca '-----BEGIN"));
        assert!(with("a1b2").is_err());
        // What is a database there is a schema here.
        let l = Link { schema: String::new(), ..a_link(Mysql, Way::Import) };
        assert!(
            link(Nucleus, &l).unwrap().last().unwrap().sql.starts_with("IMPORT FOREIGN SCHEMA \"shop\" ")
        );
    }

    /// As a nucleus of 0.5.0 takes it, unless writing is asked for.
    #[test]
    fn attached_to_be_written() {
        let last = |l: &Link| link(Nucleus, l).unwrap().pop().unwrap().sql;
        let read = a_link(Mysql, Way::Attach);
        assert!(!last(&read).contains("writable"));
        assert!(last(&Link { reads_only: false, ..read }).ends_with(", writable 'true')"));
        // Another nucleus takes no writes, and an import has no such option.
        for l in [a_link(Nucleus, Way::Attach), a_link(Mysql, Way::Import)] {
            assert!(!last(&Link { reads_only: false, ..l }).contains("writable"));
        }
    }

    #[test]
    fn through_the_bridge() {
        let l = Link { database: "erp".into(), port: 20050, ..a_link(Oracle, Way::Attach) };
        let sql = link(Nucleus, &l).unwrap();
        assert!(sql[0].sql.contains("WRAPPER odbc OPTIONS (host"), "{}", sql[0].sql);
        assert!(sql[0].sql.ends_with("dbname 'erp', tls 'off')"), "{}", sql[0].sql);
        assert!(sql.last().unwrap().sql.contains("OPTIONS (schema 'public')"));
        assert!(link(Nucleus, &Link { password: "a;b".into(), ..l }).is_err());
    }

    #[test]
    fn what_fails_is_taken_back() {
        let mut ran = Vec::new();
        let acts = link(Sqlserver, &a_link(Sqlserver, Way::Attach)).unwrap();
        let why = apply(
            &mut |sql: &str| {
                ran.push(sql.to_string());
                if sql.starts_with("DECLARE") { Err(Failure::new("no")) } else { Ok(Vec::new()) }
            },
            Sqlserver,
            &acts,
        )
        .unwrap_err();
        assert!(why.contains("taken back") && !why.contains("s3cret"), "{why}");
        assert_eq!(ran.last().unwrap(), "EXEC sp_dropserver N'sales', N'droplogins'");
        // One of that name that was there before is not touched.
        let mut ran = 0;
        let mut fails = |_: &str| {
            ran += 1;
            Err(Failure::new("there is one"))
        };
        assert!(apply(&mut fails, Sqlserver, &acts).unwrap_err().contains("Nothing was changed"));
        assert_eq!(ran, 1);
    }

    #[test]
    fn a_database_of_its_own_is_not_dropped_as_a_link() {
        let mut own = |_: &str| Ok(vec![vec!["Atomic".to_string()]]);
        assert!(unlink(&mut own, Clickhouse, "sales").is_err());
        let mut far = |_: &str| Ok(vec![vec!["MySQL".to_string()]]);
        assert_eq!(unlink(&mut far, Clickhouse, "sales").unwrap().len(), 1);
    }

    #[test]
    fn where_links_lead() {
        assert_eq!(host_port("db:5432"), ("db".into(), Some(5432)));
        assert_eq!(host_port("[::1]:5432"), ("::1".into(), Some(5432)));
        assert_eq!(host_port("db,1433"), ("db".into(), Some(1433)));
        assert_eq!(oracle_at("tcps://db:1521/shop"), ("db".into(), Some(1521), "shop".into()));
        assert_eq!(oracle_at("tnsname"), (String::new(), None, String::new()));
        let long =
            "(DESCRIPTION=(ADDRESS=(PROTOCOL=TCP)(HOST=db)(PORT=1521))(CONNECT_DATA=(SERVICE_NAME=shop)))";
        assert_eq!(oracle_at(long), ("db".into(), Some(1521), "shop".into()));
        assert_eq!(between("MySQL('h:1', 'it\\'s', 'u')"), ["h:1", "it's", "u"]);
        assert_eq!(db2_version("DB2 v11.5.8.0"), "11.5");
    }
}
