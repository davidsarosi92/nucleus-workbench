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

/// How a statement ended.
#[derive(Clone, Debug, Default)]
pub struct Done {
    pub command: String,
    pub count: u64,
}

/// Something another thread may do to a session that is busy.
pub type Signal = Arc<dyn Fn() + Send + Sync>;

/// One connection, used by one thread.
pub trait Session: Send {
    /// Runs one statement.
    fn run(&mut self, sql: &str, sink: &mut dyn Sink) -> Result<Done, Failure>;
    fn catalog(&mut self) -> Result<Catalog, Failure>;
    /// Looks names up in `schema` from now on.
    fn choose_schema(&mut self, _schema: &str) -> Result<(), Failure> {
        Err(Failure::new("this database has no schemas to choose from"))
    }
    fn txn(&self) -> Txn;
    fn caps(&self) -> Caps;
    fn server(&self) -> String;
    /// Stops the running statement; the session stays usable.
    fn canceller(&self) -> Option<Signal> {
        None
    }
    /// Breaks the connection, whatever it waits for.
    fn breaker(&self) -> Option<Signal> {
        None
    }
}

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
    },
    /// The engine in this process: a directory, or `:memory:`.
    Local { path: String },
    /// A driver the user added ([`crate::library`]).
    Jdbc {
        id: String,
        url: String,
        #[serde(default)]
        user: String,
        #[serde(default)]
        password: String,
    },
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
            Self::Local { path } => write!(f, "file:{path}"),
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
    pub tables: Vec<Table>,
    pub foreign_keys: Vec<ForeignKey>,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Table {
    /// Empty where the database has none.
    pub schema: String,
    pub name: String,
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
    pub table: String,
    pub columns: Vec<String>,
    pub references: String,
    pub referenced_columns: Vec<String>,
}
