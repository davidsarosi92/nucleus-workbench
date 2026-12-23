// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! Tables with their rows from one database into another, page by page. A
//! table is there whole or not at all; nothing already there is replaced.

use std::sync::atomic::Ordering::Relaxed;

use arrow_array::cast::AsArray;
use arrow_array::types::Int64Type;
use arrow_array::{Array, RecordBatch};
use arrow_schema::{DataType, SchemaRef};
use serde::{Deserialize, Serialize};

use crate::driver::*;
use crate::format;
use crate::sort::Progress;
use crate::store::{ColumnInfo, lock};

/// What a migration can be written to, and is read from at one moment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dialect {
    Nucleus,
    Postgres,
    Other,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Plan {
    /// Schema (as the catalog has it: empty for the current) and name.
    pub tables: Vec<(String, String)>,
    /// Into tables already there; else such a table is left alone.
    #[serde(default)]
    pub append: bool,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Copied,
    Skipped,
    Failed,
}

#[derive(Clone, Debug, Serialize)]
pub struct Report {
    pub table: String,
    pub state: State,
    pub rows: u64,
    /// What went wrong, or is not as it was.
    pub notes: Vec<String>,
}

pub fn quoted(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

fn table_sql(schema: &str, name: &str, other: bool) -> String {
    // MySQL's quotes are its own; plain names need none anywhere.
    let q = |s: &str| {
        let plain = s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
        if other && plain { s.to_string() } else { quoted(s) }
    };
    if schema.is_empty() { q(name) } else { format!("{}.{}", q(schema), q(name)) }
}

/// The type a column gets, and whether it is only a stand-in.
fn type_for(from: &str, to: Dialect) -> (String, bool) {
    let low = from.trim().to_ascii_lowercase();
    if let Some(e) = low.strip_prefix('_').or_else(|| low.strip_suffix("[]")) {
        let (t, stand_in) = type_for(e, to);
        return if stand_in { ("text".into(), true) } else { (format!("{t}[]"), false) };
    }
    let base = low.split('(').next().unwrap_or("").trim();
    let detail = low.find('(').and_then(|i| low[i..].find(')').map(|j| &low[i..=i + j])).unwrap_or("");
    let t = match base {
        "tinyint" | "smallint" | "int2" | "smallserial" | "year" | "tinyint unsigned" => "smallint",
        "int" | "integer" | "int4" | "serial" | "mediumint" | "smallint unsigned" => "integer",
        "bigint" | "int8" | "bigserial" | "int unsigned" | "integer unsigned" => "bigint",
        "bigint unsigned" => "numeric",
        "real" | "float4" => "real",
        "float" | "double" | "double precision" | "float8" => "double precision",
        "numeric" | "decimal" | "number" | "money" | "smallmoney" if detail.is_empty() => "numeric",
        "numeric" | "decimal" => return (format!("numeric{detail}"), false),
        "boolean" | "bool" | "bit" => "boolean",
        "text" | "varchar" | "character varying" | "char" | "character" | "bpchar" | "name" | "citext"
        | "nvarchar" | "nchar" | "ntext" | "tinytext" | "mediumtext" | "longtext" | "varchar2"
        | "nvarchar2" | "clob" | "nclob" => "text",
        "date" => "date",
        "time" | "time without time zone" => "time",
        "timestamp" | "timestamp without time zone" | "datetime" | "datetime2" | "smalldatetime" => {
            "timestamp"
        }
        "timestamptz" | "timestamp with time zone" | "datetimeoffset" => "timestamptz",
        "bytea" | "blob" | "tinyblob" | "mediumblob" | "longblob" | "binary" | "varbinary" | "image"
        | "raw" => "bytea",
        "interval" => "interval",
        "uuid" | "uniqueidentifier" => "uuid",
        "json" | "jsonb" if to == Dialect::Postgres => "jsonb",
        "json" | "jsonb" => "json",
        _ => return ("text".into(), true),
    };
    (t.into(), false)
}

/// Keeps nothing but the first number: for counts.
#[derive(Default)]
struct First(Option<u64>);

impl Sink for First {
    fn columns(&mut self, _: SchemaRef, _: Vec<ColumnInfo>) -> Result<(), Failure> {
        Ok(())
    }
    fn batch(&mut self, b: RecordBatch) -> Result<Flow, Failure> {
        if b.num_rows() > 0 && self.0.is_none() {
            let a = b.column(0);
            self.0 = if *a.data_type() == DataType::Int64 {
                Some(a.as_primitive::<Int64Type>().value(0) as u64)
            } else {
                let mut s = String::new();
                format::cell(&mut s, a, 0, 100);
                s.parse().ok()
            };
        }
        Ok(Flow::More)
    }
}

pub(crate) fn run(s: &mut dyn Session, sql: &str) -> Result<Option<u64>, Failure> {
    let mut f = First::default();
    s.run(sql, &mut f)?;
    Ok(f.0)
}

/// Writes what one database reads into the other.
struct Pour<'a> {
    to: &'a mut dyn Session,
    table: String,
    columns: String,
    rows: u64,
    progress: &'a Progress,
}

impl Sink for Pour<'_> {
    fn columns(&mut self, _: SchemaRef, _: Vec<ColumnInfo>) -> Result<(), Failure> {
        Ok(())
    }
    fn batch(&mut self, b: RecordBatch) -> Result<Flow, Failure> {
        if b.num_rows() > 0 {
            self.to.load(&self.table, &self.columns, &b)?;
            self.rows += b.num_rows() as u64;
            self.progress.step(b.num_rows()).map_err(|e| Failure::new(e.to_string()))?;
        }
        Ok(Flow::More)
    }
}

fn one(
    from: &mut dyn Session,
    to: &mut dyn Session,
    t: &Table,
    exists: Option<&Table>,
    append: bool,
    progress: &Progress,
) -> Result<Report, Failure> {
    let mut report = Report { table: t.name.clone(), state: State::Copied, rows: 0, notes: Vec::new() };
    if exists.is_some() && !append {
        report.state = State::Skipped;
        report.notes.push("already there: left as it is".into());
        return Ok(report);
    }
    if t.columns.is_empty() {
        report.state = State::Skipped;
        report.notes.push("no columns were found".into());
        return Ok(report);
    }
    let other = from.dialect() == Dialect::Other;
    let source = table_sql(&t.schema, &t.name, other);
    let target = quoted(&t.name);
    if let Some(e) = exists {
        let missing: Vec<&str> = t
            .columns
            .iter()
            .map(|c| &c.name[..])
            .filter(|n| !e.columns.iter().any(|c| c.name == *n))
            .collect();
        if !missing.is_empty() {
            return Err(Failure::new(format!("the table there has no column {}", missing.join(", "))));
        }
    } else {
        let mut parts: Vec<String> = Vec::new();
        for c in &t.columns {
            let (ty, stand_in) = type_for(&c.type_name, to.dialect());
            if stand_in {
                report.notes.push(format!("{}: {} is kept as text", c.name, c.type_name));
            }
            parts.push(format!("{} {ty}{}", quoted(&c.name), if c.nullable { "" } else { " NOT NULL" }));
        }
        let key: Vec<String> = t.columns.iter().filter(|c| c.primary_key).map(|c| quoted(&c.name)).collect();
        if !key.is_empty() {
            parts.push(format!("PRIMARY KEY ({})", key.join(", ")));
        }
        run(to, &format!("CREATE TABLE {target} ({})", parts.join(", ")))?;
    }
    let count = format!("SELECT count(*) FROM {target}");
    let before = if exists.is_some() { run(to, &count)?.unwrap_or(0) } else { 0 };
    let names: Vec<String> = t.columns.iter().map(|c| table_sql("", &c.name, other)).collect();
    let mut pour = Pour {
        to,
        table: target.clone(),
        columns: t.columns.iter().map(|c| quoted(&c.name)).collect::<Vec<_>>().join(", "),
        rows: 0,
        progress,
    };
    from.run(&format!("SELECT {} FROM {source}", names.join(", ")), &mut pour)?;
    report.rows = pour.rows;
    let after = run(to, &count)?.unwrap_or(0);
    if after != before + report.rows {
        return Err(Failure::new(format!(
            "{} rows were read but {} arrived",
            report.rows,
            after.saturating_sub(before)
        )));
    }
    Ok(report)
}

/// Copies the tables, then the foreign keys between them.
pub fn migrate(
    from: &mut dyn Session,
    to: &mut dyn Session,
    plan: &Plan,
    progress: &Progress,
) -> Result<Vec<Report>, Failure> {
    if to.dialect() == Dialect::Other {
        return Err(Failure::new("so far only nucleus and PostgreSQL can be copied into"));
    }
    let (source, there) = (from.catalog()?, to.catalog()?);
    // All tables as they are at one moment.
    match from.dialect() {
        Dialect::Nucleus => drop(run(from, "BEGIN READ ONLY")?),
        Dialect::Postgres => {
            run(from, "BEGIN")?;
            run(from, "SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")?;
        }
        Dialect::Other => {}
    }
    let other = from.dialect() == Dialect::Other;
    let mut tables = Vec::new();
    let mut total = 0;
    for (schema, name) in &plan.tables {
        let t = source
            .tables
            .iter()
            .find(|t| t.schema == *schema && t.name == *name)
            .ok_or_else(|| Failure::new(format!("{name}: no such table")))?;
        total += run(from, &format!("SELECT count(*) FROM {}", table_sql(schema, name, other)))?.unwrap_or(0);
        tables.push(t);
    }
    progress.of.store(total.max(1), Relaxed);
    let mut reports: Vec<Report> = Vec::new();
    for t in tables {
        *lock(&progress.note) = t.name.clone();
        let twice = reports.iter().any(|r| r.table == t.name);
        let exists = there.tables.iter().find(|x| x.name == t.name && x.schema.is_empty());
        run(to, "BEGIN")?;
        let r = if twice {
            Err(Failure::new("another table of this name was copied"))
        } else {
            one(from, to, t, exists, plan.append, progress)
        };
        let r = r.and_then(|r| run(to, "COMMIT").map(|_| r));
        match r {
            Ok(r) => reports.push(r),
            Err(e) => {
                // A lost connection rolls back by itself.
                let _ = run(to, "ROLLBACK");
                if e.lost || progress.stop.load(Relaxed) {
                    return Err(Failure::new(format!(
                        "{}: {} ({} tables before it are done)",
                        t.name,
                        e.message,
                        reports.iter().filter(|r| r.state == State::Copied).count()
                    )));
                }
                let state = State::Failed;
                reports.push(Report { table: t.name.clone(), state, rows: 0, notes: vec![e.message] });
            }
        }
    }
    if from.dialect() != Dialect::Other {
        let _ = run(from, "COMMIT");
    }
    *lock(&progress.note) = "foreign keys".into();
    let made = |n: &str, reports: &[Report]| {
        reports.iter().any(|r| r.table == n && r.state == State::Copied)
            && !there.tables.iter().any(|t| t.name == n && t.schema.is_empty())
    };
    let known = |n: &str, reports: &[Report]| {
        reports.iter().any(|r| r.table == n && r.state == State::Copied)
            || there.tables.iter().any(|t| t.name == n && t.schema.is_empty())
    };
    for k in &source.foreign_keys {
        if !made(&k.table, &reports) {
            continue;
        }
        let list = |c: &[String]| c.iter().map(|c| quoted(c)).collect::<Vec<_>>().join(", ");
        let why = if known(&k.references, &reports) {
            run(
                to,
                &format!(
                    "ALTER TABLE {} ADD FOREIGN KEY ({}) REFERENCES {} ({})",
                    quoted(&k.table),
                    list(&k.columns),
                    quoted(&k.references),
                    list(&k.referenced_columns)
                ),
            )
            .err()
            .map(|e| e.message)
        } else {
            Some(format!("{} is not there", k.references))
        };
        if let (Some(why), Some(r)) = (why, reports.iter_mut().find(|r| r.table == k.table)) {
            r.notes.push(format!("foreign key ({}) left out: {why}", k.columns.join(", ")));
        }
    }
    Ok(reports)
}

/// A page as CSV: NULL is nothing, a text is always in quotes.
pub(crate) fn csv(b: &RecordBatch) -> Vec<u8> {
    let (mut out, mut cell) = (String::new(), String::new());
    for r in 0..b.num_rows() {
        for (i, a) in b.columns().iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            if !a.is_null(r) {
                cell.clear();
                format::cell(&mut cell, a, r, usize::MAX);
                out.push('"');
                out.push_str(&cell.replace('"', "\"\""));
                out.push('"');
            }
        }
        out.push('\n');
    }
    out.into_bytes()
}

/// A page as `INSERT`s of literals the server gives the columns' types.
pub(crate) fn inserts(table: &str, columns: &str, b: &RecordBatch) -> Vec<String> {
    let head = format!("INSERT INTO {table} ({columns}) VALUES ");
    let (mut out, mut sql, mut cell) = (Vec::new(), String::new(), String::new());
    for r in 0..b.num_rows() {
        sql.push_str(if sql.is_empty() { &head } else { ", " });
        for (i, a) in b.columns().iter().enumerate() {
            sql.push(if i == 0 { '(' } else { ',' });
            if a.is_null(r) {
                sql.push_str("NULL");
            } else {
                cell.clear();
                format::cell(&mut cell, a, r, usize::MAX);
                sql.push('\'');
                sql.push_str(&cell.replace('\'', "''"));
                sql.push('\'');
            }
        }
        sql.push(')');
        if sql.len() > 1 << 18 || (r + 1) % 1000 == 0 {
            out.push(std::mem::take(&mut sql));
        }
    }
    if !sql.is_empty() {
        out.push(sql);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn types() {
        let n = |t: &str| type_for(t, Dialect::Nucleus);
        assert_eq!(n("int4"), ("integer".into(), false));
        assert_eq!(n("numeric(10,2)"), ("numeric(10,2)".into(), false));
        assert_eq!(n("_text"), ("text[]".into(), false));
        assert_eq!(n("VARCHAR(20)"), ("text".into(), false));
        assert_eq!(n("tsvector"), ("text".into(), true));
        assert_eq!(type_for("json", Dialect::Postgres).0, "jsonb");
    }

    #[test]
    fn between_two_databases() {
        let mut a = crate::nucleus::Nucleus::local(":memory:", "cache=8MB").unwrap();
        let mut b = crate::nucleus::Nucleus::local(":memory:", "cache=8MB").unwrap();
        for sql in [
            "CREATE TABLE \"Vevő\" (id int PRIMARY KEY, name text NOT NULL, note text)",
            "INSERT INTO \"Vevő\" SELECT i, 'É \"x\" ''y'', ' || i::text, CASE WHEN i % 2 = 0 THEN '' END \
             FROM generate_series(1, 40000) AS g(i)",
            "CREATE TABLE orders (a int, b int, who int REFERENCES \"Vevő\" (id), at timestamptz, raw bytea, \
             n numeric(10,2), u uuid, ok boolean, doc json, PRIMARY KEY (a, b))",
            "INSERT INTO orders VALUES (1, 2, 3, '2026-01-02 03:04:05.5+02', '\\x00ff', 12.30, \
             'a0eebc99-9c0b-4ef8-bb6d-6bb9bd380a11', true, '{\"k\": [1]}'), (1, 3, NULL, NULL, NULL, NULL, NULL, NULL, NULL)",
            "CREATE TABLE there (id int PRIMARY KEY)",
            "INSERT INTO there VALUES (1)",
        ] {
            run(&mut a, sql).unwrap_or_else(|e| panic!("{sql}: {}", e.message));
        }
        run(&mut b, "CREATE TABLE there (id int PRIMARY KEY)").unwrap();
        let mut plan = Plan {
            tables: ["orders", "Vevő", "there"].map(|t| (String::new(), t.to_string())).to_vec(),
            append: false,
        };
        let p = Progress::default();
        let r = migrate(&mut a, &mut b, &plan, &p).unwrap();
        assert_eq!(
            r.iter().map(|r| (r.state.clone(), r.rows)).collect::<Vec<_>>(),
            [(State::Copied, 2), (State::Copied, 40_000), (State::Skipped, 0)],
            "{r:?}"
        );
        assert!(r[0].notes.is_empty(), "{r:?}");
        for sql in [
            "SELECT md5(string_agg(id::text || name || coalesce(note, '-'), '' ORDER BY id)) FROM \"Vevő\"",
            "SELECT * FROM orders ORDER BY b",
        ] {
            let get = |s: &mut crate::nucleus::Nucleus| s.client().rows(sql, &[]).unwrap();
            assert_eq!(get(&mut a), get(&mut b));
        }
        let c = b.catalog().unwrap();
        assert_eq!(c.foreign_keys.len(), 1);
        assert_eq!(
            c.tables
                .iter()
                .find(|t| t.name == "orders")
                .unwrap()
                .columns
                .iter()
                .filter(|c| c.primary_key)
                .count(),
            2
        );
        // Into what is there; a row that cannot be leaves the table as it was.
        plan.append = true;
        let r = migrate(&mut a, &mut b, &plan, &p).unwrap();
        assert_eq!(r[2].state, State::Copied);
        assert_eq!(r[1].state, State::Failed, "its keys are taken");
        assert_eq!(run(&mut b, "SELECT count(*) FROM \"Vevő\"").unwrap(), Some(40_000));
        assert_eq!(b.txn(), Txn::Idle);
    }
}
