// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! The rows of two tables compared, of one database or of two, whoever made
//! them; and the statements that make one like the other.
//!
//! Each side is read once, and of each row only a fingerprint of its key and
//! one of its values goes to files, parted by the key: so tables of any size
//! are compared in little memory, and in no order the two would have to agree
//! on. The rows that differ are then read again, whole.

use std::collections::HashMap;
use std::fs::File;
use std::io::{BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::atomic::Ordering::Relaxed;

use arrow_array::{Array, RecordBatch};
use arrow_schema::SchemaRef;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::design::Kind;
use crate::driver::*;
use crate::edit;
use crate::format;
use crate::migrate::type_for;
use crate::sort::Progress;
use crate::sql::Syntax;
use crate::store::{ColumnInfo, temporary};

/// Files each side's fingerprints are parted into.
const PARTS: usize = 32;
/// Rows that differ, told of one by one; more are only counted.
pub const MOST: usize = 10_000;

/// A table: its schema as the catalog has it (empty: the current one).
#[derive(Clone, Debug, Default, Deserialize)]
pub struct Of {
    #[serde(default)]
    pub schema: String,
    pub table: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct Ask {
    pub from: Of,
    /// The one to be made like it.
    pub to: Of,
    /// What a row is known by, as `to` calls it; empty: its primary key.
    #[serde(default)]
    pub key: Vec<String>,
    /// Columns that may differ.
    #[serde(default)]
    pub leave: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    /// Only in `from`.
    New,
    /// Only in `to`.
    Gone,
    Changed,
}

type Values = Vec<Option<String>>;

#[derive(Clone, Debug, Serialize)]
pub struct Row {
    pub state: State,
    /// By [`Rows::columns`].
    pub from: Option<Values>,
    pub to: Option<Values>,
    /// The columns that differ.
    pub differ: Vec<usize>,
    /// Makes it alike; empty where that cannot be written.
    pub sql: String,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Rows {
    /// As `to` calls them.
    pub columns: Vec<String>,
    pub key: Vec<usize>,
    pub same: u64,
    pub new: u64,
    pub gone: u64,
    pub changed: u64,
    pub rows: Vec<Row>,
    /// There are more than `rows` tells of.
    pub more: bool,
    pub notes: Vec<String>,
}

/// As what two values are compared: written differently, they may be one.
#[derive(Clone, Copy, Debug, PartialEq)]
enum As {
    Text,
    /// Texts of a fixed length: the spaces at their end are not theirs.
    Padded,
    Number,
    /// Not exact: of so many bits.
    Float(u8),
    Boolean,
    Moment,
    Json,
    /// Of digits and letters whose case says nothing.
    Code,
}

fn alike(a: &str, b: &str) -> As {
    let plain = |t: &str| {
        let (t, _) = type_for(t, Kind::Postgres);
        t.split('(').next().unwrap_or("").to_string()
    };
    let (x, y) = (plain(a), plain(b));
    let either = |f: &dyn Fn(&str) -> bool| f(&x) || f(&y);
    let both = |f: &dyn Fn(&str) -> bool| f(&x) && f(&y);
    let number =
        |t: &str| matches!(t, "smallint" | "integer" | "bigint" | "numeric" | "real" | "double precision");
    let moment = |t: &str| matches!(t, "date" | "timestamp" | "timestamptz");
    let fixed = |t: &str| {
        let t = t.trim().to_ascii_lowercase();
        matches!(t.split('(').next().unwrap_or("").trim(), "char" | "character" | "bpchar" | "nchar")
    };
    if either(&|t| t == "boolean") && both(&|t| t == "boolean" || number(t)) {
        As::Boolean
    } else if both(&number) {
        match () {
            _ if either(&|t| t == "real") => As::Float(32),
            _ if either(&|t| t == "double precision") => As::Float(64),
            _ => As::Number,
        }
    } else if both(&moment) {
        As::Moment
    } else if either(&|t| matches!(t, "json" | "jsonb")) {
        As::Json
    } else if either(&|t| matches!(t, "uuid" | "bytea")) {
        As::Code
    } else if fixed(a) || fixed(b) {
        As::Padded
    } else {
        As::Text
    }
}

/// A decimal in one way of the many it can be written; none: it is no number.
fn decimal(v: &str) -> Option<String> {
    let v = v.trim();
    let (minus, v) = match v.strip_prefix('-') {
        Some(v) => (true, v),
        None => (false, v.strip_prefix('+').unwrap_or(v)),
    };
    let (digits, power) = match v.split_once(['e', 'E']) {
        Some((d, p)) => (d, p.parse::<i64>().ok()?),
        None => (v, 0),
    };
    let (whole, part) = digits.split_once('.').unwrap_or((digits, ""));
    let all = format!("{whole}{part}");
    if all.is_empty() || !all.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let short = all.trim_end_matches('0');
    let power = power - part.len() as i64 + (all.len() - short.len()) as i64;
    let short = short.trim_start_matches('0');
    Some(if short.is_empty() {
        "0".into()
    } else {
        format!("{}{short}e{power}", if minus { "-" } else { "" })
    })
}

/// `v` as it is compared.
fn plain(v: String, how: As) -> String {
    match how {
        As::Text => v,
        As::Padded => v.trim_end_matches(' ').into(),
        As::Number => decimal(&v).unwrap_or(v),
        As::Float(32) => v.trim().parse::<f32>().map_or(v, |f| (f + 0.0).to_string()),
        As::Float(_) => v.trim().parse::<f64>().map_or(v, |f| (f + 0.0).to_string()),
        As::Boolean => match &*v.trim().to_ascii_lowercase() {
            "t" | "true" | "1" => "1".into(),
            "f" | "false" | "0" => "0".into(),
            _ => v,
        },
        As::Moment => {
            let v = v.trim();
            let v = v.strip_suffix("+00").unwrap_or(v).replace('T', " ");
            let v = if v.contains('.') { v.trim_end_matches('0').trim_end_matches('.') } else { &v };
            v.strip_suffix(" 00:00:00").unwrap_or(v).into()
        }
        As::Json => match serde_json::from_str::<serde_json::Value>(&v) {
            Ok(j) => j.to_string(),
            Err(_) => v,
        },
        As::Code => v.to_ascii_lowercase(),
    }
}

/// A column as both sides have it.
struct Column {
    name: String,
    /// In `to`.
    type_name: String,
    how: As,
    key: bool,
    /// Whether it counts.
    compared: bool,
}

type Print = [u8; 16];

/// Reads one side: what is made of each row is up to `each`.
struct Reader<'a, F: FnMut(Print, Print, Values) -> Result<(), Failure>> {
    columns: &'a [Column],
    /// Oracle is one of the two: a text of no length is NULL.
    hollow: bool,
    progress: &'a Progress,
    each: F,
}

impl<F: FnMut(Print, Print, Values) -> Result<(), Failure>> Sink for Reader<'_, F> {
    fn columns(&mut self, _: SchemaRef, c: Vec<ColumnInfo>) -> Result<(), Failure> {
        if c.len() == self.columns.len() { Ok(()) } else { Err(Failure::new("not the columns asked for")) }
    }

    fn batch(&mut self, b: RecordBatch) -> Result<Flow, Failure> {
        for r in 0..b.num_rows() {
            let mut values: Values = Vec::with_capacity(self.columns.len());
            let (mut key, mut all) = (Sha256::new(), Sha256::new());
            for (c, a) in self.columns.iter().zip(b.columns()) {
                let v = (!a.is_null(r)).then(|| {
                    let mut s = String::new();
                    format::cell(&mut s, a, r, usize::MAX);
                    s
                });
                let v = v.filter(|v| !(self.hollow && v.is_empty()));
                let into = if c.key { &mut key } else { &mut all };
                if c.key || c.compared {
                    match v.clone().map(|v| plain(v, c.how)) {
                        None => into.update([0]),
                        Some(v) => {
                            into.update([1]);
                            into.update((v.len() as u64).to_le_bytes());
                            into.update(v.as_bytes());
                        }
                    }
                }
                values.push(v);
            }
            let short = |h: Sha256| -> Print { h.finalize()[..16].try_into().expect("it is longer") };
            (self.each)(short(key), short(all), values)?;
        }
        self.progress.step(b.num_rows())?;
        Ok(Flow::More)
    }
}

/// Reads the fingerprints of one side into files.
fn prints(
    s: &mut dyn Session,
    sql: &str,
    columns: &[Column],
    hollow: bool,
    temp: &Path,
    progress: &Progress,
) -> Result<Vec<File>, Failure> {
    let made: std::io::Result<Vec<_>> =
        (0..PARTS).map(|_| temporary(&temp.join("wb-rows")).map(BufWriter::new)).collect();
    let mut files = made?;
    let each = |key: Print, all: Print, _: Values| {
        let f = &mut files[key[0] as usize % PARTS];
        f.write_all(&key)?;
        f.write_all(&all)?;
        Ok(())
    };
    s.run(sql, &mut Reader { columns, hollow, progress, each })?;
    files
        .into_iter()
        .map(|f| {
            let mut f = f.into_inner().map_err(|e| Failure::from(e.into_error()))?;
            f.seek(SeekFrom::Start(0))?;
            Ok(f)
        })
        .collect()
}

fn part(f: File) -> Result<Vec<(Print, Print)>, Failure> {
    let mut all = Vec::with_capacity(f.metadata()?.len() as usize / 32);
    let (mut f, mut one) = (BufReader::new(f), [0; 32]);
    loop {
        match f.read_exact(&mut one) {
            Ok(()) => {
                let half = |r: std::ops::Range<usize>| -> Print { one[r].try_into().expect("16 bytes") };
                all.push((half(0..16), half(16..32)));
            }
            Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(e) => return Err(e.into()),
        }
    }
    all.sort_unstable();
    Ok(all)
}

fn known<'a>(c: &'a Catalog, of: &Of) -> Result<&'a Table, Failure> {
    c.tables
        .iter()
        .find(|t| t.name == of.table && t.schema == of.schema)
        .ok_or_else(|| Failure::new(format!("{} is not among the tables", of.table)))
}

/// What the two have in common, and what only one has.
fn common(
    from: &Table,
    to: &Table,
    ask: &Ask,
    notes: &mut Vec<String>,
) -> Result<Vec<(String, Column)>, String> {
    let named = |all: &[String], n: &str| all.iter().any(|k| k == n);
    let keyed = |c: &TableColumn| if ask.key.is_empty() { c.primary_key } else { named(&ask.key, &c.name) };
    let there = |n: &str| {
        let all = &from.columns;
        all.iter().find(|c| c.name == n).or_else(|| all.iter().find(|c| c.name.eq_ignore_ascii_case(n)))
    };
    let mut out = Vec::new();
    for c in &to.columns {
        let Some(f) = there(&c.name) else {
            if keyed(c) {
                return Err(format!("{} has no column {}: a row is found by it", from.name, c.name));
            }
            notes.push(format!("{} is only in the table to be changed: it is left alone", c.name));
            continue;
        };
        out.push((
            f.name.clone(),
            Column {
                name: c.name.clone(),
                type_name: c.type_name.clone(),
                how: alike(&f.type_name, &c.type_name),
                key: keyed(c),
                compared: !named(&ask.leave, &c.name),
            },
        ));
    }
    for f in &from.columns {
        if !out.iter().any(|(n, _)| *n == f.name) {
            notes.push(format!("{} is not in the table to be changed", f.name));
        }
    }
    if !out.iter().any(|(_, c)| c.key) {
        return Err(format!("{} has no primary key: choose the columns a row is known by", to.name));
    }
    Ok(out)
}

fn select<'a>(syntax: &Syntax, of: &Of, names: impl Iterator<Item = &'a str>) -> String {
    let names: Vec<_> = names.map(|n| syntax.quoted(n)).collect();
    let schema = if of.schema.is_empty() { String::new() } else { format!("{}.", syntax.quoted(&of.schema)) };
    format!("SELECT {} FROM {schema}{}", names.join(", "), syntax.quoted(&of.table))
}

/// The statement that makes a row of `to` like that of `from`.
fn statement(kind: Kind, syntax: &Syntax, of: &Of, columns: &[Column], row: &Row) -> Result<String, String> {
    let table = syntax.path(&of.schema, &of.table);
    let value = |c: &Column, v: &Option<String>| {
        edit::literal(kind, syntax, &c.type_name, v.as_deref()).map_err(|e| format!("{}: {e}", c.name))
    };
    // Only where it still is as it was read.
    let find = |was: &Values, touched: &[usize]| {
        let mut all = Vec::new();
        for (i, c) in columns.iter().enumerate() {
            if c.key || touched.contains(&i) && edit::comparable(kind, &c.type_name) {
                all.push(match &was[i] {
                    None => format!("{} IS NULL", syntax.name(&c.name)),
                    v => format!("{} = {}", syntax.name(&c.name), value(c, v)?),
                });
            }
        }
        Ok::<_, String>(all.join(" AND "))
    };
    Ok(match (&row.from, &row.to) {
        (Some(new), None) => {
            let names: Vec<_> = columns.iter().map(|c| syntax.name(&c.name)).collect();
            let values = columns.iter().zip(new).map(|(c, v)| value(c, v)).collect::<Result<Vec<_>, _>>()?;
            format!("INSERT INTO {table} ({}) VALUES ({})", names.join(", "), values.join(", "))
        }
        (None, Some(old)) => format!("DELETE FROM {table} WHERE {}", find(old, &[])?),
        (Some(new), Some(old)) => {
            let sets = row
                .differ
                .iter()
                .map(|&i| Ok(format!("{} = {}", syntax.name(&columns[i].name), value(&columns[i], &new[i])?)))
                .collect::<Result<Vec<_>, String>>()?;
            format!("UPDATE {table} SET {} WHERE {}", sets.join(", "), find(old, &row.differ)?)
        }
        _ => String::new(),
    })
}

/// Compares them; `temp`: where the files are, gone with the work. The two
/// sessions are read at once: they must be two.
pub fn compare(
    from: &mut dyn Session,
    to: &mut dyn Session,
    ask: &Ask,
    temp: &Path,
    p: &Progress,
) -> Result<Rows, Failure> {
    let (caps, theirs) = (to.caps(), from.caps());
    let kind = caps.design.as_ref().map(|d| d.kind);
    let hollow = [&caps, &theirs].iter().any(|c| c.design.as_ref().is_some_and(|d| d.kind == Kind::Oracle));
    let mut out = Rows::default();
    let (here, there) = (from.catalog()?, to.catalog()?);
    let all = common(known(&here, &ask.from)?, known(&there, &ask.to)?, ask, &mut out.notes);
    let (names, columns): (Vec<String>, Vec<Column>) = all.map_err(Failure::new)?.into_iter().unzip();
    let reads = select(&theirs.syntax, &ask.from, names.iter().map(|n| &**n));
    let has = select(&caps.syntax, &ask.to, columns.iter().map(|c| &*c.name));

    // Of both at once.
    let one = |s: &mut dyn Session, sql: &str| {
        let r = prints(s, sql, &columns, hollow, temp, p);
        if r.is_err() {
            p.stop.store(true, Relaxed); // the other need not go on
        }
        r
    };
    let (a, b) = std::thread::scope(|s| {
        let a = s.spawn(|| one(from, &reads));
        let b = one(to, &has);
        (a.join().unwrap_or_else(|e| std::panic::resume_unwind(e)), b)
    });
    let (a, b) = match (a, b) {
        (Ok(a), Ok(b)) => (a, b),
        // Which of the two it was that failed, not that the other was stopped.
        (Err(x), Err(y)) => return Err(if x.message == "stopped" { y } else { x }),
        (Err(e), _) | (_, Err(e)) => return Err(e),
    };

    let mut differ: HashMap<Print, State> = HashMap::new();
    for (a, b) in a.into_iter().zip(b) {
        let (a, b) = (part(a)?, part(b)?);
        for side in [&a, &b] {
            if side.windows(2).any(|w| w[0].0 == w[1].0) {
                return Err(Failure::new(
                    "more than one row has the same key: choose columns that tell them apart",
                ));
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < a.len() || j < b.len() {
            let order = match (a.get(i), b.get(j)) {
                (Some(x), Some(y)) => x.0.cmp(&y.0),
                (Some(_), None) => std::cmp::Ordering::Less,
                _ => std::cmp::Ordering::Greater,
            };
            let (key, state) = match order {
                std::cmp::Ordering::Less => {
                    out.new += 1;
                    i += 1;
                    (a[i - 1].0, State::New)
                }
                std::cmp::Ordering::Greater => {
                    out.gone += 1;
                    j += 1;
                    (b[j - 1].0, State::Gone)
                }
                std::cmp::Ordering::Equal => {
                    (i, j) = (i + 1, j + 1);
                    if a[i - 1].1 == b[j - 1].1 {
                        out.same += 1;
                        continue;
                    }
                    out.changed += 1;
                    (a[i - 1].0, State::Changed)
                }
            };
            if differ.len() < MOST {
                differ.insert(key, state);
            } else {
                out.more = true;
            }
        }
    }

    out.key = columns.iter().enumerate().filter(|(_, c)| c.key).map(|(i, _)| i).collect();
    if !differ.is_empty() {
        let gather = |s: &mut dyn Session, sql: &str, but: State| {
            let mut got: Vec<(Print, Values)> = Vec::new();
            if differ.values().all(|d| *d == but) {
                return Ok(got);
            }
            let each = |key: Print, _: Print, v: Values| {
                if differ.get(&key).is_some_and(|d| *d != but) {
                    got.push((key, v));
                }
                Ok(())
            };
            s.run(sql, &mut Reader { columns: &columns, hollow, progress: p, each })?;
            Ok::<_, Failure>(got)
        };
        let news = gather(from, &reads, State::Gone)?;
        let mut olds: HashMap<Print, Values> = gather(to, &has, State::New)?.into_iter().collect();
        let mut rows = Vec::new();
        for (key, new) in news {
            let old = olds.remove(&key);
            // Since then they may have become alike, or one of them gone.
            let differ: Vec<usize> = match &old {
                None => Vec::new(),
                Some(old) => (0..columns.len())
                    .filter(|&i| {
                        let of = |v: &Option<String>| v.clone().map(|v| plain(v, columns[i].how));
                        columns[i].compared && !columns[i].key && of(&new[i]) != of(&old[i])
                    })
                    .collect(),
            };
            if old.is_some() && differ.is_empty() {
                continue;
            }
            let state = if old.is_some() { State::Changed } else { State::New };
            rows.push(Row { state, from: Some(new), to: old, differ, sql: String::new() });
        }
        for (key, old) in olds {
            if differ.get(&key) == Some(&State::Gone) {
                rows.push(Row {
                    state: State::Gone,
                    from: None,
                    to: Some(old),
                    differ: vec![],
                    sql: String::new(),
                });
            }
        }
        // Those that go first: what is unique may come back in another row.
        rows.sort_by_key(|r| match r.state {
            State::Gone => 0,
            State::Changed => 1,
            State::New => 2,
        });
        let mut wrong = None;
        for r in &mut rows {
            match kind.map(|k| statement(k, &caps.syntax, &ask.to, &columns, r)) {
                Some(Ok(sql)) => r.sql = sql,
                Some(Err(e)) => wrong = Some(e),
                None => wrong = Some("this database’s way to write values is not known".into()),
            }
        }
        out.notes.extend(wrong.map(|e| format!("Not every row can be made alike from here: {e}")));
        out.rows = rows;
    }
    out.columns = columns.into_iter().map(|c| c.name).collect();
    Ok(out)
}

/// Runs the statements of [`Row::sql`] on a session of its own: all of them or
/// none, and none when a row is not found as it was.
pub fn apply(s: &mut dyn Session, all: &[String], p: &Progress) -> Result<(), String> {
    let kind = s.caps().design.map(|d| d.kind).ok_or("rows cannot be changed in this database from here")?;
    p.of.store(all.len() as u64, Relaxed);
    edit::apply(Some(kind), false, all, &mut |sql| {
        let begins = sql == "BEGIN";
        let sql = if begins && kind == Kind::Sqlserver { "BEGIN TRANSACTION" } else { sql };
        let done = s.run(sql, &mut Nowhere).map_err(|e| e.message)?;
        if !begins && !matches!(sql, "COMMIT" | "ROLLBACK") {
            p.step(1).map_err(|e| e.to_string())?;
        }
        Ok(done.count)
    })
}

struct Nowhere;

impl Sink for Nowhere {
    fn columns(&mut self, _: SchemaRef, _: Vec<ColumnInfo>) -> Result<(), Failure> {
        Ok(())
    }
    fn batch(&mut self, _: RecordBatch) -> Result<Flow, Failure> {
        Ok(Flow::More)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_value_written_differently() {
        let same = |a: &str, b: &str, x: &str, y: &str| {
            let how = alike(a, b);
            plain(x.into(), how) == plain(y.into(), how)
        };
        assert!(same("numeric(10,2)", "decimal(12,4)", "12.30", "12.3000"));
        assert!(same("numeric", "numeric", "1200", "1.2E+3"));
        assert!(same("numeric", "integer", "-0.0", "0"));
        assert!(!same("numeric", "numeric", "12.3", "123"));
        assert!(!same("numeric", "numeric", "9007199254740993", "9007199254740992"));
        assert!(same("double precision", "double", "0.1", "1e-1"));
        assert!(same("real", "double precision", "0.1", "0.10000000149011612"));
        assert!(same("boolean", "tinyint(1)", "true", "1"));
        assert!(same("timestamp", "datetime", "2026-01-02 00:00:00", "2026-01-02 00:00:00.000"));
        assert!(same("timestamptz", "datetime", "2026-01-02 10:00:00.5+00", "2026-01-02 10:00:00.500"));
        assert!(same("date", "timestamp", "2026-01-10", "2026-01-10 00:00:00"));
        assert!(!same("timestamp", "timestamp", "2026-01-10 10:00:00", "2026-01-10 01:00:00"));
        assert!(same("jsonb", "json", "{\"a\": 1}", "{\"a\":1}"));
        assert!(same("uuid", "char(36)", "A0", "a0"));
        assert!(same("char(4)", "text", "ab  ", "ab"));
        assert!(!same("text", "text", "ab ", "ab"));
        assert!(!same("text", "text", "1.0", "1"));
    }
}
