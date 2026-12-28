// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! What the workbench asks of a database: the features it has are asked
//! for by name ([`Caps`]), never guessed from which database it is.

use std::sync::Arc;

use arrow_array::RecordBatch;
use arrow_schema::SchemaRef;
use serde::{Deserialize, Serialize};

use crate::store::ColumnInfo;

/// An error as the user reads it.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Failure {
    pub code: String,
    pub message: String,
    pub hint: Option<String>,
    /// The connection is gone.
    pub lost: bool,
}

impl Failure {
    pub fn new(message: impl Into<String>) -> Self {
        Self { message: message.into(), ..Self::default() }
    }

    pub fn lost(message: impl Into<String>) -> Self {
        Self { message: message.into(), lost: true, ..Self::default() }
    }
}

impl From<std::io::Error> for Failure {
    fn from(e: std::io::Error) -> Self {
        Self::new(e.to_string())
    }
}

/// What a connection can do beyond running statements.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Caps {
    /// A statement can be stopped while the server works on it; without it
    /// only between two batches.
    pub cancel: bool,
    /// `AS OF COMMIT` reads.
    pub as_of: bool,
    /// `SUBSCRIBE`.
    pub live: bool,
    /// Copies of the database, opened by naming them as the database.
    pub branches: bool,
    /// What put before a statement shows how it would run.
    pub explain: Option<String>,
    /// The same, running it and measuring; for statements that only read.
    pub measure: Option<String>,
    /// What put before a query has it examined: findings and their fixes.
    pub check: Option<String>,
    /// Rows can be ordered by how near their vectors are, as pgvector has it.
    pub vectors: bool,
    /// What lists the models that make a vector of a text.
    pub models: Option<String>,
    /// Tables can be copied into it.
    pub receives: bool,
    /// Tables can be designed, by these rules.
    pub design: Option<crate::design::Rules>,
    /// Its server can be looked after. As said to the UI: whether.
    #[serde(serialize_with = "whether")]
    pub admin: Option<std::sync::Arc<crate::admin::Admin>>,
    pub syntax: crate::sql::Syntax,
    /// Queries about the database itself, ready to run.
    pub views: Vec<View>,
}

fn whether<T, S: serde::Serializer>(o: &Option<T>, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_bool(o.is_some())
}

#[derive(Clone, Debug, Serialize)]
pub struct View {
    pub name: &'static str,
    pub sql: &'static str,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Txn {
    Idle,
    Open,
    Failed,
}

/// Whether the driver goes on after a batch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Flow {
    More,
    Stop,
}

/// Where a statement's result goes.
pub trait Sink {
    fn columns(&mut self, schema: SchemaRef, columns: Vec<ColumnInfo>) -> Result<(), Failure>;
    fn batch(&mut self, batch: RecordBatch) -> Result<Flow, Failure>;
}

/// A live query's result after a change.
pub struct Changed {
    pub columns: Vec<ColumnInfo>,
    pub rows: RecordBatch,
    /// Rows that came and went.
    pub came: u64,
    pub went: u64,
}

/// How a statement ended.
#[derive(Clone, Debug, Default)]
pub struct Done {
    pub command: String,
    pub count: u64,
}

/// Something another thread may do to a session that is busy.
pub type Signal = Arc<dyn Fn() + Send + Sync>;

/// Aims at the statement running now, and gives what stops that one and no
/// other; none while nothing runs yet. Quick: it may be held back by a lock.
pub type Aim = Arc<dyn Fn() -> Option<Box<dyn FnOnce() + Send>> + Send + Sync>;

/// One connection, used by one thread.
pub trait Session: Send {
    /// Runs one statement.
    fn run(&mut self, sql: &str, sink: &mut dyn Sink) -> Result<Done, Failure>;
    fn catalog(&mut self) -> Result<Catalog, Failure>;
    /// Looks names up in `schema` from now on.
    fn choose_schema(&mut self, _schema: &str) -> Result<(), Failure> {
        Err(Failure::new("this database has no schemas to choose from"))
    }
    /// Keeps the query's result up to date: `tell` gets it whole at first
    /// and after each commit that changes it, and is asked every moment
    /// whether to go on (with `None` when nothing changed).
    fn live(&mut self, _sql: &str, _tell: &mut dyn FnMut(Option<Changed>) -> Flow) -> Result<Done, Failure> {
        Err(Failure::new("this database has no live queries"))
    }
    /// Writes a page into a table; both names as SQL.
    fn load(
        &mut self,
        _table: &str,
        _columns: &str,
        _infos: &[ColumnInfo],
        _page: &RecordBatch,
    ) -> Result<(), Failure> {
        Err(Failure::new("this database cannot be copied into yet"))
    }
    /// What a type of its own name is elsewhere, where the name misleads.
    fn type_elsewhere(&self, _type_name: &str) -> Option<String> {
        None
    }
    /// What was said beside the results since this was last asked (`RAISE
    /// NOTICE` in a routine), the oldest first.
    fn said(&mut self) -> Vec<String> {
        Vec::new()
    }
    fn txn(&self) -> Txn;
    /// Says goodbye to the server and closes.
    fn leave(self: Box<Self>) {}
    fn caps(&self) -> Caps;
    fn server(&self) -> String;
    /// Stops the running statement; the session stays usable.
    fn canceller(&self) -> Option<Aim> {
        None
    }
    /// Breaks the connection, whatever it waits for.
    fn breaker(&self) -> Option<Signal> {
        None
    }
}

use crate::tunnel::Ssh;

/// What to connect to.
#[derive(Clone, Deserialize)]
#[serde(tag = "driver", rename_all = "snake_case")]
pub enum Target {
    Nucleus {
        host: String,
        port: u16,
        user: String,
        #[serde(default)]
        password: Option<String>,
        #[serde(default = "main_database")]
        database: String,
        /// Not given: TLS unless the server is this machine.
        #[serde(default)]
        tls: Option<bool>,
        #[serde(flatten)]
        files: Certificates,
        /// Through this SSH server, which sees `host` and `port`.
        #[serde(default)]
        ssh: Option<Ssh>,
    },
    /// The engine in this process: a directory, or `:memory:` and a name,
    /// under which it is one database for all who open it.
    Local {
        path: String,
        /// A branch.
        #[serde(default)]
        database: Option<String>,
    },
    /// A driver the user added ([`crate::library`]).
    Jdbc {
        id: String,
        url: String,
        #[serde(default)]
        user: String,
        #[serde(default)]
        password: String,
        #[serde(default)]
        ssh: Option<Ssh>,
    },
}

/// PEM files, by their paths: a private key is read when connecting and
/// kept nowhere else. Any of them asks for TLS.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct Certificates {
    /// The authority the server's certificate is checked against, instead
    /// of the public ones.
    #[serde(default)]
    pub ca: Option<String>,
    /// This client's certificate (its chain) and private key.
    #[serde(default)]
    pub certificate: Option<String>,
    #[serde(default)]
    pub key: Option<String>,
}

fn main_database() -> String {
    "nucleus".into()
}

// A password never reaches a log.
impl std::fmt::Debug for Target {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Nucleus { host, port, user, database, .. } => {
                write!(f, "nucleus://{user}@{host}:{port}/{database}")
            }
            Self::Local { path, .. } => write!(f, "file:{path}"),
            // What follows may hold a password too.
            Self::Jdbc { url, .. } => f.write_str(url.split(['?', ';']).next().unwrap_or_default()),
        }
    }
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Catalog {
    /// Those to choose from; empty where there is nothing to choose.
    pub schemas: Vec<String>,
    /// The one names are looked up in.
    pub schema: String,
    /// The database's branches and the one this is; empty without any.
    pub branches: Vec<String>,
    pub branch: String,
    pub tables: Vec<Table>,
    pub foreign_keys: Vec<ForeignKey>,
}

impl Catalog {
    /// The table a key refers to, if it is one of those here.
    pub fn referred(&self, k: &ForeignKey) -> Option<&Table> {
        self.tables.iter().find(|t| k.to(t))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum TableKind {
    #[default]
    Table,
    View,
    /// Its rows are kept.
    Materialized,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Table {
    /// Empty where the database has none, and for the one names are looked
    /// up in.
    pub schema: String,
    pub name: String,
    pub kind: TableKind,
    pub columns: Vec<TableColumn>,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct TableColumn {
    pub name: String,
    pub type_name: String,
    pub nullable: bool,
    pub primary_key: bool,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct ForeignKey {
    /// As a table's: empty for the one names are looked up in.
    pub schema: String,
    pub table: String,
    pub columns: Vec<String>,
    pub references_schema: String,
    pub references: String,
    pub referenced_columns: Vec<String>,
}

impl ForeignKey {
    /// Whether it is a key of `t`.
    pub fn of(&self, t: &Table) -> bool {
        self.table == t.name && self.schema == t.schema
    }

    /// Whether it refers to `t`.
    pub fn to(&self, t: &Table) -> bool {
        self.references == t.name && self.references_schema == t.schema
    }
}
