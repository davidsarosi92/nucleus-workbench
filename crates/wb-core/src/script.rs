// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! SQL files: rows as `INSERT`s in each database's own literals, a schema
//! with its rows as one script, and scripts of any size run.

use std::collections::HashMap;
use std::fs::File;
use std::io::{self, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering::Relaxed;

use arrow_array::cast::AsArray;
use arrow_array::{Array, ArrayRef, RecordBatch};
use arrow_schema::{DataType, SchemaRef};
use flate2::Compression;
use flate2::read::MultiGzDecoder;
use flate2::write::GzEncoder;
use serde::{Deserialize, Serialize};

use crate::design::{self, Kind, TableDesign, texts};
use crate::driver::*;
use crate::format;
use crate::migrate;
use crate::sort::Progress;
use crate::sql::{self, Plain, Syntax};
use crate::store::{ColumnInfo, lock};

impl Kind {
    pub fn syntax(self) -> Syntax {
        crate::jdbc::profiles()
            .into_iter()
            .find(|p| p.design == Some(self))
            .map(|p| p.syntax)
            .unwrap_or_default()
    }

    /// `CREATE TABLE IF NOT EXISTS` in every version still in use.
    pub fn if_not_exists(self) -> bool {
        !matches!(self, Self::Sqlserver | Self::Oracle)
    }

    /// Rows of one `INSERT`.
    fn rows(self) -> usize {
        match self {
            Self::Oracle => 1,
            Self::Sqlserver => 150,
            _ => 1000,
        }
    }
}

/// The type for a column that is `from` in some database.
pub fn type_in(kind: Kind, from: &str) -> String {
    let (t, _) = migrate::type_for(from, if kind == Kind::Nucleus { kind } else { Kind::Postgres });
    if matches!(kind, Kind::Nucleus | Kind::Postgres) {
        return t;
    }
    let base = t.split('(').next().unwrap_or(&t);
    let i = match kind {
        Kind::Sqlserver => 1,
        Kind::Oracle => 2,
        _ => 0,
    };
    let known = match base {
        _ if t.ends_with("[]") => ["longtext", "nvarchar(max)", "CLOB"],
        "smallint" => ["smallint", "smallint", "NUMBER(5)"],
        "integer" => ["int", "int", "NUMBER(10)"],
        "bigint" => ["bigint", "bigint", "NUMBER(19)"],
        "real" => ["float", "real", "BINARY_FLOAT"],
        "double precision" => ["double", "float", "BINARY_DOUBLE"],
        "numeric" => match t.find('(') {
            Some(at) => return format!("{}{}", ["decimal", "decimal", "NUMBER"][i], &t[at..]),
            None => ["decimal(65,30)", "decimal(38,10)", "NUMBER"],
        },
        "boolean" => ["tinyint(1)", "bit", "NUMBER(1)"],
        "date" => ["date", "date", "DATE"],
        "time" => ["time(6)", "time", "VARCHAR2(20)"],
        "timestamp" => ["datetime(6)", "datetime2", "TIMESTAMP"],
        "timestamptz" => ["datetime(6)", "datetimeoffset", "TIMESTAMP WITH TIME ZONE"],
        "bytea" => ["longblob", "varbinary(max)", "BLOB"],
        "uuid" => ["char(36)", "uniqueidentifier", "CHAR(36)"],
        "json" | "jsonb" => ["json", "nvarchar(max)", "CLOB"],
        _ => ["longtext", "nvarchar(max)", "CLOB"],
    };
    known[i].into()
}

/// A text another program reads back whole.
pub(crate) fn text(out: &mut String, kind: Kind, s: &str) {
    let quoted = |out: &mut String, s: &str| {
        out.push('\'');
        out.push_str(&s.replace('\'', "''"));
        out.push('\'');
    };
    match kind {
        Kind::Mysql | Kind::Mariadb => quoted(out, &s.replace('\\', "\\\\")),
        Kind::Sqlserver => {
            out.push('N');
            // A backslash at a line's end would be taken out with the line's end.
            let s = s.replace('\'', "''").replace("\\\n", "\\'+N'\n").replace("\\\r\n", "\\'+N'\r\n");
            out.push('\'');
            out.push_str(&s);
            out.push('\'');
        }
        // A literal has at most 4000 bytes there.
        Kind::Oracle if s.len() > 4000 => {
            let mut rest = s;
            while !rest.is_empty() {
                let mut end = rest.len().min(3000);
                while !rest.is_char_boundary(end) {
                    end -= 1;
                }
                if rest.len() < s.len() {
                    out.push_str("||");
                }
                out.push_str("TO_CLOB(");
                quoted(out, &rest[..end]);
                out.push(')');
                rest = &rest[end..];
            }
        }
        _ => quoted(out, s),
    }
}

/// The value at `row`, as `kind` reads it.
fn literal(
    out: &mut String,
    kind: Kind,
    c: &ColumnInfo,
    a: &ArrayRef,
    row: usize,
    cell: &mut String,
) -> Result<(), String> {
    if a.is_null(row) {
        out.push_str("NULL");
        return Ok(());
    }
    let plain = matches!(kind, Kind::Nucleus | Kind::Postgres);
    if let DataType::Boolean = a.data_type() {
        let yes = a.as_boolean().value(row);
        out.push_str(match (plain, yes) {
            (true, true) => "TRUE",
            (true, false) => "FALSE",
            (false, true) => "1",
            (false, false) => "0",
        });
        return Ok(());
    }
    cell.clear();
    format::cell(cell, a, row, usize::MAX);
    if let DataType::Binary = a.data_type() {
        let hex = &cell[2..];
        match kind {
            Kind::Nucleus | Kind::Postgres => *out += &format!("'\\x{hex}'"),
            Kind::Mysql | Kind::Mariadb => *out += &format!("X'{hex}'"),
            Kind::Sqlserver => *out += &format!("0x{hex}"),
            Kind::Oracle if hex.len() > 4000 => {
                return Err(format!("{}: over 2000 bytes, which Oracle takes in no literal", c.name));
            }
            Kind::Oracle => *out += &format!("HEXTORAW('{hex}')"),
        }
        return Ok(());
    }
    if cell.starts_with('<') && !matches!(a.data_type(), DataType::Utf8) {
        return Err(format!("{}: a type that cannot be written as SQL yet ({})", c.name, a.data_type()));
    }
    let number = c.numeric || a.data_type().is_numeric();
    if number
        && cell.bytes().any(|b| b.is_ascii_digit())
        && cell.bytes().all(|b| b.is_ascii_digit() || matches!(b, b'.' | b'-' | b'+' | b'e' | b'E'))
    {
        out.push_str(cell);
        return Ok(());
    }
    let ty = c.type_name.to_ascii_lowercase();
    let stamp = matches!(a.data_type(), DataType::Timestamp(..))
        || ty.starts_with("timestamp")
        || ty.starts_with("datetime")
        || ty == "smalldatetime";
    let date = matches!(a.data_type(), DataType::Date32) || ty == "date";
    let zoned = matches!(a.data_type(), DataType::Timestamp(_, Some(_)));
    match kind {
        Kind::Oracle if stamp || (date && cell.len() > 10) => {
            let t = if zoned { cell.replace("+00", " +00:00") } else { cell.clone() };
            *out += &format!("TIMESTAMP '{t}'");
        }
        Kind::Oracle if date => *out += &format!("DATE '{cell}'"),
        // With a `T` no setting reads it as another day.
        Kind::Sqlserver if stamp => {
            let t = if zoned { cell.replace("+00", "+00:00") } else { cell.clone() };
            let t = if ty.starts_with("datetimeoffset") { t } else { t.replacen(' ', "T", 1) };
            *out += &format!("'{t}'");
        }
        Kind::Mysql | Kind::Mariadb if zoned => *out += &format!("'{}'", cell.trim_end_matches("+00")),
        _ => text(out, kind, cell),
    }
    Ok(())
}

/// Rows as statements, some at a time.
pub struct Inserts {
    kind: Kind,
    head: String,
    newline: &'static str,
    rows: usize,
    begun: usize,
    /// What is written so far: to be taken now and then.
    pub sql: String,
    cell: String,
}

impl Inserts {
    /// `columns`: listed, or left to the table's own order.
    pub fn new(kind: Kind, table: &str, columns: Option<&str>, newline: &'static str) -> Self {
        let list = columns.map(|c| format!(" ({c})")).unwrap_or_default();
        Self {
            kind,
            head: format!("INSERT INTO {table}{list} VALUES{newline}"),
            newline,
            rows: 0,
            begun: 0,
            sql: String::new(),
            cell: String::new(),
        }
    }

    pub fn row(&mut self, columns: &[ColumnInfo], b: &RecordBatch, r: usize) -> Result<(), String> {
        if self.rows == 0 {
            self.begun = self.sql.len();
            self.sql.push_str(&self.head);
        } else {
            self.sql.push(',');
            self.sql.push_str(self.newline);
        }
        for (i, c) in columns.iter().enumerate() {
            self.sql.push_str(if i == 0 { "(" } else { ", " });
            literal(&mut self.sql, self.kind, c, b.column(i), r, &mut self.cell)?;
        }
        self.sql.push(')');
        self.rows += 1;
        if self.rows == self.kind.rows() || self.sql.len() - self.begun > 1 << 18 {
            self.end();
        }
        Ok(())
    }

    pub fn take(&mut self) -> String {
        self.begun = 0;
        std::mem::take(&mut self.sql)
    }

    pub fn end(&mut self) {
        if self.rows > 0 {
            self.rows = 0;
            self.sql.push(';');
            self.sql.push_str(self.newline);
        }
    }
}

/// A page as statements a driver takes, one by one.
pub(crate) fn inserts(
    kind: Kind,
    table: &str,
    columns: &str,
    infos: &[ColumnInfo],
    page: &RecordBatch,
) -> Result<Vec<String>, String> {
    if kind == Kind::Oracle {
        return oracle(table, columns, infos, page);
    }
    let mut one = Inserts::new(kind, table, Some(columns), " ");
    let mut out = Vec::new();
    for r in 0..page.num_rows() {
        one.row(infos, page, r)?;
        if r + 1 == page.num_rows() {
            one.end();
        }
        if one.rows == 0 {
            out.push(one.take().trim_end().trim_end_matches(';').into());
        }
    }
    Ok(out)
}

/// Its `VALUES` took a single row up to version 21: many go as a query.
fn oracle(
    table: &str,
    columns: &str,
    infos: &[ColumnInfo],
    page: &RecordBatch,
) -> Result<Vec<String>, String> {
    let head = format!("INSERT INTO {table} ({columns}) ");
    let (mut out, mut sql, mut n) = (Vec::new(), String::new(), 0);
    let (mut row, mut cell) = (String::new(), String::new());
    for r in 0..page.num_rows() {
        row.clear();
        let mut long = false;
        for (i, c) in infos.iter().enumerate() {
            if i > 0 {
                row.push_str(", ");
            }
            let at = row.len();
            literal(&mut row, Kind::Oracle, c, page.column(i), r, &mut cell)?;
            long |= row[at..].starts_with("TO_CLOB(");
        }
        if long {
            // No type a short text of the same column could stand beside.
            out.push(format!("{head}VALUES ({row})"));
            continue;
        }
        sql += if n == 0 { &head } else { " UNION ALL " };
        sql += &format!("SELECT {row} FROM dual");
        n += 1;
        if n == 60 || sql.len() > 1 << 17 {
            out.push(std::mem::take(&mut sql));
            n = 0;
        }
    }
    if n > 0 {
        out.push(sql);
    }
    Ok(out)
}

/// A name the user wrote, `schema.table` too, as `kind` keeps it.
pub fn table_name(kind: Kind, name: &str) -> String {
    let syntax = kind.syntax();
    name.split('.')
        .map(|p| column_name(&syntax, p.trim().trim_matches(['"', '`', '[', ']'])))
        .collect::<Vec<_>>()
        .join(".")
}

/// Lower-case names become the capitals Oracle makes of them.
pub fn column_name(syntax: &Syntax, name: &str) -> String {
    let lower = name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
    if syntax.plain == Plain::Upper && lower {
        syntax.name(&name.to_ascii_uppercase())
    } else {
        syntax.name(name)
    }
}

// ---------------------------------------------------------------- backup

/// What of the tables is meant.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum What {
    #[default]
    All,
    Structure,
    Rows,
}

/// What the file itself does with a table that is there already.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum There {
    /// `CREATE TABLE`: it fails.
    #[default]
    Fail,
    /// Made only if it is not there.
    Keep,
    /// Dropped, and made again.
    Replace,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Choice {
    /// None: the session's own, unnamed in the file, so that it can be
    /// loaded into any.
    pub schemas: Vec<String>,
    /// By schema (empty: the session's own) and name; all if not said.
    pub tables: Option<Vec<(String, String)>>,
    pub what: What,
    pub there: There,
    /// Also without a name that ends in `.gz`.
    pub packed: bool,
}

#[derive(Debug, Default, Serialize)]
pub struct Backup {
    pub tables: usize,
    pub rows: u64,
    pub bytes: u64,
    /// What is not in it, or not as it was.
    pub notes: Vec<String>,
}

/// A table as the head of a backup tells it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Told {
    pub schema: String,
    pub name: String,
    pub rows: Option<u64>,
    /// Name, type and whether it may be NULL.
    pub columns: Vec<(String, String, bool)>,
}

/// The head of a backup.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct About {
    pub kind: String,
    pub what: What,
    pub there: There,
    /// Named in the file; none: it goes where it is loaded.
    pub schemas: Vec<String>,
    pub tables: Vec<Told>,
    /// By schema and name.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub views: Vec<(String, String)>,
}

/// What a statement of a backup is for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Part {
    #[default]
    Setup,
    Schema,
    Drop,
    Type,
    Sequence,
    Table,
    Rows,
    Index,
    Key,
    Number,
    Other,
    /// A view and what is of it, by its name.
    View,
}

/// Written before the statements it is about, as a comment.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Tag {
    part: Part,
    #[serde(skip_serializing_if = "String::is_empty")]
    schema: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    table: String,
    /// The other table of a relation.
    #[serde(skip_serializing_if = "Option::is_none")]
    to: Option<(String, String)>,
    /// The type's name.
    #[serde(skip_serializing_if = "String::is_empty")]
    name: String,
}

#[derive(Clone, Debug)]
struct Piece {
    tag: Tag,
    sql: String,
}

fn piece(part: Part, table: &str, sql: impl Into<String>) -> Piece {
    Piece { tag: Tag { part, table: table.into(), ..Tag::default() }, sql: sql.into() }
}

enum Out {
    Plain(BufWriter<File>),
    Packed(Box<GzEncoder<BufWriter<File>>>),
}

struct Counted {
    out: Out,
    syntax: Syntax,
    last: Option<Tag>,
}

impl Counted {
    fn put(&mut self, s: &str) -> Result<(), Failure> {
        match &mut self.out {
            Out::Plain(f) => f.write_all(s.as_bytes()),
            Out::Packed(f) => f.write_all(s.as_bytes()),
        }
        .map_err(|e| Failure::new(e.to_string()))
    }

    fn tag(&mut self, t: &Tag) -> Result<(), Failure> {
        if self.last.as_ref() != Some(t) {
            let json = serde_json::to_string(t).map_err(|e| Failure::new(e.to_string()))?;
            self.put(&format!("\n{TAG}{json}\n"))?;
            self.last = Some(t.clone());
        }
        Ok(())
    }

    fn statement(&mut self, s: &str) -> Result<(), Failure> {
        let s = s.trim_end();
        if self.syntax.blocks && sql::block(s, &self.syntax) {
            self.put(s)?;
            // SQL Server's own tools want another word for it.
            return self.put(if self.syntax.quotes == "[]" { "\nGO\n" } else { "\n/\n" });
        }
        self.put(s.trim_end_matches(';'))?;
        self.put(";\n")
    }

    fn piece(&mut self, p: &Piece) -> Result<(), Failure> {
        self.tag(&p.tag)?;
        self.statement(&p.sql)
    }

    /// To the disk; how large it is.
    fn finish(self) -> io::Result<u64> {
        let f = match self.out {
            Out::Plain(f) => f,
            Out::Packed(f) => f.finish()?,
        };
        let f = f.into_inner().map_err(|e| e.into_error())?;
        f.sync_all()?;
        Ok(f.metadata()?.len())
    }
}

struct Rows<'a> {
    out: &'a mut Counted,
    inserts: Inserts,
    columns: Vec<ColumnInfo>,
    rows: u64,
    progress: &'a Progress,
}

impl Sink for Rows<'_> {
    fn columns(&mut self, _: SchemaRef, c: Vec<ColumnInfo>) -> Result<(), Failure> {
        self.columns = c;
        Ok(())
    }
    fn batch(&mut self, b: RecordBatch) -> Result<Flow, Failure> {
        for r in 0..b.num_rows() {
            self.inserts.row(&self.columns, &b, r).map_err(Failure::new)?;
            if self.inserts.sql.len() > 1 << 19 {
                self.out.put(&self.inserts.take())?;
            }
        }
        self.rows += b.num_rows() as u64;
        self.progress.step(b.num_rows()).map_err(|e| Failure::new(e.to_string()))?;
        Ok(Flow::More)
    }
}

/// What is written around the rows.
#[derive(Default)]
struct Around {
    before: Vec<Piece>,
    after: Vec<Piece>,
    notes: Vec<String>,
}

fn quoted_text(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

/// Notes what a database has besides tables: `kinds` are counts by name.
fn left_out(s: &mut dyn Session, sql: &str, notes: &mut Vec<String>) {
    for r in texts(s, sql).unwrap_or_default() {
        if r[1] != "0" && !r[1].is_empty() {
            notes.push(format!("not in the backup: {} {}", r[1], r[0]));
        }
    }
}

/// `CREATE … name` as `CREATE … IF NOT EXISTS name`.
/// Those of the schema in use, a type of its own without the schema's name,
/// as PostgreSQL tells it anyway.
fn tables_here(s: &mut dyn Session, kind: Kind) -> Result<Vec<TableDesign>, Failure> {
    let mut all = design::read(s, kind)?;
    if kind == Kind::Nucleus && design::several(s) {
        let (here, syntax) = (texts(s, "SELECT current_schema()")?.concat().concat(), s.caps().syntax);
        for c in all.iter_mut().flat_map(|t| &mut t.columns) {
            c.type_name = without(&c.type_name, &here, &syntax);
        }
    }
    Ok(all)
}

/// nucleus's own words with `schema.` taken off: what is loaded into any
/// schema names none.
fn without(text: &str, schema: &str, syntax: &Syntax) -> String {
    use crate::sql::Kind as T;
    let tokens = crate::sql::tokens_in(text, syntax);
    let word = |i: usize| tokens.get(i).map_or("", |t| &text[t.span.clone()]);
    let written = syntax.name(schema);
    let (mut out, mut at) = (String::new(), 0);
    for (i, t) in tokens.iter().enumerate() {
        let w = word(i);
        if matches!(t.kind, T::Word | T::Quoted)
            && w == written
            && word(i + 1) == "."
            && (i == 0 || word(i - 1) != ".")
        {
            out.push_str(&text[at..t.span.start]);
            at = tokens[i + 1].span.end;
        } else if t.kind == T::Text
            && i > 1
            && word(i - 1) == "("
            && word(i - 2).eq_ignore_ascii_case("nextval")
        {
            let Some(rest) = w.strip_prefix(&format!("'{written}.")) else { continue };
            out.push_str(&text[at..t.span.start]);
            out.push('\'');
            out.push_str(rest);
            at = t.span.end;
        }
    }
    out + &text[at..]
}

fn if_not_there(sql: &str) -> String {
    for word in ["TABLE ", "INDEX ", "SEQUENCE ", "MATERIALIZED VIEW "] {
        let at = sql.find(word).map(|i| i + word.len());
        if let Some(at) = at
            && ["CREATE ", "CREATE UNIQUE "].contains(&&sql[..at - word.len()])
        {
            return format!("{}IF NOT EXISTS {}", &sql[..at], &sql[at..]);
        }
    }
    sql.into()
}

/// A statement of Oracle's that may fail with these.
fn unless(sql: &str, codes: &str) -> String {
    format!(
        "BEGIN\n  EXECUTE IMMEDIATE {};\nEXCEPTION WHEN OTHERS THEN\n  IF SQLCODE NOT IN ({codes}) THEN RAISE; END IF;\nEND;",
        quoted_text(sql.trim_end().trim_end_matches(';'))
    )
}

fn object(syntax: &Syntax, name: &str) -> String {
    format!("N{}", quoted_text(&syntax.quoted(name)))
}

/// The statements that make what `p` makes only if it is not there; `key`:
/// the relation's or index's name.
fn kept(kind: Kind, syntax: &Syntax, p: Piece, name: &str) -> Vec<Piece> {
    let table = p.tag.table.clone();
    let creates = p.sql.starts_with("CREATE ");
    let sql = match (kind, p.tag.part) {
        (Kind::Mysql | Kind::Mariadb, _) | (Kind::Nucleus | Kind::Postgres, Part::Table | Part::Index) => {
            if_not_there(&p.sql)
        }
        (Kind::Nucleus, Part::Key) => {
            let drop = format!(
                "ALTER TABLE {} DROP CONSTRAINT IF EXISTS {}",
                syntax.name(&table),
                syntax.name(name)
            );
            return vec![Piece { sql: drop, ..p.clone() }, p];
        }
        (Kind::Postgres, Part::Key) => format!(
            "DO $wb$ BEGIN {}; EXCEPTION WHEN duplicate_object THEN NULL; END $wb$",
            p.sql.trim_end().trim_end_matches(';')
        ),
        (Kind::Sqlserver, Part::Table) if creates => {
            format!("IF OBJECT_ID({}, N'U') IS NULL {}", object(syntax, &table), p.sql)
        }
        (Kind::Sqlserver, Part::Index) if creates => format!(
            "IF NOT EXISTS (SELECT 1 FROM sys.indexes WHERE name = N{} AND object_id = OBJECT_ID({})) {}",
            quoted_text(name),
            object(syntax, &table),
            p.sql
        ),
        (Kind::Sqlserver, Part::Key) => {
            format!("IF OBJECT_ID({}, N'F') IS NULL {}", object(syntax, name), p.sql)
        }
        // A comment that is there already.
        (Kind::Sqlserver, _) => format!(
            "BEGIN TRY {}; END TRY BEGIN CATCH IF ERROR_NUMBER() NOT IN (15233, 2714) THROW; END CATCH",
            p.sql.trim_end().trim_end_matches(';')
        ),
        (Kind::Oracle, Part::Table | Part::Index) if creates => unless(&p.sql, "-955, -1408"),
        (Kind::Oracle, Part::Key) => unless(&p.sql, "-2275, -2264"),
        _ => p.sql.clone(),
    };
    vec![Piece { sql, ..p }]
}

/// The statements that drop the tables if they are there.
fn dropped(kind: Kind, syntax: &Syntax, all: &[TableDesign]) -> Vec<Piece> {
    let mut out = Vec::new();
    if kind == Kind::Sqlserver {
        for t in all {
            for k in &t.foreign_keys {
                let sql = format!(
                    "IF OBJECT_ID({}, N'F') IS NOT NULL ALTER TABLE {} DROP CONSTRAINT {}",
                    object(syntax, &k.name),
                    syntax.name(&t.name),
                    syntax.name(&k.name)
                );
                out.push(piece(Part::Drop, &t.name, sql));
            }
        }
    }
    for t in all {
        let n = syntax.name(&t.name);
        let sql = match kind {
            Kind::Nucleus | Kind::Postgres => format!("DROP TABLE IF EXISTS {n} CASCADE"),
            Kind::Oracle => unless(&format!("DROP TABLE {n} CASCADE CONSTRAINTS PURGE"), "-942"),
            _ => format!("DROP TABLE IF EXISTS {n}"),
        };
        out.push(piece(Part::Drop, &t.name, sql));
    }
    out
}

/// Those that are referred to first, so that rows can be added to tables
/// whose relations are there already.
fn in_order(all: Vec<TableDesign>) -> Vec<TableDesign> {
    fn visit(i: usize, all: &[TableDesign], seen: &mut [bool], out: &mut Vec<usize>) {
        if std::mem::replace(&mut seen[i], true) {
            return;
        }
        for k in all[i].foreign_keys.iter().filter(|k| k.to_schema.is_empty()) {
            if let Some(j) = all.iter().position(|t| t.name == k.to) {
                visit(j, all, seen, out);
            }
        }
        out.push(i);
    }
    let (mut seen, mut out) = (vec![false; all.len()], Vec::new());
    for i in 0..all.len() {
        visit(i, &all, &mut seen, &mut out);
    }
    let mut all: Vec<_> = all.into_iter().map(Some).collect();
    out.into_iter().filter_map(|i| all[i].take()).collect()
}

/// `all` are the chosen tables; `has` tells whether another is among them.
fn around(
    s: &mut dyn Session,
    kind: Kind,
    syntax: &Syntax,
    all: &[TableDesign],
    there: There,
    has: &dyn Fn(&str, &str) -> bool,
) -> Result<Around, Failure> {
    let mut a = Around::default();
    let keep = there == There::Keep;
    let guard = |p: Piece, name: &str| if keep { kept(kind, syntax, p, name) } else { vec![p] };
    if there == There::Replace {
        a.before = dropped(kind, syntax, all);
    }
    let lost = |t: &str, name: &str, to: &str| {
        format!("left out: the relation {name} of {t}, as {to} is not in the backup")
    };
    match kind {
        Kind::Nucleus => {
            // Its own words for everything it has, in an order that replays.
            let several = design::several(s);
            let own =
                if several { "WHERE schema_name = current_schema() AND kind <> 'foreign key'" } else { "" };
            let mut words = texts(
                s,
                &format!(
                    "SELECT kind, definition, name, table_name FROM nc_catalog.definitions {own} ORDER BY position"
                ),
            )?;
            if several {
                let here = texts(s, "SELECT current_schema()")?.concat().concat();
                for r in texts(
                    s,
                    "SELECT table_name, name, definition FROM nc_catalog.constraints \
                     WHERE kind = 'foreign key' AND schema_name = current_schema() ORDER BY table_name, name",
                )? {
                    let sql = format!(
                        "ALTER TABLE {} ADD CONSTRAINT {} {}",
                        syntax.name(&r[0]),
                        syntax.name(&r[1]),
                        r[2]
                    );
                    words.push(vec!["foreign key".into(), sql, r[1].clone(), r[0].clone()]);
                }
                for r in &mut words {
                    r[1] = without(&r[1], &here, syntax);
                }
            }
            // Views are of the schema: only with all of its tables.
            let views: Vec<(String, bool)> = words
                .iter()
                .filter(|r| r[0].ends_with("view"))
                .map(|r| (r[2].clone(), r[0] != "view"))
                .collect();
            let whole = !views.is_empty() && design::names(s, kind)?.len() == all.len();
            if !whole {
                let left = |(v, _): &(String, bool)| {
                    format!("left out: the view {v}, as not all tables are in the backup")
                };
                a.notes.extend(views.iter().map(left));
            } else if there == There::Replace {
                let drop = |(v, kept): &(String, bool)| {
                    let what = if *kept { "MATERIALIZED VIEW" } else { "VIEW" };
                    piece(Part::Drop, "", format!("DROP {what} IF EXISTS {}", syntax.name(v)))
                };
                // What reads goes before what it reads from.
                a.before.splice(0..0, views.iter().rev().map(drop));
            }
            let mut types = Vec::new();
            for r in words {
                let (sql, name, table) = (r[1].clone(), &*r[2], &*r[3]);
                let own = all.iter().find(|t| t.name == table);
                if r[0] == "view" {
                    if whole {
                        // Loaded here it is passed over where there is one.
                        let sql =
                            if keep { sql.replacen("CREATE VIEW", "CREATE OR REPLACE VIEW", 1) } else { sql };
                        let mut p = piece(Part::View, "", sql);
                        p.tag.name = name.into();
                        a.after.push(p);
                    }
                    continue;
                }
                if whole && views.iter().any(|(v, _)| v == table) {
                    let mut p = piece(Part::View, "", if_not_there(&sql));
                    p.tag.name = table.into();
                    a.after.push(p);
                    continue;
                }
                if !table.is_empty() && own.is_none() {
                    continue;
                }
                match &*r[0] {
                    "table" => a.before.extend(guard(piece(Part::Table, table, sql), name)),
                    "sequence" => a.before.push(piece(Part::Sequence, "", if_not_there(&sql))),
                    "type" => {
                        if there == There::Replace {
                            let drop = format!("DROP TYPE IF EXISTS {}", syntax.name(name));
                            types.push(piece(Part::Drop, "", drop));
                        }
                        let mut p = piece(Part::Type, "", sql);
                        p.tag.name = name.into();
                        a.before.push(p);
                    }
                    "index" => a.after.extend(guard(piece(Part::Index, table, sql), name)),
                    "foreign key" => {
                        let (place, to) = own
                            .and_then(|t| t.foreign_keys.iter().find(|k| k.name == name))
                            .map_or(Default::default(), |k| (k.to_schema.clone(), k.to.clone()));
                        if has(&place, &to) {
                            let mut p = piece(Part::Key, table, sql);
                            p.tag.to = Some((place, to));
                            a.after.extend(guard(p, name));
                        } else {
                            a.notes.push(lost(table, name, &to));
                        }
                    }
                    // One that rows from before it may not meet.
                    "constraint" => {
                        for mut p in guard(piece(Part::Key, table, sql), name) {
                            p.tag.part = Part::Other;
                            a.after.push(p);
                        }
                    }
                    _ => a.after.push(piece(Part::Other, table, sql)),
                }
            }
            if keep && a.before.iter().any(|p| p.tag.part == Part::Type) {
                a.notes.push(
                    "nucleus cannot make a type only if it is not there: run by itself a second time \
                     the file stops at the types; loaded here it does not"
                        .into(),
                );
            }
            // After the tables that use them.
            let at = a.before.iter().rposition(|p| p.tag.part == Part::Drop).map_or(0, |i| i + 1);
            a.before.splice(at..at, types);
            let own = if several { " AND schema_name = current_schema()" } else { "" };
            for r in texts(
                s,
                &format!(
                    "SELECT name, last_value, increment_by, owned_by FROM nc_catalog.sequences \
                     WHERE last_value IS NOT NULL{own}"
                ),
            )? {
                // Its table and column, after a schema perhaps.
                let of = r[3].rsplit('.').nth(1).unwrap_or("").trim_matches('"');
                if !of.is_empty() && all.iter().all(|t| t.name != of) {
                    continue;
                }
                // One value, whatever schemas have one of that name.
                let (most, far) = if r[2].starts_with('-') { ("LEAST", "min") } else { ("GREATEST", "max") };
                let sql = format!(
                    "SELECT setval({}, {most}({}, coalesce((SELECT {far}(last_value) FROM nc_catalog.sequences WHERE name = {}{own}), {})), true)",
                    quoted_text(&syntax.name(&r[0])),
                    r[1],
                    quoted_text(&r[0]),
                    r[1]
                );
                a.after.push(piece(Part::Number, of, sql));
            }
        }
        Kind::Mysql | Kind::Mariadb => {
            for t in all {
                let r = texts(s, &format!("SHOW CREATE TABLE {}", syntax.quoted(&t.name)))?;
                let sql = r.into_iter().next().and_then(|r| r.into_iter().nth(1)).unwrap_or_default();
                a.before.extend(guard(piece(Part::Table, &t.name, sql), ""));
                for k in t.foreign_keys.iter().filter(|k| !has(&k.to_schema, &k.to)) {
                    a.notes.push(format!(
                        "{} refers to {}, which is not in the backup: it has to be there for new rows",
                        t.name, k.to
                    ));
                }
            }
            left_out(
                s,
                "SELECT 'views', COUNT(*) FROM information_schema.VIEWS WHERE TABLE_SCHEMA = DATABASE() \
                 UNION ALL SELECT 'procedures and functions', COUNT(*) FROM information_schema.ROUTINES WHERE ROUTINE_SCHEMA = DATABASE() \
                 UNION ALL SELECT 'triggers', COUNT(*) FROM information_schema.TRIGGERS WHERE TRIGGER_SCHEMA = DATABASE()",
                &mut a.notes,
            );
        }
        _ => {
            if kind == Kind::Postgres {
                postgres(s, &mut a, all, &guard)?;
            }
            let mut keys = Vec::new();
            for t in all {
                let mut bare = t.clone();
                bare.indexes.retain(|i| i.constraint);
                bare.foreign_keys.clear();
                let mut whole = t.clone();
                whole.indexes.retain(|i| {
                    if i.special && kind != Kind::Postgres {
                        a.notes.push(format!("not in the backup: the index {} of {}", i.name, t.name));
                    }
                    !i.special
                });
                whole.foreign_keys.clear();
                // Rows that do not meet it are there: it comes after them.
                bare.checks.retain(|c| !c.unchecked);
                let made = design::script(kind, syntax, all, None, Some(&bare)).map_err(Failure::new)?;
                for sql in made.statements {
                    a.before.extend(guard(piece(Part::Table, &t.name, sql), &t.name));
                }
                // One by one: each has a name that may be there already.
                let mut so_far = bare.clone();
                for i in whole.indexes.iter_mut().filter(|i| !i.constraint) {
                    i.was = None;
                    let mut next = so_far.clone();
                    next.indexes.push(i.clone());
                    let r = design::script(kind, syntax, all, Some(&so_far), Some(&next));
                    for sql in r.map_err(Failure::new)?.statements {
                        a.after.extend(guard(piece(Part::Index, &t.name, sql), &i.name));
                    }
                    i.was = Some(i.name.clone());
                    so_far.indexes.push(i.clone());
                }
                for c in t.checks.iter().filter(|c| c.unchecked) {
                    let mut next = bare.clone();
                    next.checks.push(design::Check { was: None, ..c.clone() });
                    let r = design::script(kind, syntax, all, Some(&bare), Some(&next));
                    for sql in r.map_err(Failure::new)?.statements {
                        for mut p in guard(piece(Part::Key, &t.name, sql), &c.name) {
                            p.tag.part = Part::Other;
                            a.after.push(p);
                        }
                    }
                }
                for k in &t.foreign_keys {
                    if !has(&k.to_schema, &k.to) {
                        a.notes.push(lost(&t.name, &k.name, &k.to));
                        continue;
                    }
                    let mut next = bare.clone();
                    next.foreign_keys.push(design::Reference { was: None, ..k.clone() });
                    let r = design::script(kind, syntax, all, Some(&bare), Some(&next));
                    for sql in r.map_err(Failure::new)?.statements {
                        let mut p = piece(Part::Key, &t.name, sql);
                        p.tag.to = Some((k.to_schema.clone(), k.to.clone()));
                        keys.extend(guard(p, &k.name));
                    }
                }
                if kind == Kind::Oracle {
                    for c in t.columns.iter().filter(|c| c.identity) {
                        let sql = format!(
                            "ALTER TABLE {} MODIFY ({} GENERATED BY DEFAULT AS IDENTITY (START WITH LIMIT VALUE))",
                            syntax.name(&t.name),
                            syntax.name(&c.name)
                        );
                        a.after.push(piece(Part::Number, &t.name, sql));
                    }
                }
            }
            // The relations last, once every key they refer to is there.
            a.after.extend(keys);
            let others = match kind {
                Kind::Sqlserver => {
                    "SELECT 'views', COUNT(*) FROM sys.views WHERE schema_id = SCHEMA_ID() \
                     UNION ALL SELECT 'procedures and functions', COUNT(*) FROM sys.objects WHERE schema_id = SCHEMA_ID() \
                       AND type IN ('P', 'FN', 'IF', 'TF') AND is_ms_shipped = 0 \
                     UNION ALL SELECT 'triggers', COUNT(*) FROM sys.triggers g JOIN sys.tables t ON t.object_id = g.parent_id \
                       WHERE t.schema_id = SCHEMA_ID() \
                     UNION ALL SELECT 'sequences', COUNT(*) FROM sys.sequences WHERE schema_id = SCHEMA_ID() \
                     UNION ALL SELECT 'tables of other schemas', COUNT(*) FROM sys.tables WHERE schema_id <> SCHEMA_ID() AND is_ms_shipped = 0"
                }
                Kind::Oracle => {
                    "SELECT LOWER(object_type) || ' objects', COUNT(*) FROM all_objects \
                     WHERE owner = SYS_CONTEXT('USERENV', 'CURRENT_SCHEMA') AND generated = 'N' AND object_name NOT LIKE 'ISEQ$$%' \
                       AND object_type IN ('VIEW', 'PROCEDURE', 'FUNCTION', 'PACKAGE', 'TRIGGER', 'SEQUENCE', 'TYPE', 'MATERIALIZED VIEW', 'SYNONYM') \
                     GROUP BY object_type"
                }
                _ => {
                    "SELECT 'views', count(*) FROM pg_class WHERE relkind IN ('v', 'm') AND relnamespace = quote_ident(current_schema())::regnamespace \
                     UNION ALL SELECT 'functions', count(*) FROM pg_proc p WHERE pronamespace = quote_ident(current_schema())::regnamespace \
                       AND NOT EXISTS (SELECT 1 FROM pg_depend d WHERE d.objid = p.oid AND d.deptype = 'e') \
                     UNION ALL SELECT 'triggers', count(*) FROM pg_trigger g JOIN pg_class c ON c.oid = g.tgrelid \
                       WHERE NOT g.tgisinternal AND c.relnamespace = quote_ident(current_schema())::regnamespace \
                     UNION ALL SELECT 'row security policies', count(*) FROM pg_policy p JOIN pg_class c ON c.oid = p.polrelid \
                       WHERE c.relnamespace = quote_ident(current_schema())::regnamespace \
                     UNION ALL SELECT 'exclusion constraints', count(*) FROM pg_constraint \
                       WHERE contype = 'x' AND connamespace = quote_ident(current_schema())::regnamespace \
                     UNION ALL SELECT 'partitions, written as tables of their own', count(*) FROM pg_class \
                       WHERE relispartition AND relkind IN ('r', 'p') AND relnamespace = quote_ident(current_schema())::regnamespace"
                }
            };
            left_out(s, others, &mut a.notes);
        }
    }
    Ok(a)
}

/// What tables of PostgreSQL stand on: enums and sequences. They are made
/// only if they are not there, as other tables may use them too.
fn postgres(
    s: &mut dyn Session,
    a: &mut Around,
    all: &[TableDesign],
    guard: &dyn Fn(Piece, &str) -> Vec<Piece>,
) -> Result<(), Failure> {
    for r in texts(
        s,
        "SELECT quote_ident(t.typname), string_agg(quote_literal(e.enumlabel), ', ' ORDER BY e.enumsortorder) \
         FROM pg_type t JOIN pg_enum e ON e.enumtypid = t.oid \
         WHERE t.typnamespace = quote_ident(current_schema())::regnamespace GROUP BY 1 ORDER BY 1",
    )? {
        let sql = format!(
            "DO $wb$ BEGIN CREATE TYPE {} AS ENUM ({}); EXCEPTION WHEN duplicate_object THEN NULL; END $wb$",
            r[0], r[1]
        );
        a.before.push(piece(Part::Type, "", sql));
    }
    let sequences = texts(
        s,
        "SELECT quote_ident(c.relname), format_type(q.seqtypid, NULL), q.seqstart, q.seqincrement, q.seqmin, q.seqmax, \
           q.seqcache, CASE WHEN q.seqcycle THEN ' CYCLE' ELSE '' END, coalesce(d.deptype::text, ''), \
           quote_ident(t.relname), quote_ident(k.attname), k.attname::text, coalesce(t.relname::text, '') \
         FROM pg_class c JOIN pg_sequence q ON q.seqrelid = c.oid \
         LEFT JOIN pg_depend d ON d.objid = c.oid AND d.classid = 'pg_class'::regclass AND d.refobjsubid > 0 AND d.deptype IN ('a', 'i') \
         LEFT JOIN pg_class t ON t.oid = d.refobjid \
         LEFT JOIN pg_attribute k ON k.attrelid = d.refobjid AND k.attnum = d.refobjsubid \
         WHERE c.relnamespace = quote_ident(current_schema())::regnamespace ORDER BY 1",
    )?;
    for r in sequences {
        let of = &*r[12];
        if !of.is_empty() && all.iter().all(|t| t.name != of) {
            continue;
        }
        let now = texts(s, &format!("SELECT last_value, is_called FROM {}", r[0]))?.remove(0);
        let name = if r[8] == "i" {
            format!("pg_get_serial_sequence({}, {})", quoted_text(&r[9]), quoted_text(&r[11]))
        } else {
            let sql = format!(
                "CREATE SEQUENCE IF NOT EXISTS {} AS {} START WITH {} INCREMENT BY {} MINVALUE {} MAXVALUE {} CACHE {}{}",
                r[0], r[1], r[2], r[3], r[4], r[5], r[6], r[7]
            );
            a.before.push(piece(Part::Sequence, of, sql));
            if r[8] == "a" {
                let sql = format!("ALTER SEQUENCE {} OWNED BY {}.{}", r[0], r[9], r[10]);
                a.after.push(piece(Part::Index, of, sql));
            }
            quoted_text(&r[0])
        };
        if now[1].starts_with('t') {
            // Never back: rows may have been added to a table with some.
            let most = if r[3].starts_with('-') { "LEAST" } else { "GREATEST" };
            let sql = format!(
                "SELECT setval({name}, {most}({}, pg_sequence_last_value({name}::regclass)), true)",
                now[0]
            );
            a.after.push(piece(Part::Number, of, sql));
        } else if now[0] != r[2] {
            let sql = format!("SELECT setval({name}, {}, false)", now[0]);
            a.after.push(piece(Part::Number, of, sql));
        }
    }
    // What the designer only keeps: named without its schema, for another.
    let own = texts(s, "SELECT quote_ident(current_schema())")?.remove(0).remove(0);
    for t in all {
        for i in t.indexes.iter().filter(|i| i.special) {
            let sql = i.definition.replacen(&format!(" ON {own}."), " ON ", 1);
            a.after.extend(guard(piece(Part::Index, &t.name, sql), &i.name));
        }
    }
    Ok(())
}

/// Into a schema by its name, which is made if it may be.
fn into_schema(kind: Kind, syntax: &Syntax, name: &str, make: bool) -> Vec<Piece> {
    let n = syntax.quoted(name);
    let (made, chosen) = if kind == Kind::Postgres {
        (format!("CREATE SCHEMA IF NOT EXISTS {n}"), format!("SET search_path TO {n}"))
    } else {
        (format!("CREATE DATABASE IF NOT EXISTS {n}"), format!("USE {n}"))
    };
    let p = |sql| Piece { tag: Tag { part: Part::Schema, schema: name.into(), ..Tag::default() }, sql };
    if make { vec![p(made), p(chosen)] } else { vec![p(chosen)] }
}

/// The tables of each schema (none: of the session's own), by their names.
pub fn tables(
    s: &mut dyn Session,
    kind: Kind,
    schemas: &[String],
) -> Result<Vec<(String, Vec<String>)>, Failure> {
    let names = |s: &mut dyn Session| design::names(s, kind);
    if schemas.is_empty() {
        return Ok(vec![(String::new(), names(s)?)]);
    }
    let mut out = Vec::new();
    for x in schemas {
        s.choose_schema(x)?;
        out.push((x.clone(), names(s)?));
    }
    Ok(out)
}

/// Writes tables, as they are at one moment where the database can tell,
/// to a script that makes them again; packed if its name ends in `.gz`.
pub fn backup(
    s: &mut dyn Session,
    kind: Kind,
    of: &str,
    path: &Path,
    choice: &Choice,
    progress: &Progress,
) -> Result<Backup, Failure> {
    let syntax = s.caps().syntax;
    let mut b = Backup::default();
    match kind {
        Kind::Nucleus => drop(texts(s, "BEGIN READ ONLY")?),
        Kind::Postgres => {
            texts(s, "BEGIN")?;
            texts(s, "SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")?;
        }
        Kind::Mysql | Kind::Mariadb => {
            texts(s, "SET time_zone = '+00:00'")?;
            texts(s, "START TRANSACTION WITH CONSISTENT SNAPSHOT")?;
        }
        _ => b.notes.push("rows changed by others while it was written may be in it in part".into()),
    }
    let r = written(s, kind, &syntax, of, path, choice, progress, &mut b);
    if matches!(kind, Kind::Nucleus | Kind::Postgres | Kind::Mysql | Kind::Mariadb) {
        let _ = texts(s, if r.is_ok() { "COMMIT" } else { "ROLLBACK" });
    }
    r.map(|()| b)
}

#[allow(clippy::too_many_arguments)]
fn written(
    s: &mut dyn Session,
    kind: Kind,
    syntax: &Syntax,
    of: &str,
    path: &Path,
    choice: &Choice,
    progress: &Progress,
    b: &mut Backup,
) -> Result<(), Failure> {
    let places = if choice.schemas.is_empty() { vec![String::new()] } else { choice.schemas.clone() };
    let enter = |s: &mut dyn Session, x: &str| if x.is_empty() { Ok(()) } else { s.choose_schema(x) };
    let mut all: Vec<(String, Vec<TableDesign>)> = Vec::new();
    for x in &places {
        enter(s, x)?;
        let mut t = tables_here(s, kind)?;
        if let Some(only) = &choice.tables {
            t.retain(|t| only.iter().any(|(a, n)| a == x && *n == t.name));
        }
        if !t.is_empty() || choice.tables.is_none() {
            all.push((x.clone(), in_order(t)));
        }
    }
    if all.iter().all(|(_, t)| t.is_empty()) {
        return Err(Failure::new("there is no table to back up"));
    }
    let (rows, structure) = (choice.what != What::Structure, choice.what != What::Rows);
    let mut about = About {
        kind: kind.word(),
        what: choice.what,
        there: if structure { choice.there } else { There::Fail },
        schemas: choice.schemas.iter().filter(|x| all.iter().any(|(a, _)| a == *x)).cloned().collect(),
        tables: Vec::new(),
        views: Vec::new(),
    };
    let (mut parts, mut total) = (Vec::new(), 0);
    for (x, tables) in &all {
        enter(s, x)?;
        let has = |to_schema: &str, to: &str| {
            let place = if to_schema.is_empty() { x } else { to_schema };
            all.iter().any(|(a, t)| a == place && t.iter().any(|t| t.name == to))
        };
        let mut a = around(s, kind, syntax, tables, about.there, &has)?;
        for p in a.before.iter_mut().chain(&mut a.after) {
            p.tag.schema = x.clone();
            if let Some((place, _)) = &mut p.tag.to
                && place.is_empty()
            {
                *place = x.clone();
            }
        }
        let wanted = |p: &Piece| match p.tag.part {
            Part::Rows => rows,
            // A sequence no table owns belongs to the structure too.
            Part::Number => rows && (structure || !p.tag.table.is_empty()),
            _ => structure,
        };
        a.before.retain(wanted);
        a.after.retain(wanted);
        if structure {
            for n in a.notes.drain(..) {
                b.notes.push(if x.is_empty() { n } else { format!("{x}: {n}") });
            }
        }
        for t in tables {
            let count = if rows {
                migrate::run(s, &format!("SELECT count(*) FROM {}", syntax.quoted(&t.name)))?
            } else {
                None
            };
            total += count.unwrap_or(0);
            about.tables.push(Told {
                schema: x.clone(),
                name: t.name.clone(),
                rows: count,
                columns: columns(t),
            });
        }
        for p in a.after.iter().filter(|p| p.tag.part == Part::View) {
            let id = (x.clone(), p.tag.name.clone());
            if !about.views.contains(&id) {
                about.views.push(id);
            }
        }
        parts.push((x, tables, a));
    }
    if rows {
        progress.of.store(total.max(1), Relaxed);
        if about.there == There::Keep {
            b.notes.push(
                "a table that is there is kept, but its rows are still added when the file is run by \
                 itself: those with the same keys fail"
                    .into(),
            );
        }
    }

    let part = beside(path);
    let write = |s: &mut dyn Session, b: &mut Backup| -> Result<(), Failure> {
        let f = File::create(&part).map_err(|e| Failure::new(format!("{}: {e}", path.display())))?;
        let f = BufWriter::with_capacity(1 << 18, f);
        let packed = choice.packed || path.extension().is_some_and(|e| e.eq_ignore_ascii_case("gz"));
        let out = if packed {
            Out::Packed(Box::new(GzEncoder::new(f, Compression::new(5))))
        } else {
            Out::Plain(f)
        };
        let mut out = Counted { out, syntax: syntax.clone(), last: None };
        let head = serde_json::to_string(&about).map_err(|e| Failure::new(e.to_string()))?;
        out.put(&format!(
            "{MARK}{}\n{CONTENTS}{head}\n-- {}\n-- {}\n",
            kind.word(),
            line(of),
            line(&s.server())
        ))?;
        for n in &b.notes {
            out.put(&format!("-- {}\n", line(n)))?;
        }
        if matches!(kind, Kind::Mysql | Kind::Mariadb) {
            for sql in [
                "SET FOREIGN_KEY_CHECKS = 0",
                "SET SESSION sql_mode = CONCAT(@@SESSION.sql_mode, ',NO_AUTO_VALUE_ON_ZERO')",
                "SET time_zone = '+00:00'",
            ] {
                out.piece(&piece(Part::Setup, "", sql))?;
            }
        }
        for (x, tables, a) in &parts {
            if !x.is_empty() {
                enter(s, x)?;
                for p in into_schema(kind, syntax, x, structure) {
                    out.piece(&p)?;
                }
            }
            for p in &a.before {
                out.piece(p)?;
            }
            for t in if rows { &tables[..] } else { &[] } {
                *lock(&progress.note) = t.name.clone();
                b.rows += table_rows(s, kind, syntax, x, t, &mut out, progress)?;
            }
        }
        // Once the tables of every schema are there.
        for (x, _, a) in &parts {
            if !x.is_empty() && !a.after.is_empty() && parts.len() > 1 {
                for p in into_schema(kind, syntax, x, false) {
                    out.piece(&p)?;
                }
            }
            for p in a.after.iter().filter(|p| p.tag.part != Part::Key) {
                out.piece(p)?;
            }
        }
        for (x, _, a) in &parts {
            if a.after.iter().any(|p| p.tag.part == Part::Key) {
                if !x.is_empty() && parts.len() > 1 {
                    for p in into_schema(kind, syntax, x, false) {
                        out.piece(&p)?;
                    }
                }
                for p in a.after.iter().filter(|p| p.tag.part == Part::Key) {
                    out.piece(p)?;
                }
            }
        }
        if matches!(kind, Kind::Mysql | Kind::Mariadb) {
            out.piece(&piece(Part::Setup, "", "SET FOREIGN_KEY_CHECKS = 1"))?;
        }
        out.put(END)?;
        b.bytes = out.finish().map_err(|e| Failure::new(e.to_string()))?;
        std::fs::rename(&part, path).map_err(|e| Failure::new(format!("{}: {e}", path.display())))
    };
    b.tables = about.tables.len();
    let r = write(s, b);
    if r.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    r
}

/// What tells one table from another of its name.
fn columns(t: &TableDesign) -> Vec<(String, String, bool)> {
    t.columns.iter().map(|c| (c.name.clone(), c.type_name.clone(), c.nullable)).collect()
}

fn table_rows(
    s: &mut dyn Session,
    kind: Kind,
    syntax: &Syntax,
    schema: &str,
    t: &TableDesign,
    out: &mut Counted,
    progress: &Progress,
) -> Result<u64, Failure> {
    // What the database makes itself is not given to it.
    let made = |ty: &str| kind == Kind::Sqlserver && matches!(ty, "timestamp" | "rowversion");
    let names: Vec<&str> = t
        .columns
        .iter()
        .filter(|c| c.generated.is_empty() && !made(&c.type_name.to_ascii_lowercase()))
        .map(|c| &*c.name)
        .collect();
    if names.is_empty() {
        return Ok(0);
    }
    let list =
        |f: fn(&Syntax, &str) -> String| names.iter().map(|n| f(syntax, n)).collect::<Vec<_>>().join(", ");
    let table = syntax.name(&t.name);
    // Its partitions' rows are theirs.
    let only = if kind == Kind::Postgres { "ONLY " } else { "" };
    let query = format!("SELECT {} FROM {only}{}", list(Syntax::quoted), syntax.quoted(&t.name));
    let own = kind == Kind::Sqlserver && t.columns.iter().any(|c| c.identity);
    out.tag(&Tag { part: Part::Rows, schema: schema.into(), table: t.name.clone(), ..Tag::default() })?;
    if own {
        out.statement(&format!("SET IDENTITY_INSERT {table} ON"))?;
    }
    let mut sink = Rows {
        out,
        inserts: Inserts::new(kind, &table, Some(&list(Syntax::name)), "\n"),
        columns: Vec::new(),
        rows: 0,
        progress,
    };
    s.run(&query, &mut sink).map_err(|e| Failure { message: format!("{}: {}", t.name, e.message), ..e })?;
    sink.inserts.end();
    let last = sink.inserts.take();
    let rows = sink.rows;
    out.put(&last)?;
    if own {
        out.statement(&format!("SET IDENTITY_INSERT {table} OFF"))?;
    }
    Ok(rows)
}

const MARK: &str = "-- nucleus workbench backup of ";
const CONTENTS: &str = "-- contents: ";
const TAG: &str = "-- @ ";
/// Without it the file was cut short.
const END: &str = "\n-- end of the backup\n";

impl Kind {
    fn word(self) -> String {
        serde_json::to_value(self).ok().and_then(|v| v.as_str().map(String::from)).unwrap_or_default()
    }
}

fn line(s: &str) -> String {
    s.replace(['\n', '\r'], " ")
}

fn beside(path: &Path) -> PathBuf {
    let mut p = path.as_os_str().to_owned();
    p.push(format!(".{}.part", std::process::id()));
    p.into()
}

// ------------------------------------------------------------------- run

/// How far a script got.
#[derive(Debug, Default, Serialize)]
pub struct Ran {
    pub statements: u64,
    pub error: Option<Failure>,
    /// Where: a line of the file, and the statement's start.
    pub line: u64,
    pub at: String,
    /// The failure left nothing of it.
    pub undone: bool,
    /// Those that failed and were passed over; the first of them.
    pub failed: u64,
    pub failures: Vec<Passed>,
    /// What of a backup was left out, and why.
    pub notes: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct Passed {
    pub line: u64,
    pub at: String,
    pub message: String,
}

/// Statements of a file, read as they are needed.
struct Statements<R> {
    from: R,
    syntax: Syntax,
    rest: Vec<u8>,
    ready: std::collections::VecDeque<(u64, String, Option<Tag>)>,
    line: u64,
    ended: bool,
    first: bool,
}

/// What a statement may have, so that a quote never closed does not take
/// the memory.
const LONGEST: usize = 512 << 20;

impl<R: Read> Statements<R> {
    fn new(from: R, syntax: Syntax) -> Self {
        Self { from, syntax, rest: Vec::new(), ready: Default::default(), line: 1, ended: false, first: true }
    }

    /// Its line, itself, and what a comment before it says it is for.
    fn next(&mut self) -> Result<Option<(u64, String, Option<Tag>)>, String> {
        while self.ready.is_empty() && !self.ended {
            // Twice as much as is left over: a long statement is not read
            // through again and again.
            let want = (self.rest.len() * 2).max(1 << 20) as u64;
            let n = self.from.by_ref().take(want).read_to_end(&mut self.rest).map_err(|e| e.to_string())?;
            self.ended = (n as u64) < want;
            if std::mem::take(&mut self.first) && self.rest.starts_with(b"\xef\xbb\xbf") {
                self.rest.drain(..3);
            }
            let whole = match std::str::from_utf8(&self.rest) {
                Ok(s) => s,
                Err(e) if e.error_len().is_none() && !self.ended => {
                    std::str::from_utf8(&self.rest[..e.valid_up_to()]).expect("checked")
                }
                Err(_) => return Err("the file is not in UTF-8".into()),
            };
            let mut found = sql::statements_in(whole, &self.syntax);
            if !self.ended {
                // It may go on.
                found.pop();
            }
            let mut at = 0;
            for s in found {
                let between = &whole[at..s.start];
                self.line += between.matches('\n').count() as u64;
                // Only here: a text among the rows may say anything.
                let tag = between
                    .lines()
                    .rev()
                    .find_map(|l| l.strip_prefix(TAG))
                    .and_then(|j| serde_json::from_str(j).ok());
                self.ready.push_back((self.line, whole[s.clone()].into(), tag));
                self.line += whole[s.clone()].matches('\n').count() as u64;
                at = s.end;
            }
            self.rest.drain(..at);
            if self.rest.len() > LONGEST {
                return Err(format!("a statement of over {} MB: a quote may not be closed", LONGEST >> 20));
            }
        }
        Ok(self.ready.pop_front())
    }
}

/// Counts what is read of the file itself, packed or not.
struct Metered(File, Arc<AtomicU64>);

impl Read for Metered {
    fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
        let n = self.0.read(b)?;
        self.1.fetch_add(n as u64, Relaxed);
        Ok(n)
    }
}

type Source = Box<dyn Read>;

fn source(path: &Path) -> io::Result<(Source, u64, Arc<AtomicU64>)> {
    let mut f = File::open(path)?;
    let size = f.metadata()?.len();
    let mut head = [0; 2];
    let packed = f.read_exact(&mut head).is_ok() && head == [0x1f, 0x8b];
    f.seek(SeekFrom::Start(0))?;
    let read = Arc::new(AtomicU64::new(0));
    let f = Metered(f, Arc::clone(&read));
    Ok((if packed { Box::new(MultiGzDecoder::new(f)) } else { Box::new(f) }, size, read))
}

/// Runs a script's statements to the first that fails; where the database
/// can, all of them or none. To `go_on` is to run each by itself, whatever
/// becomes of the others.
pub fn run(
    s: &mut dyn Session,
    kind: Option<Kind>,
    path: &Path,
    go_on: bool,
    progress: &Progress,
) -> Result<Ran, Failure> {
    whole(path, progress).map_err(Failure::new)?;
    let mut out = Ran::default();
    play(s, kind, path, go_on, progress, &mut out, &mut |_, _| Ok(()), &mut |_, _| true)?;
    Ok(out)
}

/// `around`: what is to be done before the file and, told so, after it;
/// `wanted`: whether a statement is run.
#[allow(clippy::too_many_arguments)]
fn play(
    s: &mut dyn Session,
    kind: Option<Kind>,
    path: &Path,
    go_on: bool,
    progress: &Progress,
    out: &mut Ran,
    around: &mut dyn FnMut(&mut dyn Session, bool) -> Result<(), Failure>,
    wanted: &mut dyn FnMut(&Tag, &mut Vec<String>) -> bool,
) -> Result<(), Failure> {
    let (from, size, read) = source(path).map_err(|e| Failure::new(format!("{}: {e}", path.display())))?;
    progress.of.store(size.max(1), Relaxed);
    let can = kind.is_some_and(|k| k.rules().together);
    let together = can && !go_on;
    let mysql = matches!(kind, Some(Kind::Mysql | Kind::Mariadb));
    if together {
        texts(s, if kind == Some(Kind::Sqlserver) { "BEGIN TRANSACTION" } else { "BEGIN" })?;
    }
    if mysql {
        // As its own tool's files ask in comments only it reads.
        texts(s, "SET FOREIGN_KEY_CHECKS = 0")?;
    }
    let mut all = Statements::new(from, s.caps().syntax);
    let mut tag = Tag::default();
    let before = around(s, false);
    let end = loop {
        if before.is_err() {
            break before;
        }
        if progress.stop.load(Relaxed) {
            break Err(Failure::new("stopped"));
        }
        let (line, sql, told) = match all.next() {
            Ok(Some(x)) => x,
            Ok(None) => break around(s, true),
            Err(e) => break Err(Failure::new(e)),
        };
        if let Some(t) = told {
            tag = t;
        }
        progress.done.store(read.load(Relaxed).min(size), Relaxed);
        if !wanted(&tag, &mut out.notes) {
            continue;
        }
        (out.line, out.at) = (line, sql.chars().take(300).collect());
        let words = sql::tokens(&sql[..sql.len().min(4000).min(floor(&sql, 4000))]);
        let words: Vec<String> =
            words.iter().map(|t| sql[t.span.clone()].to_ascii_uppercase()).take(400).collect();
        let word = words.first().map_or("", |w| w);
        if word == "\\" || (word == "COPY" && words.iter().any(|w| w == "STDIN")) {
            break Err(Failure::new(
                "this is for PostgreSQL's own shell: write the file with pg_dump --inserts instead",
            ));
        }
        if can {
            // The file's own transactions are inside this one; or one
            // failure would take the rest of it along.
            let alone = words.iter().filter(|w| *w != ";").count() <= 4;
            match word {
                "BEGIN" | "START" | "COMMIT" if alone => {
                    out.statements += 1;
                    continue;
                }
                "ROLLBACK" if alone => {
                    break Err(Failure::new("the file takes back its own changes (ROLLBACK)"));
                }
                _ => {}
            }
        }
        match s.run(&sql, &mut Nowhere) {
            Ok(_) => out.statements += 1,
            Err(e) if go_on && !e.lost => {
                out.failed += 1;
                if out.failures.len() < 50 {
                    let at = std::mem::take(&mut out.at);
                    out.failures.push(Passed { line, at, message: e.message });
                }
            }
            Err(e) => break Err(e),
        }
        *lock(&progress.note) = format!("{} statements", out.statements);
    };
    if mysql {
        let _ = texts(s, "SET FOREIGN_KEY_CHECKS = 1");
    }
    let end = match end {
        Ok(()) if together => texts(s, "COMMIT").map(drop),
        e => e,
    };
    if let Err(e) = end {
        out.undone = together && (e.lost || texts(s, "ROLLBACK").is_ok());
        out.error = Some(e);
    } else {
        (out.line, out.at) = (0, String::new());
    }
    Ok(())
}

fn floor(s: &str, mut i: usize) -> usize {
    i = i.min(s.len());
    while !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

/// A backup of ours that was cut short is not begun; a packed file that is
/// broken neither.
fn whole(path: &Path, progress: &Progress) -> Result<(), String> {
    const SHORT: &str = "this backup is not whole: its end is missing";
    let why = |e: io::Error| format!("{}: {e}", path.display());
    let end = END.trim_start().as_bytes();
    let mut f = File::open(path).map_err(why)?;
    let mut head = vec![0; MARK.len()];
    let _ = f.read_exact(&mut head);
    if head[..2] == [0x1f, 0x8b] {
        *lock(&progress.note) = "checking the file".into();
        let (mut from, size, read) = source(path).map_err(why)?;
        progress.of.store(size.max(1), Relaxed);
        let (mut page, mut tail, mut start) = (vec![0; 1 << 18], Vec::new(), Vec::new());
        loop {
            if progress.stop.load(Relaxed) {
                return Err("stopped".into());
            }
            let n = from.read(&mut page).map_err(|_| "the packed file is broken or cut short".to_string())?;
            if n == 0 {
                break;
            }
            if start.len() < MARK.len() {
                start.extend_from_slice(&page[..n.min(MARK.len())]);
            }
            tail.extend_from_slice(&page[..n]);
            let more = tail.len().saturating_sub(end.len());
            tail.drain(..more);
            progress.done.store(read.load(Relaxed), Relaxed);
        }
        progress.done.store(0, Relaxed);
        return if start.starts_with(MARK.as_bytes()) && tail != end { Err(SHORT.into()) } else { Ok(()) };
    }
    if head == MARK.as_bytes() {
        let size = f.metadata().map_err(why)?.len();
        let mut tail = vec![0; end.len()];
        f.seek(SeekFrom::Start(size.saturating_sub(end.len() as u64))).map_err(why)?;
        if f.read_exact(&mut tail).is_err() || tail != end {
            return Err(SHORT.into());
        }
    }
    Ok(())
}

/// The head of a backup; none if the file is not one of ours.
pub fn about(path: &Path) -> Option<About> {
    let (from, ..) = source(path).ok()?;
    let mut from = io::BufReader::new(from.take(256 << 20));
    let mut line = |most: u64| {
        let mut l = Vec::new();
        io::BufRead::read_until(&mut from.by_ref().take(most), b'\n', &mut l).ok()?;
        String::from_utf8(l).ok()
    };
    let kind = line(200)?.strip_prefix(MARK)?.trim_end().to_string();
    // Those made before it had one are loaded whole.
    let told = line(256 << 20).and_then(|l| serde_json::from_str::<About>(l.strip_prefix(CONTENTS)?).ok());
    Some(told.unwrap_or(About { kind, ..About::default() }))
}

// --------------------------------------------------------------- restore

/// What to do with a table that is there already.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Meeting {
    /// Nothing at all is loaded.
    #[default]
    Stop,
    Skip,
    /// Its rows are added to those that are there.
    Add,
    /// It is dropped with all its rows.
    Replace,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct How {
    /// By schema and name, as the backup tells them; all if not said.
    pub tables: Option<Vec<(String, String)>>,
    pub what: What,
    pub there: Meeting,
}

/// A backup's table where it is to be loaded.
#[derive(Clone, Debug, Serialize)]
pub struct Met {
    pub schema: String,
    pub name: String,
    pub rows: Option<u64>,
    pub there: bool,
    /// How the one that is there is not as the backup's.
    pub differs: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct Looked {
    pub about: About,
    pub tables: Vec<Met>,
}

type Here = Vec<(String, Vec<TableDesign>)>;

/// The tables that are there, in the schemas the backup names.
fn here(s: &mut dyn Session, kind: Kind, about: &About) -> Result<Here, Failure> {
    if about.schemas.is_empty() {
        return Ok(vec![(String::new(), tables_here(s, kind)?)]);
    }
    let mut out = Vec::new();
    for x in &about.schemas {
        // One that is not there yet has none.
        match s.choose_schema(x) {
            Ok(()) => out.push((x.clone(), tables_here(s, kind)?)),
            Err(e) if e.lost => return Err(e),
            Err(_) => {}
        }
    }
    Ok(out)
}

fn found<'a>(here: &'a Here, schema: &str, name: &str) -> Option<&'a TableDesign> {
    here.iter().find(|(x, _)| x == schema)?.1.iter().find(|t| t.name == name)
}

fn differs(t: &Told, there: &TableDesign) -> Vec<String> {
    let has = columns(there);
    let mut out = Vec::new();
    for (n, ty, null) in &t.columns {
        match has.iter().find(|c| c.0 == *n) {
            None => out.push(format!("{n} is not there")),
            Some(c) if c.1 != *ty => out.push(format!("{n} is {}, in the backup {ty}", c.1)),
            Some(c) if c.2 != *null => {
                out.push(format!("{n} {}", if c.2 { "may be NULL" } else { "may not be NULL" }));
            }
            _ => {}
        }
    }
    for (n, ..) in has.iter().filter(|c| t.columns.iter().all(|x| x.0 != c.0)) {
        out.push(format!("{n} is not in the backup"));
    }
    out
}

/// What the backup has and what of it is there; none if it is no backup of
/// ours, or one that can only be run whole.
pub fn look(s: &mut dyn Session, kind: Kind, path: &Path) -> Result<Option<Looked>, Failure> {
    let Some(about) = about(path).filter(|a| a.kind == kind.word() && !a.tables.is_empty()) else {
        return Ok(None);
    };
    let here = here(s, kind, &about)?;
    let tables = about
        .tables
        .iter()
        .map(|t| {
            let there = found(&here, &t.schema, &t.name);
            Met {
                schema: t.schema.clone(),
                name: t.name.clone(),
                rows: t.rows,
                there: there.is_some(),
                differs: there.map_or(Vec::new(), |x| differs(t, x)),
            }
        })
        .collect();
    Ok(Some(Looked { about, tables }))
}

/// What is lost when these tables are dropped, for people.
pub fn losing(
    s: &mut dyn Session,
    kind: Kind,
    path: &Path,
    tables: &[(String, String)],
) -> Result<Vec<String>, Failure> {
    let Some(about) = about(path) else { return Ok(Vec::new()) };
    let here = here(s, kind, &about)?;
    let syntax = s.caps().syntax;
    let mut out = Vec::new();
    for (x, n) in tables {
        if found(&here, x, n).is_none() {
            continue;
        }
        if !x.is_empty() {
            s.choose_schema(x)?;
        }
        let rows = migrate::run(s, &format!("SELECT count(*) FROM {}", syntax.quoted(n)))?.unwrap_or(0);
        let name = if x.is_empty() { n.clone() } else { format!("{x}.{n}") };
        out.push(format!("{name}: {rows} {}", if rows == 1 { "row" } else { "rows" }));
    }
    for (x, all) in &here {
        for t in all.iter().filter(|t| !tables.iter().any(|(a, n)| a == x && *n == t.name)) {
            for k in &t.foreign_keys {
                let place = if k.to_schema.is_empty() { x } else { &k.to_schema };
                if tables.iter().any(|(a, n)| a == place && *n == k.to) {
                    out.push(format!("{}: its relation {} to {}", t.name, k.name, k.to));
                }
            }
        }
    }
    Ok(out)
}

#[derive(Clone, Copy, PartialEq)]
enum Fate {
    Made,
    Added,
    Left,
}

/// Loads a backup of ours, or the tables of it that were chosen.
pub fn restore(
    s: &mut dyn Session,
    kind: Kind,
    path: &Path,
    how: &How,
    progress: &Progress,
) -> Result<Ran, Failure> {
    let about = about(path)
        .filter(|a| a.kind == kind.word() && !a.tables.is_empty())
        .ok_or_else(|| Failure::new("this file can only be run whole"))?;
    whole(path, progress).map_err(Failure::new)?;
    let what = match (about.what, how.what) {
        (What::All, w) => w,
        (w, h) if h == w || h == What::All => w,
        (What::Rows, _) => return Err(Failure::new("this backup has rows only")),
        _ => return Err(Failure::new("this backup has no rows")),
    };
    let here = here(s, kind, &about)?;
    let named =
        |t: &Told| if t.schema.is_empty() { t.name.clone() } else { format!("{}.{}", t.schema, t.name) };
    let mut fates: HashMap<(String, String), Fate> = HashMap::new();
    let (mut met, mut gone, mut unlike) = (Vec::new(), Vec::new(), Vec::new());
    let mut drops: Vec<(String, String)> = Vec::new();
    for t in &about.tables {
        let id = (t.schema.clone(), t.name.clone());
        if how.tables.as_ref().is_some_and(|only| !only.contains(&id)) {
            continue;
        }
        let there = found(&here, &t.schema, &t.name);
        let fate = match there {
            None if what == What::Rows => {
                gone.push(named(t));
                continue;
            }
            None => Fate::Made,
            Some(_) if what != What::Rows && how.there == Meeting::Stop => {
                met.push(named(t));
                continue;
            }
            Some(_) if how.there == Meeting::Skip => Fate::Left,
            Some(_) if how.there == Meeting::Replace && what != What::Rows => {
                drops.push(id.clone());
                Fate::Made
            }
            Some(x) => {
                let has = columns(x);
                let missing: Vec<_> =
                    t.columns.iter().filter(|c| has.iter().all(|h| h.0 != c.0)).map(|c| &*c.0).collect();
                if !missing.is_empty() && what != What::Structure {
                    unlike.push(format!("{} has no {}", named(t), missing.join(", ")));
                }
                Fate::Added
            }
        };
        fates.insert(id, fate);
    }
    if !met.is_empty() {
        return Err(Failure::new(format!("already there: {}. Nothing was loaded.", met.join(", "))));
    }
    if !gone.is_empty() {
        return Err(Failure::new(format!(
            "there is no table to add the rows to: {}. Nothing was loaded.",
            gone.join(", ")
        )));
    }
    if !unlike.is_empty() {
        return Err(Failure::new(format!(
            "the rows do not fit the tables that are there: {}. Nothing was loaded.",
            unlike.join("; ")
        )));
    }
    let mut out = Ran::default();
    let left: Vec<_> = about
        .tables
        .iter()
        .filter(|t| fates.get(&(t.schema.clone(), t.name.clone())) == Some(&Fate::Left))
        .map(named)
        .collect();
    if !left.is_empty() {
        out.notes.push(format!("already there and left as they are: {}", left.join(", ")));
    }
    // PostgreSQL's are made only if they are not there.
    let types: Vec<String> = if kind == Kind::Nucleus {
        let own = if design::several(s) { " AND schema_name = current_schema()" } else { "" };
        let all = texts(s, &format!("SELECT name FROM nc_catalog.definitions WHERE kind = 'type'{own}"))?;
        all.into_iter().map(|mut r| r.remove(0)).collect()
    } else {
        Vec::new()
    };
    let syntax = s.caps().syntax;
    // Its views that are there: they hold on to the tables they read, so
    // where those are replaced they are too.
    let mut standing: Vec<((String, String), String)> = Vec::new();
    if kind == Kind::Nucleus && !about.views.is_empty() {
        let of = if design::several(s) { "schema_name, schema_name = current_schema()" } else { "'', true" };
        let sql = format!(
            "SELECT name, upper(kind), {of} FROM nc_catalog.definitions \
             WHERE kind IN ('view', 'materialized view') AND table_name = name ORDER BY position"
        );
        for r in texts(s, &sql)? {
            let own = matches!(&*r[3], "true" | "t");
            let id =
                about.views.iter().find(|(x, n)| *n == r[0] && if x.is_empty() { own } else { *x == r[2] });
            standing.extend(id.map(|id| (id.clone(), r[1].clone())));
        }
    }
    let falling = if drops.is_empty() { Vec::new() } else { std::mem::take(&mut standing) };
    let short: Vec<String> = about
        .tables
        .iter()
        .filter(|t| {
            !fates.contains_key(&(t.schema.clone(), t.name.clone()))
                && found(&here, &t.schema, &t.name).is_none()
        })
        .map(|t| t.schema.clone())
        .collect();
    // Rows come table by table, those referred to first. Where tables refer
    // to each other in a ring that cannot be: such relations are taken off
    // and put back, checked, if that is undone with the rest should it fail.
    let place = |x: &str, n: &str| about.tables.iter().position(|t| t.schema == x && t.name == n);
    let mut rings: Vec<(String, TableDesign, TableDesign)> = Vec::new();
    if what != What::Structure && kind.rules().together {
        for ((x, n), _) in fates.iter().filter(|(_, f)| **f == Fate::Added) {
            let Some(whole) = found(&here, x, n) else { continue };
            let mut open = whole.clone();
            open.foreign_keys.retain(|k| {
                let to = place(if k.to_schema.is_empty() { x } else { &k.to_schema }, &k.to);
                to.is_none() || to < place(x, n)
            });
            if open.foreign_keys.len() < whole.foreign_keys.len() {
                rings.push((x.clone(), whole.clone(), open));
            }
        }
    }
    let mut around = |s: &mut dyn Session, after: bool| -> Result<(), Failure> {
        let run = |s: &mut dyn Session, x: &str, all: Vec<String>| -> Result<(), Failure> {
            if !x.is_empty() && !all.is_empty() {
                s.choose_schema(x)?;
            }
            all.iter().try_for_each(|sql| texts(s, sql).map(drop))
        };
        for (x, whole, open) in &rings {
            let mut back = whole.clone();
            for k in &mut back.foreign_keys {
                if !open.foreign_keys.contains(k) {
                    k.was = None;
                }
            }
            let (a, b) = if after { (open, &back) } else { (whole, open) };
            let sql = design::script(kind, &syntax, &[], Some(a), Some(b)).map_err(Failure::new)?;
            run(s, x, sql.statements)?;
        }
        if after {
            return Ok(());
        }
        for ((x, n), what) in falling.iter().rev() {
            run(s, x, vec![format!("DROP {what} {}", syntax.name(n))])?;
        }
        // The session's own schema stays the one it is in: only a file that
        // names its schemas has others.
        for (x, tables) in &here {
            let mut all = tables.clone();
            let mut sql = Vec::new();
            for (_, n) in drops.iter().filter(|(a, _)| a == x) {
                let Some(i) = all.iter().position(|t| t.name == *n) else { continue };
                let made = design::script(kind, &syntax, &all, Some(&all[i]), None).map_err(Failure::new)?;
                sql.extend(made.statements);
                all.remove(i);
                for t in &mut all {
                    t.foreign_keys.retain(|k| k.to != *n || !k.to_schema.is_empty());
                }
            }
            run(s, x, sql)?;
        }
        Ok(())
    };
    let mut wanted = |t: &Tag, notes: &mut Vec<String>| {
        let fate = fates.get(&(t.schema.clone(), t.table.clone())).copied();
        let made = what != What::Rows && fate == Some(Fate::Made);
        let filled = what != What::Structure && fate.is_some_and(|f| f != Fate::Left);
        match t.part {
            Part::Setup => true,
            Part::Drop => false,
            Part::Schema => fates.iter().any(|((x, _), f)| *x == t.schema && *f != Fate::Left),
            Part::Type => what != What::Rows && !types.contains(&t.name),
            Part::View => {
                // One of the tables it may read was not asked for, nor is there.
                let lacks = short.contains(&t.schema);
                if lacks && what != What::Rows {
                    let n = format!("left out: the view {}, as not all tables are there", t.name);
                    if !notes.contains(&n) {
                        notes.push(n);
                    }
                }
                what != What::Rows
                    && !lacks
                    && !standing.iter().any(|((x, n), _)| *x == t.schema && *n == t.name)
            }
            // Without a table's name it is no table's own.
            Part::Sequence | Part::Other if t.table.is_empty() => what != What::Rows,
            Part::Number if t.table.is_empty() => what == What::All,
            Part::Table | Part::Index | Part::Sequence | Part::Other => made,
            Part::Rows | Part::Number => filled,
            Part::Key => {
                let there = t.to.as_ref().is_none_or(|to| {
                    *to == (t.schema.clone(), t.table.clone())
                        || fates.contains_key(to)
                        || found(&here, &to.0, &to.1).is_some()
                });
                if made && !there {
                    let to = t.to.as_ref().map_or("", |t| &t.1);
                    let n = format!("left out: a relation of {}, as {to} is not there", t.table);
                    if !notes.contains(&n) {
                        notes.push(n);
                    }
                }
                made && there
            }
        }
    };
    play(s, Some(kind), path, false, progress, &mut out, &mut around, &mut wanted)?;
    Ok(out)
}

#[derive(Debug, Serialize)]
pub struct Opened {
    pub text: String,
    /// What it was written in, unless UTF-8.
    pub encoding: Option<&'static str>,
}

/// A script for the editor, in whatever encoding it is.
pub fn open(path: &Path) -> Result<Opened, String> {
    const MOST: u64 = 4 << 20;
    let why = |e: io::Error| format!("{}: {e}", path.display());
    if std::fs::metadata(path).map_err(why)?.len() > MOST {
        return Err(format!(
            "It is over {} MB, too large to edit. It can be run without opening it: File, Load a backup or run a file.",
            MOST >> 20
        ));
    }
    let b = std::fs::read(path).map_err(why)?;
    if let Some((e, _)) = encoding_rs::Encoding::for_bom(&b) {
        let (t, _) = e.decode_with_bom_removal(&b);
        return Ok(Opened { text: t.into(), encoding: (e != encoding_rs::UTF_8).then(|| e.name()) });
    }
    Ok(match String::from_utf8(b) {
        Ok(text) => Opened { text, encoding: None },
        Err(e) => {
            let e = e.into_bytes();
            let (t, e, _) = encoding_rs::WINDOWS_1250.decode(&e);
            Opened { text: t.into(), encoding: Some(e.name()) }
        }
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
    fn texts_for_each() {
        let t = |k, s: &str| {
            let mut o = String::new();
            text(&mut o, k, s);
            o
        };
        assert_eq!(t(Kind::Postgres, "a'\\b"), "'a''\\b'");
        assert_eq!(t(Kind::Mysql, "a'\\b"), "'a''\\\\b'");
        assert_eq!(t(Kind::Sqlserver, "a\\\nb"), "N'a\\'+N'\nb'");
        let long = t(Kind::Oracle, &"é".repeat(2500));
        assert_eq!(long.matches("TO_CLOB(").count(), 2);
        assert_eq!(long.matches('é').count(), 2500);
    }

    #[test]
    fn types_elsewhere() {
        assert_eq!(type_in(Kind::Nucleus, "varchar(20)"), "text");
        assert_eq!(type_in(Kind::Mysql, "numeric(10,2)"), "decimal(10,2)");
        assert_eq!(type_in(Kind::Oracle, "text[]"), "CLOB");
        assert_eq!(type_in(Kind::Sqlserver, "timestamptz"), "datetimeoffset");
    }

    #[test]
    fn names() {
        assert_eq!(table_name(Kind::Oracle, "sales.orders"), "SALES.ORDERS");
        assert_eq!(table_name(Kind::Mysql, "my table"), "`my table`");
        assert_eq!(table_name(Kind::Sqlserver, "[dbo].[Order]"), "dbo.[Order]");
    }

    /// Cut anywhere by the reads, a script's statements are the same.
    #[test]
    fn statements_of_a_file() {
        struct Drops<'a>(&'a [u8]);
        impl Read for Drops<'_> {
            fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
                let n = b.len().min(self.0.len()).min(777);
                b[..n].copy_from_slice(&self.0[..n]);
                self.0 = &self.0[n..];
                Ok(n)
            }
        }
        let mut text = String::from("\u{feff}-- first; not one\n");
        for i in 0..60_000 {
            text += &format!("INSERT INTO t VALUES ({i}, 'é;''{i}');\n/* ; */\n");
        }
        text += &format!("SELECT '{}'", "x;\n".repeat(1_000_000));
        let mut s = Statements::new(Drops(text.as_bytes()), Syntax::default());
        let mut n = 0;
        while let Some((line, sql, _)) = s.next().unwrap() {
            if n < 60_000 {
                assert_eq!((line, sql), (2 + 2 * n, format!("INSERT INTO t VALUES ({n}, 'é;''{n}')")));
            } else {
                assert_eq!((line, sql.len()), (2 + 2 * n, 3_000_009));
            }
            n += 1;
        }
        assert_eq!(n, 60_001);
    }
}
