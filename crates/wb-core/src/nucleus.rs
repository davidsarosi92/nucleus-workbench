// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! nucleus: a server over its own protocol, or the engine in this process.

use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::net::{IpAddr, Shutdown, TcpStream, ToSocketAddrs};
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::Duration;

use arrow_array::*;
use arrow_buffer::{BooleanBuffer, Buffer, NullBuffer, OffsetBuffer, ScalarBuffer};
use arrow_schema::{DataType, Field, Schema, TimeUnit};
use nucleus_client::{
    Batch, CancelToken, Client, ColumnData, Config, Error, Secured, Tls, TxnStatus, Type, Value,
};

use crate::driver::*;
use crate::store::ColumnInfo;
use crate::tunnel::Tunnel;

const CONNECT: Duration = Duration::from_secs(10);
/// Rows a batch: a page of the result.
const BATCH: u32 = 16_384;
/// Rows a live query may have.
const LIVE: usize = 100_000;
/// 2000-01-01 as days since 1970-01-01.
const EPOCH_DAYS: i32 = 10_957;
const EPOCH_US: i64 = EPOCH_DAYS as i64 * 86_400_000_000;

const VIEWS: &[View] = &[
    View {
        name: "Slowest statements",
        sql: "SELECT query, calls, errors, mean_ms, max_ms, total_ms, rows_read, rows_returned\n\
              FROM nc_catalog.statements\nORDER BY total_ms DESC",
    },
    View {
        name: "Indexes it would like",
        sql: "SELECT table_name, create_statement, calls, rows_read, rows_read_with_index, example_query\n\
              FROM nc_catalog.index_advice",
    },
    View { name: "Sessions", sql: "SELECT * FROM nc_catalog.sessions" },
    View {
        name: "Schema as SQL",
        sql: "SELECT kind, name, definition\nFROM nc_catalog.definitions\nORDER BY position",
    },
    View {
        name: "Metrics",
        sql: "SELECT name, labels, value, help\nFROM nc_catalog.metrics\nWHERE kind <> 'histogram'",
    },
    View { name: "History kept", sql: "SELECT * FROM nc_catalog.history" },
];

pub struct Nucleus {
    client: Client,
    breaker: Option<Signal>,
    /// What stops the statement running now.
    stop: Arc<Mutex<Option<CancelToken>>>,
    /// The engine, when it runs here (closed after its session).
    _local: Option<Arc<nucleus_embedded::Database>>,
    /// What leads to the server.
    _tunnel: Option<Tunnel>,
    /// The server has more schemas than one: from 0.5.0.
    schemas: bool,
    /// It has views that keep no rows: from 0.5.0.
    views: bool,
    /// It has databases beside its main one: from 0.5.0.
    several: bool,
    /// Functions, procedures and triggers; what runs by the clock.
    routines: bool,
    schedules: bool,
}

fn failure(e: Error) -> Failure {
    match e {
        Error::Server(s) => Failure { code: s.code, message: s.message, hint: s.hint, lost: false },
        Error::Io(e) => Failure::lost(e.to_string()),
        Error::Protocol(m) => Failure::lost(m),
        Error::Value(m) | Error::Insecure(m) => Failure::new(m),
    }
}

fn loopback(host: &str) -> bool {
    host == "localhost" || host.parse::<IpAddr>().is_ok_and(|a| a.is_loopback())
}

/// The socket itself, for its options: on Windows a clone's timeout is
/// not the original's.
struct Tcp(Arc<TcpStream>);

impl Read for Tcp {
    fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
        (&*self.0).read(b)
    }
}

impl Write for Tcp {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        (&*self.0).write(b)
    }
    fn flush(&mut self) -> io::Result<()> {
        (&*self.0).flush()
    }
}

/// A peer gone without a word is noticed though nothing is sent.
fn keep_alive(tcp: &TcpStream) -> io::Result<()> {
    socket2::SockRef::from(tcp).set_tcp_keepalive(
        &socket2::TcpKeepalive::new()
            .with_time(Duration::from_secs(20))
            .with_interval(Duration::from_secs(10)),
    )
}

/// TLS that keeps a hold of the socket below it, to break it by.
#[derive(Debug)]
struct Held {
    tls: nucleus_tls_client::ClientTls,
    /// Whose certificate it must be: with a tunnel not the one dialled.
    name: String,
    /// The session's: a cancellation's own connection comes after it.
    socket: OnceLock<TcpStream>,
}

impl Tls for Held {
    fn connect(&self, tcp: TcpStream, _: &str) -> io::Result<Secured> {
        let host = &self.name;
        keep_alive(&tcp)?;
        if self.socket.get().is_none() {
            let _ = self.socket.set(tcp.try_clone()?);
        }
        self.tls.connect(tcp, host).map_err(|e| io::Error::new(e.kind(), format!("TLS with {host}: {e}")))
    }
}

fn tls(files: &Certificates) -> Result<nucleus_tls_client::ClientTls, Failure> {
    use nucleus_tls_client::ClientTls;
    let bad = |e: io::Error| Failure::lost(e.to_string());
    let tls = match &files.ca {
        Some(ca) => ClientTls::with_ca_file(Path::new(ca)).map_err(bad)?,
        None => ClientTls::new(),
    };
    match (&files.certificate, &files.key) {
        (None, None) => Ok(tls),
        (Some(c), Some(k)) => tls.with_client_certificate_files(Path::new(c), Path::new(k)).map_err(bad),
        _ => Err(Failure::lost("a client certificate needs both its file and its private key's")),
    }
}

/// The engine on a folder. A program being started holds this one's files
/// for about a millisecond, so a folder just let go of can still look in
/// use: it is asked for again before that is believed.
fn open_engine(place: &str, options: &str) -> Result<nucleus_embedded::Database, String> {
    let mut tries = 0;
    loop {
        match nucleus_embedded::Database::open(place, options) {
            Err(e) if tries < 10 && e.contains("in use by another process") => {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            other => return other,
        }
    }
}

impl Nucleus {
    /// `tunnel`: leads to `host` and `port`.
    #[allow(clippy::too_many_arguments)]
    pub fn connect(
        host: &str,
        port: u16,
        user: &str,
        password: Option<String>,
        database: &str,
        encrypted: Option<bool>,
        files: &Certificates,
        tunnel: Option<Tunnel>,
    ) -> Result<Self, Failure> {
        let near = tunnel.as_ref().map(|t| t.at);
        let any = files.ca.is_some() || files.certificate.is_some() || files.key.is_some();
        let config = Config {
            host: near.map_or_else(|| host.into(), |a| a.ip().to_string()),
            port: near.map_or(port, |a| a.port()),
            user: user.into(),
            password,
            database: database.into(),
            client_name: "nucleus workbench".into(),
            connect_timeout: CONNECT,
            // The login must end; a statement may take as long as it takes.
            hello_timeout: Some(CONNECT),
            ..Config::default()
        };
        if any || encrypted.unwrap_or(!loopback(host)) {
            let held = Arc::new(Held { tls: tls(files)?, name: host.into(), socket: OnceLock::new() });
            // By the client itself: it binds the login to the TLS session.
            let client = Client::connect(Config { tls: Some(held.clone()), ..config }).map_err(failure)?;
            let breaker: Signal = Arc::new(move || {
                if let Some(s) = held.socket.get() {
                    let _ = s.shutdown(Shutdown::Both);
                }
            });
            return Ok(Self {
                client,
                breaker: Some(breaker),
                stop: Arc::default(),
                _local: None,
                _tunnel: tunnel,
                schemas: false,
                views: false,
                several: false,
                routines: false,
                schedules: false,
            }
            .looked_at());
        }
        let mut last = Failure::lost(format!("{host}: no address"));
        let addresses: Vec<_> = match near {
            Some(a) => vec![a],
            None => {
                (host, port).to_socket_addrs().map_err(|e| Failure::lost(format!("{host}: {e}")))?.collect()
            }
        };
        for a in addresses {
            let tcp = match TcpStream::connect_timeout(&a, CONNECT) {
                Ok(t) => Arc::new(t),
                Err(e) => {
                    last = Failure::lost(format!("{a}: {e}"));
                    continue;
                }
            };
            tcp.set_nodelay(true)?;
            keep_alive(&tcp)?;
            tcp.set_read_timeout(Some(CONNECT))?;
            // The first is this connection; the others are cancellations'.
            let first = Mutex::new(Some(Arc::clone(&tcp)));
            let dial = move || -> io::Result<Box<dyn nucleus_client::Stream>> {
                if let Some(t) = first.lock().unwrap_or_else(|e| e.into_inner()).take() {
                    return Ok(Box::new(Tcp(t)));
                }
                let t = TcpStream::connect_timeout(&a, CONNECT)?;
                t.set_read_timeout(Some(CONNECT))?;
                Ok(Box::new(t))
            };
            let client = Client::over_dialed(dial, config).map_err(failure)?;
            tcp.set_read_timeout(None)?;
            return Ok(Self {
                client,
                breaker: Some(Arc::new(move || _ = tcp.shutdown(Shutdown::Both))),
                stop: Arc::default(),
                _local: None,
                _tunnel: tunnel,
                schemas: false,
                views: false,
                several: false,
                routines: false,
                schedules: false,
            }
            .looked_at());
        }
        Err(last)
    }

    /// A folder, or `:memory:` and a name: one database for all who open it
    /// while any has it open.
    pub fn shared(path: &str, options: &str, branch: Option<&str>) -> Result<Self, Failure> {
        type Open = Mutex<HashMap<String, Weak<nucleus_embedded::Database>>>;
        static OPEN: OnceLock<Open> = OnceLock::new();
        if path == nucleus_embedded::MEMORY {
            return Self::local(path, options).and_then(|s| match branch {
                Some(b) => Self::session(s._local.clone().expect("local"), b),
                None => Ok(s),
            });
        }
        let db = {
            let mut open = OPEN.get_or_init(Mutex::default).lock().unwrap_or_else(|e| e.into_inner());
            open.retain(|_, d| d.strong_count() > 0);
            match open.get(path).and_then(Weak::upgrade) {
                Some(d) => d,
                None => {
                    let memory = path.starts_with(nucleus_embedded::MEMORY);
                    let place = if memory { nucleus_embedded::MEMORY } else { path };
                    let d = open_engine(place, options);
                    let d = Arc::new(d.map_err(Failure::new)?);
                    open.insert(path.into(), Arc::downgrade(&d));
                    d
                }
            }
        };
        Self::session(db, branch.unwrap_or("nucleus"))
    }

    fn session(db: Arc<nucleus_embedded::Database>, database: &str) -> Result<Self, Failure> {
        let config = Config {
            client_name: "nucleus workbench".into(),
            database: database.into(),
            ..Config::default()
        };
        // Weakly: the engine closes with its sessions.
        let engine = Arc::downgrade(&db);
        let dial = move || -> io::Result<Box<dyn nucleus_client::Stream>> {
            let db = engine.upgrade().ok_or_else(|| io::Error::other("the database is closed"))?;
            Ok(Box::new(db.connect().map_err(io::Error::other)?))
        };
        let client = Client::over_dialed(dial, config).map_err(failure)?;
        let s = Self {
            client,
            breaker: None,
            stop: Arc::default(),
            _local: Some(db),
            _tunnel: None,
            schemas: false,
            views: false,
            several: false,
            routines: false,
            schedules: false,
        };
        Ok(s.looked_at())
    }

    pub fn local(path: &str, options: &str) -> Result<Self, Failure> {
        let db = open_engine(path, options).map_err(Failure::new)?;
        Self::session(Arc::new(db), "nucleus")
    }

    /// What this server can that an older one cannot. Asked before anything
    /// else is run: no transaction is open that it could break.
    fn looked_at(mut self) -> Self {
        self.schemas = self.client.rows("SELECT owner FROM nc_catalog.schemas LIMIT 1", &[]).is_ok();
        self.views = self.client.rows("SELECT updatable FROM nc_catalog.views LIMIT 1", &[]).is_ok();
        self.routines = self.client.rows("SELECT reach FROM nc_catalog.routines LIMIT 1", &[]).is_ok();
        self.schedules = self.client.rows("SELECT branch FROM nc_catalog.schedules LIMIT 1", &[]).is_ok();
        // One that runs here has but its own.
        self.several = self._local.is_none()
            && self.client.rows("SELECT name FROM nc_catalog.databases LIMIT 1", &[]).is_ok();
        self
    }

    pub fn client(&mut self) -> &mut Client {
        &mut self.client
    }

    /// Lets the next statement be stopped, until what it returns is dropped.
    fn stoppable(&self) -> Stoppable {
        *self.stop.lock().unwrap_or_else(|e| e.into_inner()) = self.client.cancel_token();
        Stoppable(Arc::clone(&self.stop))
    }
}

struct Stoppable(Arc<Mutex<Option<CancelToken>>>);

impl Drop for Stoppable {
    fn drop(&mut self) {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
}

impl Session for Nucleus {
    fn run(&mut self, sql: &str, sink: &mut dyn Sink) -> Result<Done, Failure> {
        let _stoppable = self.stoppable();
        let mut batches = self.client.batches(sql, &[], BATCH).map_err(failure)?;
        let types: Vec<Type> = batches.columns().iter().map(|c| c.ty.clone()).collect();
        let schema = Arc::new(Schema::new(
            batches
                .columns()
                .iter()
                .map(|c| Field::new(&c.name, arrow_type(&c.ty), true))
                .collect::<Vec<_>>(),
        ));
        if !types.is_empty() {
            let info = batches.columns().iter().map(|c| ColumnInfo {
                name: c.name.clone(),
                type_name: type_name(&c.ty),
                numeric: matches!(
                    c.ty,
                    Type::SmallInt | Type::Integer | Type::Int | Type::Real | Type::Float | Type::Numeric
                ),
            });
            sink.columns(schema.clone(), info.collect())?;
        }
        let mut rows = 0;
        while let Some(b) = batches.next() {
            let b = b.map_err(failure)?;
            rows += b.rows() as u64;
            // `SELECT FROM t`: rows of no columns are only counted.
            if types.is_empty() {
                continue;
            }
            if sink.batch(arrow_batch(&schema, &types, &b)?)? == Flow::Stop {
                let (command, _) = batches.close().map_err(failure)?;
                return Ok(Done { command, count: rows });
            }
        }
        let (command, count) = batches.command().unwrap_or(("", rows));
        Ok(Done { command: command.into(), count })
    }

    fn said(&mut self) -> Vec<String> {
        self.client.take_notices().into_iter().map(|n| n.says.message).collect()
    }

    fn catalog(&mut self) -> Result<Catalog, Failure> {
        let mut c = Catalog::default();
        if self.schemas {
            let all = self
                .client
                .rows(
                    "SELECT name, name = current_schema() FROM nc_catalog.schemas \
                     WHERE name NOT IN ('nc_catalog', 'pg_catalog', 'information_schema') \
                     ORDER BY name <> 'public', name",
                    &[],
                )
                .map_err(failure)?;
            for r in all {
                if r[1] == Value::Bool(true) {
                    c.schema = r[0].to_string();
                }
                c.schemas.push(r[0].to_string());
            }
        }
        // Before there were any all is in the one that is not named.
        let of = if self.schemas { "schema_name" } else { "''" };
        let to = if self.schemas { "referenced_schema" } else { "''" };
        let here = c.schema.clone();
        let schema = |v: &Value| Some(v.to_string()).filter(|s| *s != here).unwrap_or_default();
        let rows = self
            .client
            .rows(
                &format!(
                    "SELECT table_name, name, type, nullable, in_primary_key, {of} \
                     FROM nc_catalog.columns ORDER BY {of}, table_name, position"
                ),
                &[],
            )
            .map_err(failure)?;
        for r in rows {
            let (schema, name) = (schema(&r[5]), r[0].to_string());
            if c.tables.last().is_none_or(|t| t.name != name || t.schema != schema) {
                c.tables.push(Table { schema, name, ..Table::default() });
            }
            c.tables.last_mut().expect("just made").columns.push(TableColumn {
                name: r[1].to_string(),
                type_name: r[2].to_string(),
                nullable: r[3] == Value::Bool(true),
                primary_key: r[4] == Value::Bool(true),
            });
        }
        if self.views {
            let rows = self
                .client
                .rows(
                    &format!(
                        "SELECT view_name, name, type, {of} FROM nc_catalog.view_columns \
                         ORDER BY {of}, view_name, position"
                    ),
                    &[],
                )
                .map_err(failure)?;
            for r in rows {
                let (schema, name) = (schema(&r[3]), r[0].to_string());
                if c.tables.last().is_none_or(|t| t.name != name || t.schema != schema) {
                    c.tables.push(Table { schema, name, kind: TableKind::View, ..Table::default() });
                }
                c.tables.last_mut().expect("just made").columns.push(TableColumn {
                    name: r[1].to_string(),
                    type_name: r[2].to_string(),
                    nullable: true,
                    primary_key: false,
                });
            }
        }
        // Materialized views have their columns among the tables'.
        for r in self
            .client
            .rows(
                &format!(
                    "SELECT name, kind, {of} FROM nc_catalog.definitions WHERE kind IN ('view', 'materialized view')"
                ),
                &[],
            )
            .unwrap_or_default()
        {
            let (name, kept) = (r[0].to_string(), r[1].to_string() != "view");
            let schema = schema(&r[2]);
            if let Some(t) = c.tables.iter_mut().find(|t| t.name == name && t.schema == schema) {
                t.kind = if kept { TableKind::Materialized } else { TableKind::View };
            }
        }
        let texts = |v: &Value| match v {
            Value::Array(a) => a.iter().map(ToString::to_string).collect(),
            v => v.to_string().split(',').map(|s| s.trim().to_string()).collect(),
        };
        for r in self
            .client
            .rows(
                &format!(
                    "SELECT table_name, columns, referenced_table, referenced_columns, {of}, {to} \
                     FROM nc_catalog.foreign_keys"
                ),
                &[],
            )
            .map_err(failure)?
        {
            c.foreign_keys.push(ForeignKey {
                table: r[0].to_string(),
                columns: texts(&r[1]),
                references: r[2].to_string(),
                referenced_columns: texts(&r[3]),
                schema: schema(&r[4]),
                references_schema: schema(&r[5]),
            });
        }
        // A server before branches is no failure.
        for r in self
            .client
            .rows("SELECT name, current FROM nc_catalog.branches ORDER BY name <> 'main', name", &[])
            .unwrap_or_default()
        {
            if r[1] == Value::Bool(true) {
                c.branch = r[0].to_string();
            }
            c.branches.push(r[0].to_string());
        }
        Ok(c)
    }

    /// What stands in `public` is still found by its name alone, as before.
    fn choose_schema(&mut self, schema: &str) -> Result<(), Failure> {
        if !self.schemas {
            return Err(Failure::new(
                "this server has no schemas to choose from: nucleus has them from 0.5.0",
            ));
        }
        let name = self.caps().syntax.quoted(schema);
        let path = if schema == "public" { name } else { format!("{name}, public") };
        self.client.rows(&format!("SET search_path = {path}"), &[]).map_err(failure).map(|_| ())
    }

    fn live(&mut self, sql: &str, tell: &mut dyn FnMut(Option<Changed>) -> Flow) -> Result<Done, Failure> {
        let stoppable = self.stoppable();
        let mut s = self.client.subscribe(sql.trim().trim_end_matches(';'), &[]).map_err(failure)?;
        drop(stoppable); // from here `tell` ends it
        let numeric = |t: &Type| {
            matches!(t, Type::SmallInt | Type::Integer | Type::Int | Type::Real | Type::Float | Type::Numeric)
        };
        let columns: Vec<ColumnInfo> = s
            .columns()
            .iter()
            .map(|c| ColumnInfo {
                name: c.name.clone(),
                type_name: type_name(&c.ty),
                numeric: numeric(&c.ty),
            })
            .collect();
        let schema = Arc::new(Schema::new(
            columns.iter().map(|c| Field::new(&c.name, DataType::Utf8, true)).collect::<Vec<_>>(),
        ));
        let (mut came, mut went) = (s.rows().len() as u64, 0);
        let mut changed = true;
        let end = loop {
            if s.rows().len() > LIVE {
                break Err(Failure::new(format!("a live query keeps at most {LIVE} rows: narrow it")));
            }
            let news = changed.then(|| {
                let arrays = (0..columns.len())
                    .map(|c| {
                        Arc::new(StringArray::from_iter(s.rows().iter().map(|r| match &r[c] {
                            Value::Null => None,
                            Value::Bool(b) => Some(b.to_string()),
                            v => Some(v.to_string()),
                        }))) as ArrayRef
                    })
                    .collect();
                let options = RecordBatchOptions::new().with_row_count(Some(s.rows().len()));
                let rows = RecordBatch::try_new_with_options(schema.clone(), arrays, &options);
                Changed { columns: columns.clone(), rows: rows.expect("as the schema"), came, went }
            });
            if tell(news) == Flow::Stop {
                break Ok(());
            }
            match s.changes(&mut self.client, 250) {
                Ok(c) => {
                    changed = !c.is_empty();
                    let sum = |up: bool| {
                        c.iter().filter(|c| (c.diff > 0) == up).map(|c| c.diff.unsigned_abs()).sum()
                    };
                    (came, went) = (sum(true), sum(false));
                }
                Err(e) => return Err(failure(e)), // the server ended it
            }
        };
        let count = s.rows().len() as u64;
        s.close(&mut self.client).map_err(failure)?;
        end.map(|()| Done { command: "LIVE".into(), count })
    }

    fn load(
        &mut self,
        table: &str,
        columns: &str,
        _: &[ColumnInfo],
        page: &RecordBatch,
    ) -> Result<(), Failure> {
        let csv = crate::migrate::csv(page);
        self.client
            .copy_in(&format!("COPY {table} ({columns}) FROM STDIN (FORMAT csv)"), &mut &csv[..])
            .map(|_| ())
            .map_err(failure)
    }

    fn txn(&self) -> Txn {
        match self.client.status() {
            TxnStatus::Idle => Txn::Idle,
            TxnStatus::InBlock => Txn::Open,
            TxnStatus::Failed => Txn::Failed,
        }
    }

    fn caps(&self) -> Caps {
        Caps {
            // A server up to 0.4.7 cannot be told.
            cancel: self.client.cancel_token().is_some(),
            as_of: true,
            live: true,
            branches: true,
            receives: true,
            design: Some(crate::design::Rules {
                plan_schemas: self.schemas,
                create_schema: self.schemas,
                late: self.schemas,
                partial: self.schemas,
                views: if self.views { vec!["view", "materialized"] } else { vec!["materialized"] },
                // Views are the first of them.
                objects: {
                    let all = crate::objects::sorts(crate::design::Kind::Nucleus);
                    let plain = all.iter().position(|s| s.word == "FUNCTION").unwrap_or(all.len());
                    &all[usize::from(!self.views)..if self.routines { all.len() } else { plain }]
                },
                routines: crate::routines::abilities(crate::design::Kind::Nucleus).filter(|_| self.routines),
                schedules: crate::schedules::abilities(crate::design::Kind::Nucleus)
                    .filter(|_| self.schedules),
                ..crate::design::Kind::Nucleus.rules()
            }),
            syntax: Default::default(),
            check: Some("ANALYZE QUERY".into()),
            explain: Some("EXPLAIN".into()),
            measure: Some("EXPLAIN ANALYZE".into()),
            vectors: true,
            models: Some("SELECT name FROM nc_catalog.models ORDER BY name".into()),
            admin: Some(Arc::new({
                let a = crate::design::Kind::Nucleus.admin();
                let a = if self.several { a.several() } else { a };
                if self._local.is_some() { a.local() } else { a }
            })),
            views: VIEWS.to_vec(),
        }
    }

    fn server(&self) -> String {
        self.client.server_version().into()
    }

    fn canceller(&self) -> Option<Aim> {
        self.client.cancel_token()?;
        let stop = Arc::clone(&self.stop);
        Some(Arc::new(move || {
            let token = stop.lock().unwrap_or_else(|e| e.into_inner()).clone()?;
            Some(Box::new(move || _ = token.cancel()))
        }))
    }

    fn breaker(&self) -> Option<Signal> {
        self.breaker.clone()
    }

    fn leave(self: Box<Self>) {
        // What it leads through, and the engine itself, go after it.
        let Self { client, _local, _tunnel, .. } = *self;
        let _ = client.close();
    }
}

fn type_name(t: &Type) -> String {
    match t {
        Type::Unknown => "unknown".into(),
        Type::Bool => "boolean".into(),
        Type::Int => "bigint".into(),
        Type::Float => "double precision".into(),
        Type::Array(e) => format!("{}[]", type_name(e)),
        Type::Enum(n) | Type::Other(n) => n.clone(),
        other => format!("{other:?}").to_lowercase(),
    }
}

fn arrow_type(t: &Type) -> DataType {
    match t {
        Type::Bool => DataType::Boolean,
        Type::SmallInt => DataType::Int16,
        Type::Integer => DataType::Int32,
        Type::Int => DataType::Int64,
        Type::Real => DataType::Float32,
        Type::Float => DataType::Float64,
        Type::Date => DataType::Date32,
        Type::Time => DataType::Time64(TimeUnit::Microsecond),
        Type::Timestamp => DataType::Timestamp(TimeUnit::Microsecond, None),
        Type::TimestampTz => DataType::Timestamp(TimeUnit::Microsecond, Some("UTC".into())),
        Type::Bytea => DataType::Binary,
        Type::Uuid => DataType::FixedSizeBinary(16),
        // numeric's scale is each value's own, which no Arrow decimal holds.
        _ => DataType::Utf8,
    }
}

fn arrow_batch(schema: &Arc<Schema>, types: &[Type], b: &Batch) -> Result<RecordBatch, Failure> {
    let bad = |e: arrow_schema::ArrowError| Failure::lost(format!("a malformed batch: {e}"));
    let rows = b.rows();
    let mut arrays: Vec<ArrayRef> = Vec::with_capacity(types.len());
    for (i, t) in types.iter().enumerate() {
        let c = b.column(i);
        let nulls =
            c.valid.as_ref().map(|v| NullBuffer::new(BooleanBuffer::new(Buffer::from_slice_ref(v), 0, rows)));
        let a: ArrayRef = match (&c.data, t) {
            (ColumnData::Bool(v), _) => Arc::new(BooleanArray::new(BooleanBuffer::from(v.as_slice()), nulls)),
            (ColumnData::I16(v), _) => Arc::new(Int16Array::try_new(v.clone().into(), nulls).map_err(bad)?),
            (ColumnData::I32(v), Type::Date) => {
                let days: ScalarBuffer<i32> =
                    v.iter().map(|&d| if d == i32::MIN { d } else { d.saturating_add(EPOCH_DAYS) }).collect();
                Arc::new(Date32Array::try_new(days, nulls).map_err(bad)?)
            }
            (ColumnData::I32(v), _) => Arc::new(Int32Array::try_new(v.clone().into(), nulls).map_err(bad)?),
            (ColumnData::I64(v), Type::Timestamp | Type::TimestampTz) => {
                let us: ScalarBuffer<i64> =
                    v.iter().map(|&u| if u == i64::MIN { u } else { u.saturating_add(EPOCH_US) }).collect();
                let a = TimestampMicrosecondArray::try_new(us, nulls).map_err(bad)?;
                Arc::new(if *t == Type::TimestampTz { a.with_timezone("UTC") } else { a })
            }
            (ColumnData::I64(v), Type::Time) => {
                Arc::new(Time64MicrosecondArray::try_new(v.clone().into(), nulls).map_err(bad)?)
            }
            (ColumnData::I64(v), _) => Arc::new(Int64Array::try_new(v.clone().into(), nulls).map_err(bad)?),
            (ColumnData::F32(v), _) => Arc::new(Float32Array::try_new(v.clone().into(), nulls).map_err(bad)?),
            (ColumnData::F64(v), _) => Arc::new(Float64Array::try_new(v.clone().into(), nulls).map_err(bad)?),
            (ColumnData::Fixed16(v), Type::Uuid) => Arc::new(
                FixedSizeBinaryArray::try_new(16, Buffer::from_slice_ref(v.as_flattened()), nulls)
                    .map_err(bad)?,
            ),
            (
                ColumnData::Var { offsets, data },
                Type::Text | Type::Char | Type::Enum(_) | Type::Unknown | Type::Json | Type::Bytea,
            ) => {
                if data.len() > i32::MAX as usize {
                    return Err(Failure::lost("a batch over 2 GiB"));
                }
                let offsets: ScalarBuffer<i32> = offsets.iter().map(|&o| o as i32).collect();
                let offsets = OffsetBuffer::new(offsets);
                let data = Buffer::from_slice_ref(data);
                if *t == Type::Bytea {
                    Arc::new(BinaryArray::try_new(offsets, data, nulls).map_err(bad)?)
                } else {
                    Arc::new(StringArray::try_new(offsets, data, nulls).map_err(bad)?)
                }
            }
            _ => {
                let mut s = builder::StringBuilder::with_capacity(rows, rows * 12);
                for r in 0..rows {
                    match b.value(r, i).map_err(failure)? {
                        Value::Null => s.append_null(),
                        v => s.append_value(v.to_string()),
                    }
                }
                Arc::new(s.finish())
            }
        };
        arrays.push(a);
    }
    let options = RecordBatchOptions::new().with_row_count(Some(rows));
    RecordBatch::try_new_with_options(schema.clone(), arrays, &options).map_err(bad)
}
