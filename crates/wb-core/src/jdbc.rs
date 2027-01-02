// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! A vendor's JDBC driver, run in a Java process of its own
//! (`java/wb/Host.java`): its crash is a lost connection, no more.

use std::collections::HashMap;
use std::io::{self, BufReader, Read, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use arrow_array::*;
use arrow_buffer::{BooleanBuffer, Buffer, NullBuffer, OffsetBuffer, ScalarBuffer};
use arrow_schema::{ArrowError, DataType, Field, Schema};
use serde::{Deserialize, Serialize};

use crate::driver::*;
use crate::library::Library;
use crate::sql::Syntax;
use crate::store::{ColumnInfo, lock};
use crate::tunnel::{self, Ssh, Tunnel};

/// What JDBC leaves to each database, by the address's start.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct Profile {
    pub url: String,
    pub name: String,
    pub example: String,
    /// Rows are streamed only inside a transaction, and an error ends one.
    #[serde(default)]
    pub reads_in_transaction: bool,
    /// [`Caps::explain`] and [`Caps::measure`].
    #[serde(default)]
    pub explain: Option<String>,
    #[serde(default)]
    pub measure: Option<String>,
    /// [`Caps::vectors`], once a table has such a column.
    #[serde(default)]
    pub vectors: bool,
    /// MySQL's way to stream. Its other, by cursors, gives a statement the
    /// answer to the one before it once a statement was interrupted
    /// (Connector/J 9.4).
    #[serde(default)]
    pub row_by_row: bool,
    /// The driver reads a result left early to its end, however long: what
    /// gives the session's number and, before that number, ends its
    /// statement from another session.
    #[serde(default)]
    pub session: String,
    #[serde(default)]
    pub kill: String,
    #[serde(default)]
    pub properties: HashMap<String, String>,
    /// The database's own, in whatever case: not shown.
    #[serde(default)]
    pub system_schemas: Vec<String>,
    /// A session cannot change to another schema: tables are named with it.
    #[serde(default)]
    pub fixed_schema: bool,
    /// Only the current schema's tables are read: all would be too many.
    #[serde(default)]
    pub own_schema_only: bool,
    /// Whose way its tables are made and changed; none: it is not known.
    #[serde(default)]
    pub design: Option<crate::design::Kind>,
    /// What its types are elsewhere, where a name misleads.
    #[serde(default)]
    pub types: HashMap<String, String>,
    #[serde(default)]
    pub syntax: Syntax,
}

pub fn profiles() -> Vec<Profile> {
    serde_json::from_str(include_str!("profiles.json")).expect("the profiles are well formed")
}

const FETCH: i32 = 5_000;
/// How long the driver's process may take to close its connection.
const BYE: Duration = Duration::from_millis(1500);
const LARGEST_FRAME: usize = 1 << 30;

pub struct Jdbc {
    child: Arc<Mutex<Child>>,
    input: Arc<Mutex<ChildStdin>>,
    output: BufReader<ChildStdout>,
    /// The last lines the driver wrote about itself.
    log: Arc<Mutex<String>>,
    server: String,
    txn: Txn,
    number: Arc<AtomicU64>,
    explain: Option<String>,
    measure: Option<String>,
    vectors: bool,
    /// What leads to the server.
    tunnel: Option<Tunnel>,
    types: HashMap<String, String>,
    syntax: Syntax,
    design: Option<crate::design::Kind>,
}

fn put(b: &mut Vec<u8>, s: &str) {
    b.extend((s.len() as u32).to_be_bytes());
    b.extend(s.as_bytes());
}

/// Reads a frame's body.
struct Body<'a>(&'a [u8]);

impl<'a> Body<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], Failure> {
        if n > self.0.len() {
            return Err(Failure::lost("a malformed answer from the driver's process"));
        }
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        Ok(a)
    }
    fn number(&mut self) -> Result<usize, Failure> {
        Ok(u32::from_be_bytes(self.take(4)?.try_into().expect("4 bytes")) as usize)
    }
    fn byte(&mut self) -> Result<u8, Failure> {
        Ok(self.take(1)?[0])
    }
    fn text(&mut self) -> Result<String, Failure> {
        let n = self.number()?;
        Ok(String::from_utf8_lossy(self.take(n)?).into_owned())
    }
}

fn txn(b: u8) -> Txn {
    match b {
        0 => Txn::Idle,
        1 => Txn::Open,
        _ => Txn::Failed,
    }
}

/// A tunnel to the server `url` names, and the address that leads into it.
pub fn through(ssh: &Ssh, url: &str, data: &Path) -> Result<(Tunnel, String), Failure> {
    let profile = profiles().into_iter().find(|p| url.starts_with(&p.url)).unwrap_or_default();
    let (at, host, port) = tunnel::server_in(url, &profile.example).map_err(Failure::lost)?;
    let tunnel = Tunnel::open(ssh, &host, port, data)?;
    let mut own = format!("{}{}{}", &url[..at.start], tunnel.at, &url[at.end..]);
    // Its certificate is the server's, not this computer's.
    if own.starts_with("jdbc:sqlserver:") && !own.to_lowercase().contains("hostnameincertificate") {
        own = format!("{};hostNameInCertificate={host}", own.trim_end_matches(';'));
    }
    Ok((tunnel, own))
}

impl Jdbc {
    /// Holds the tunnel open as long as the session.
    pub fn keep(&mut self, tunnel: Tunnel) {
        self.tunnel = Some(tunnel);
    }

    pub fn connect(
        library: &Library,
        id: &str,
        url: &str,
        user: &str,
        password: &str,
    ) -> Result<Self, Failure> {
        let (driver, jars) = library.files(id).map_err(Failure::lost)?;
        let host = library.host().map_err(Failure::lost)?;
        let mut child = Command::new(library.java().map_err(Failure::lost)?)
            .args(["-Xmx512m", "-XX:+UseSerialGC", "-XX:TieredStopAtLevel=4", "-Dfile.encoding=UTF-8", "-cp"])
            .arg(host)
            .arg("wb.Host")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| Failure::lost(format!("starting Java: {e}")))?;
        let profile = profiles().into_iter().find(|p| url.starts_with(&p.url)).unwrap_or_default();
        let log = Arc::<Mutex<String>>::default();
        let (mut errors, l) = (child.stderr.take().expect("piped"), Arc::clone(&log));
        std::thread::spawn(move || {
            let mut b = [0; 1024];
            while let Ok(n @ 1..) = errors.read(&mut b) {
                let mut l = lock(&l);
                l.push_str(&String::from_utf8_lossy(&b[..n]));
                if l.len() > 8192 {
                    let mut cut = l.len() - 4096;
                    while !l.is_char_boundary(cut) {
                        cut += 1;
                    }
                    l.drain(..cut);
                }
            }
        });
        let mut s = Self {
            input: Arc::new(Mutex::new(child.stdin.take().expect("piped"))),
            output: BufReader::with_capacity(1 << 16, child.stdout.take().expect("piped")),
            child: Arc::new(Mutex::new(child)),
            log,
            server: String::new(),
            txn: Txn::Idle,
            number: Arc::default(),
            types: profile.types,
            syntax: profile.syntax,
            design: profile.design,
            explain: profile.explain,
            measure: profile.measure,
            vectors: profile.vectors,
            tunnel: None,
        };
        let mut properties = profile.properties;
        for (k, v) in [("user", user), ("password", password)] {
            if !v.is_empty() {
                properties.insert(k.into(), v.into());
            }
        }
        // On standard input: other programs can see a command line.
        let mut b = vec![b'C'];
        b.extend((jars.len() as u32).to_be_bytes());
        for j in &jars {
            put(&mut b, &j.to_string_lossy());
        }
        put(&mut b, &driver.class);
        put(&mut b, url);
        let fetch = if profile.row_by_row { i32::MIN } else { FETCH };
        b.extend(fetch.to_be_bytes());
        b.push(profile.reads_in_transaction.into());
        b.extend((properties.len() as u32).to_be_bytes());
        for (k, v) in &properties {
            put(&mut b, k);
            put(&mut b, v);
        }
        put(&mut b, &profile.session);
        put(&mut b, &profile.kill);
        b.push(profile.fixed_schema.into());
        b.push(profile.own_schema_only.into());
        b.extend((profile.system_schemas.len() as u32).to_be_bytes());
        for name in &profile.system_schemas {
            put(&mut b, name);
        }
        s.send(&b)?;
        let (_, body) = s.expect(b'W')?;
        let mut b = Body(&body);
        s.server = b.text()?.trim().to_string();
        let (quote, case) = (b.text()?, b.byte()?);
        // No profile: names are written as its driver says.
        if profile.url.is_empty() {
            s.syntax.as_told(&quote, case);
        }
        Ok(s)
    }

    fn gone(&self, e: &io::Error) -> Failure {
        let log = lock(&self.log);
        let last = log.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("");
        Failure::lost(format!("the driver's process ended ({e}) {last}").trim().to_string())
    }

    fn send(&self, b: &[u8]) -> Result<(), Failure> {
        let mut i = lock(&self.input);
        i.write_all(b).and_then(|()| i.flush()).map_err(|e| self.gone(&e))
    }

    /// The next frame; an error the driver reports is the call's.
    fn frame(&mut self) -> Result<(u8, Vec<u8>), Failure> {
        let mut head = [0; 5];
        self.output.read_exact(&mut head).map_err(|e| self.gone(&e))?;
        let n = u32::from_be_bytes(head[1..].try_into().expect("4 bytes")) as usize;
        if n > LARGEST_FRAME {
            return Err(Failure::lost("a malformed answer from the driver's process"));
        }
        let mut body = vec![0; n];
        self.output.read_exact(&mut body).map_err(|e| self.gone(&e))?;
        if head[0] == b'E' {
            let mut b = Body(&body);
            let (code, message, lost) = (b.text()?, b.text()?, b.byte()? != 0);
            self.txn = txn(b.byte()?);
            return Err(Failure { code, message, hint: None, lost });
        }
        Ok((head[0], body))
    }

    fn expect(&mut self, kind: u8) -> Result<(u8, Vec<u8>), Failure> {
        let f = self.frame()?;
        if f.0 == kind {
            Ok(f)
        } else {
            Err(Failure::lost("an answer out of turn from the driver's process"))
        }
    }

    fn done(&mut self, body: &[u8]) -> Result<Done, Failure> {
        let mut b = Body(body);
        let command = b.text()?;
        let count = u64::from_be_bytes(b.take(8)?.try_into().expect("8 bytes"));
        self.txn = txn(b.byte()?);
        Ok(Done { command, count })
    }
}

impl Drop for Jdbc {
    /// The process closes its connection and ends by itself; not for long.
    fn drop(&mut self) {
        let asked = self.send(b"B").is_ok();
        let until = Instant::now() + BYE;
        while asked && Instant::now() < until {
            if !matches!(lock(&self.child).try_wait(), Ok(None)) {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let mut c = lock(&self.child);
        let _ = c.kill();
        let _ = c.wait();
    }
}

impl Session for Jdbc {
    fn run(&mut self, sql: &str, sink: &mut dyn Sink) -> Result<Done, Failure> {
        let n = self.number.load(Ordering::SeqCst);
        let mut q = vec![b'Q'];
        q.extend(n.to_be_bytes());
        put(&mut q, sql);
        let sent = self.send(&q);
        let r = sent.and_then(|()| {
            let (kind, body) = self.frame()?;
            if kind == b'D' {
                return self.done(&body);
            }
            let mut b = Body(&body);
            let (mut info, mut fields, mut layouts) = (Vec::new(), Vec::new(), Vec::new());
            for _ in 0..b.number()? {
                let (name, type_name, layout, numeric) = (b.text()?, b.text()?, b.byte()?, b.byte()? != 0);
                let t = match layout {
                    1 => DataType::Boolean,
                    2 => DataType::Int32,
                    3 => DataType::Int64,
                    4 => DataType::Float32,
                    5 => DataType::Float64,
                    6 => DataType::Binary,
                    _ => DataType::Utf8,
                };
                fields.push(Field::new(&name, t, true));
                info.push(ColumnInfo { name, type_name, numeric });
                layouts.push(layout);
            }
            let schema = Arc::new(Schema::new(fields));
            sink.columns(schema.clone(), info)?;
            self.send(b"F")?;
            loop {
                let (kind, body) = self.frame()?;
                if kind == b'D' {
                    return self.done(&body);
                }
                // The next batch is made while this one is kept.
                let batch = batch(&schema, &layouts, &body)?;
                let flow = sink.batch(batch);
                self.send(if matches!(flow, Ok(Flow::More)) { b"F" } else { b"X" })?;
                if flow.as_ref().map_or(true, |f| *f == Flow::Stop) {
                    let (_, body) = self.expect(b'D')?;
                    let done = self.done(&body)?;
                    return flow.map(|_| done);
                }
            }
        });
        // From here a cancel for this statement is too late.
        self.number.fetch_add(1, Ordering::SeqCst);
        r
    }

    fn catalog(&mut self) -> Result<Catalog, Failure> {
        self.send(b"T")?;
        let (_, body) = self.expect(b'T')?;
        let mut b = Body(&body);
        let mut c = Catalog { schema: b.text()?, ..Catalog::default() };
        for _ in 0..b.number()? {
            c.schemas.push(b.text()?);
        }
        for _ in 0..b.number()? {
            let (schema, name) = (b.text()?, b.text()?);
            let kind = match b.byte()? {
                1 => TableKind::View,
                2 => TableKind::Materialized,
                _ => TableKind::Table,
            };
            let mut t = Table { schema, name, kind, columns: Vec::new() };
            for _ in 0..b.number()? {
                let (name, mut type_name) = (b.text()?, b.text()?);
                // SQL Server's driver tells there that it numbers itself.
                if let Some(t) = type_name.strip_suffix(" identity") {
                    type_name = t.trim_end_matches("()").into();
                }
                t.columns.push(TableColumn {
                    name,
                    type_name,
                    nullable: b.byte()? != 0,
                    primary_key: b.byte()? != 0,
                });
            }
            c.tables.push(t);
        }
        for _ in 0..b.number()? {
            let (seq, schema, table, column) = (b.number()?, b.text()?, b.text()?, b.text()?);
            let (references_schema, references, referenced) = (b.text()?, b.text()?, b.text()?);
            // A key's columns follow each other, counted from 1.
            match c.foreign_keys.last_mut() {
                Some(k) if seq > 1 => {
                    k.columns.push(column);
                    k.referenced_columns.push(referenced);
                }
                _ => c.foreign_keys.push(ForeignKey {
                    schema,
                    table,
                    columns: vec![column],
                    references_schema,
                    references,
                    referenced_columns: vec![referenced],
                }),
            }
        }
        Ok(c)
    }

    fn said(&mut self) -> Vec<String> {
        let mut read = || -> Result<Vec<String>, Failure> {
            self.send(b"W")?;
            let (_, body) = self.expect(b'W')?;
            let mut b = Body(&body);
            (0..b.number()?).map(|_| b.text()).collect()
        };
        read().unwrap_or_default()
    }

    fn choose_schema(&mut self, schema: &str) -> Result<(), Failure> {
        let mut b = vec![b'S'];
        put(&mut b, schema);
        self.send(&b)?;
        self.expect(b'D').map(|_| ())
    }

    fn load(
        &mut self,
        table: &str,
        columns: &str,
        infos: &[ColumnInfo],
        page: &RecordBatch,
    ) -> Result<(), Failure> {
        let all = match self.design {
            None => return Err(Failure::new("this database cannot be copied into yet")),
            // It gives a literal in quotes the column's type by itself.
            Some(crate::design::Kind::Postgres) => crate::migrate::inserts(table, columns, page),
            Some(kind) => crate::script::inserts(kind, table, columns, infos, page).map_err(Failure::new)?,
        };
        for sql in all {
            crate::migrate::run(self, &sql)?;
        }
        Ok(())
    }

    fn type_elsewhere(&self, type_name: &str) -> Option<String> {
        self.types.get(type_name).cloned()
    }

    fn txn(&self) -> Txn {
        self.txn
    }

    fn caps(&self) -> Caps {
        Caps {
            cancel: true,
            receives: self.design.is_some(),
            explain: self.explain.clone(),
            measure: self.measure.clone(),
            vectors: self.vectors,
            syntax: self.syntax.clone(),
            design: self.design.map(crate::design::Kind::rules),
            admin: self.design.map(|k| Arc::new(k.admin())),
            ..Caps::default()
        }
    }

    fn server(&self) -> String {
        self.server.clone()
    }

    fn canceller(&self) -> Option<Aim> {
        let (input, number) = (Arc::clone(&self.input), Arc::clone(&self.number));
        Some(Arc::new(move || {
            let mut b = vec![b'K'];
            b.extend(number.load(Ordering::SeqCst).to_be_bytes());
            let input = Arc::clone(&input);
            Some(Box::new(move || {
                let mut i = lock(&input);
                let _ = i.write_all(&b).and_then(|()| i.flush());
            }))
        }))
    }

    fn breaker(&self) -> Option<Signal> {
        let child = Arc::clone(&self.child);
        Some(Arc::new(move || _ = lock(&child).kill()))
    }
}

fn batch(schema: &Arc<Schema>, layouts: &[u8], body: &[u8]) -> Result<RecordBatch, Failure> {
    let bad = |e: ArrowError| Failure::lost(format!("a malformed batch: {e}"));
    fn numbers<const N: usize, T: arrow_buffer::ArrowNativeType>(
        b: &[u8],
        f: fn([u8; N]) -> T,
    ) -> ScalarBuffer<T> {
        b.as_chunks::<N>().0.iter().map(|c| f(*c)).collect()
    }
    let mut b = Body(body);
    let rows = b.number()?;
    let mut arrays: Vec<ArrayRef> = Vec::new();
    for l in layouts {
        let valid = Buffer::from_slice_ref(b.take(rows.div_ceil(8))?);
        let nulls = Some(NullBuffer::new(BooleanBuffer::new(valid, 0, rows))).filter(|n| n.null_count() > 0);
        arrays.push(match l {
            1 => {
                let v = b.take(rows)?;
                Arc::new(BooleanArray::new(BooleanBuffer::collect_bool(rows, |i| v[i] != 0), nulls))
            }
            2 => Arc::new(
                Int32Array::try_new(numbers(b.take(rows * 4)?, i32::from_le_bytes), nulls).map_err(bad)?,
            ),
            3 => Arc::new(
                Int64Array::try_new(numbers(b.take(rows * 8)?, i64::from_le_bytes), nulls).map_err(bad)?,
            ),
            4 => Arc::new(
                Float32Array::try_new(numbers(b.take(rows * 4)?, f32::from_le_bytes), nulls).map_err(bad)?,
            ),
            5 => Arc::new(
                Float64Array::try_new(numbers(b.take(rows * 8)?, f64::from_le_bytes), nulls).map_err(bad)?,
            ),
            _ => {
                let offsets: ScalarBuffer<i32> = numbers(b.take((rows + 1) * 4)?, i32::from_le_bytes);
                if offsets[0] != 0 || offsets.windows(2).any(|w| w[0] > w[1]) {
                    return Err(Failure::lost("a malformed batch"));
                }
                let data = Buffer::from_slice_ref(b.take(offsets[rows] as usize)?);
                let offsets = OffsetBuffer::new(offsets);
                if *l == 6 {
                    Arc::new(BinaryArray::try_new(offsets, data, nulls).map_err(bad)?)
                } else {
                    Arc::new(StringArray::try_new(offsets, data, nulls).map_err(bad)?)
                }
            }
        });
    }
    let options = RecordBatchOptions::new().with_row_count(Some(rows));
    RecordBatch::try_new_with_options(schema.clone(), arrays, &options).map_err(bad)
}
