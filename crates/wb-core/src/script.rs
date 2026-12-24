// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! SQL files: rows as `INSERT`s in each database's own literals, a schema
//! with its rows as one script, and scripts of any size run.

use std::fs::File;
use std::io::{self, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering::Relaxed;

use arrow_array::cast::AsArray;
use arrow_array::{Array, ArrayRef, RecordBatch};
use arrow_schema::{DataType, SchemaRef};
use serde::Serialize;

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

#[derive(Debug, Default, Serialize)]
pub struct Backup {
    pub tables: usize,
    pub rows: u64,
    pub bytes: u64,
    /// What is not in it, or not as it was.
    pub notes: Vec<String>,
}

struct Counted<W> {
    out: W,
    bytes: u64,
}

impl<W: Write> Counted<W> {
    fn put(&mut self, s: &str) -> Result<(), Failure> {
        self.bytes += s.len() as u64;
        self.out.write_all(s.as_bytes()).map_err(|e| Failure::new(e.to_string()))
    }

    fn statement(&mut self, s: &str) -> Result<(), Failure> {
        self.put(s.trim_end().trim_end_matches(';'))?;
        self.put(";\n")
    }
}

struct Rows<'a, W> {
    out: &'a mut Counted<W>,
    inserts: Inserts,
    columns: Vec<ColumnInfo>,
    rows: u64,
    progress: &'a Progress,
}

impl<W: Write> Sink for Rows<'_, W> {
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
    before: Vec<String>,
    after: Vec<String>,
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

fn around(s: &mut dyn Session, kind: Kind, syntax: &Syntax, all: &[TableDesign]) -> Result<Around, Failure> {
    let mut a = Around::default();
    match kind {
        Kind::Nucleus => {
            // Its own words for everything it has, in an order that replays.
            let all = texts(s, "SELECT kind, definition FROM nc_catalog.definitions ORDER BY position")?;
            let rows_at = all.iter().rposition(|r| r[0] == "table").map_or(0, |i| i + 1);
            for (i, r) in all.into_iter().enumerate() {
                if i < rows_at { a.before.push(r[1].clone()) } else { a.after.push(r[1].clone()) }
            }
            for r in
                texts(s, "SELECT name, last_value FROM nc_catalog.sequences WHERE last_value IS NOT NULL")?
            {
                a.after.push(format!("SELECT setval({}, {}, true)", quoted_text(&syntax.name(&r[0])), r[1]));
            }
        }
        Kind::Mysql | Kind::Mariadb => {
            a.before = vec![
                "SET FOREIGN_KEY_CHECKS = 0".into(),
                "SET SESSION sql_mode = CONCAT(@@SESSION.sql_mode, ',NO_AUTO_VALUE_ON_ZERO')".into(),
                "SET time_zone = '+00:00'".into(),
            ];
            for t in all {
                let r = texts(s, &format!("SHOW CREATE TABLE {}", syntax.quoted(&t.name)))?;
                a.before.push(r.into_iter().next().and_then(|r| r.into_iter().nth(1)).unwrap_or_default());
            }
            a.after.push("SET FOREIGN_KEY_CHECKS = 1".into());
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
                postgres(s, &mut a)?;
            }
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
                for i in &mut whole.indexes {
                    if !i.constraint {
                        i.was = None;
                    }
                }
                for k in &mut whole.foreign_keys {
                    k.was = None;
                }
                let made = design::script(kind, syntax, all, None, Some(&bare)).map_err(Failure::new)?;
                a.before.extend(made.statements);
                let rest =
                    design::script(kind, syntax, all, Some(&bare), Some(&whole)).map_err(Failure::new)?;
                // The relations last, once every key they refer to is there.
                let (keys, others): (Vec<_>, Vec<_>) =
                    rest.statements.into_iter().partition(|s| s.contains("FOREIGN KEY ("));
                let at = a.after.iter().position(|s| s.contains("FOREIGN KEY (")).unwrap_or(a.after.len());
                a.after.splice(at..at, others);
                a.after.extend(keys);
                if kind == Kind::Oracle {
                    for c in t.columns.iter().filter(|c| c.identity) {
                        a.after.push(format!(
                            "ALTER TABLE {} MODIFY ({} GENERATED BY DEFAULT AS IDENTITY (START WITH LIMIT VALUE))",
                            syntax.name(&t.name),
                            syntax.name(&c.name)
                        ));
                    }
                }
            }
            let others = match kind {
                Kind::Sqlserver => {
                    "SELECT 'views', COUNT(*) FROM sys.views WHERE schema_id = SCHEMA_ID() \
                     UNION ALL SELECT 'procedures and functions', COUNT(*) FROM sys.objects WHERE schema_id = SCHEMA_ID() \
                       AND type IN ('P', 'FN', 'IF', 'TF') AND is_ms_shipped = 0 \
                     UNION ALL SELECT 'triggers', COUNT(*) FROM sys.triggers g JOIN sys.tables t ON t.object_id = g.parent_id \
                       WHERE t.schema_id = SCHEMA_ID() \
                     UNION ALL SELECT 'sequences', COUNT(*) FROM sys.sequences WHERE schema_id = SCHEMA_ID()"
                }
                Kind::Oracle => {
                    "SELECT LOWER(object_type) || ' objects', COUNT(*) FROM all_objects \
                     WHERE owner = SYS_CONTEXT('USERENV', 'CURRENT_SCHEMA') AND generated = 'N' AND object_name NOT LIKE 'ISEQ$$%' \
                       AND object_type IN ('VIEW', 'PROCEDURE', 'FUNCTION', 'PACKAGE', 'TRIGGER', 'SEQUENCE', 'TYPE', 'MATERIALIZED VIEW', 'SYNONYM') \
                     GROUP BY object_type"
                }
                _ => {
                    "SELECT 'views', count(*) FROM pg_class WHERE relkind IN ('v', 'm') AND relnamespace = current_schema()::regnamespace \
                     UNION ALL SELECT 'functions', count(*) FROM pg_proc p WHERE pronamespace = current_schema()::regnamespace \
                       AND NOT EXISTS (SELECT 1 FROM pg_depend d WHERE d.objid = p.oid AND d.deptype = 'e') \
                     UNION ALL SELECT 'triggers', count(*) FROM pg_trigger g JOIN pg_class c ON c.oid = g.tgrelid \
                       WHERE NOT g.tgisinternal AND c.relnamespace = current_schema()::regnamespace \
                     UNION ALL SELECT 'row security policies', count(*) FROM pg_policy p JOIN pg_class c ON c.oid = p.polrelid \
                       WHERE c.relnamespace = current_schema()::regnamespace \
                     UNION ALL SELECT 'exclusion constraints', count(*) FROM pg_constraint \
                       WHERE contype = 'x' AND connamespace = current_schema()::regnamespace \
                     UNION ALL SELECT 'partitions, written as tables of their own', count(*) FROM pg_class \
                       WHERE relispartition AND relkind IN ('r', 'p') AND relnamespace = current_schema()::regnamespace"
                }
            };
            left_out(s, others, &mut a.notes);
        }
    }
    Ok(a)
}

/// What tables of PostgreSQL stand on: enums and sequences.
fn postgres(s: &mut dyn Session, a: &mut Around) -> Result<(), Failure> {
    for r in texts(
        s,
        "SELECT quote_ident(t.typname), string_agg(quote_literal(e.enumlabel), ', ' ORDER BY e.enumsortorder) \
         FROM pg_type t JOIN pg_enum e ON e.enumtypid = t.oid \
         WHERE t.typnamespace = current_schema()::regnamespace GROUP BY 1 ORDER BY 1",
    )? {
        a.before.push(format!("CREATE TYPE {} AS ENUM ({})", r[0], r[1]));
    }
    let sequences = texts(
        s,
        "SELECT quote_ident(c.relname), format_type(q.seqtypid, NULL), q.seqstart, q.seqincrement, q.seqmin, q.seqmax, \
           q.seqcache, CASE WHEN q.seqcycle THEN ' CYCLE' ELSE '' END, coalesce(d.deptype::text, ''), \
           quote_ident(t.relname), quote_ident(k.attname), k.attname::text \
         FROM pg_class c JOIN pg_sequence q ON q.seqrelid = c.oid \
         LEFT JOIN pg_depend d ON d.objid = c.oid AND d.classid = 'pg_class'::regclass AND d.refobjsubid > 0 AND d.deptype IN ('a', 'i') \
         LEFT JOIN pg_class t ON t.oid = d.refobjid \
         LEFT JOIN pg_attribute k ON k.attrelid = d.refobjid AND k.attnum = d.refobjsubid \
         WHERE c.relnamespace = current_schema()::regnamespace ORDER BY 1",
    )?;
    for r in sequences {
        let now = texts(s, &format!("SELECT last_value, is_called FROM {}", r[0]))?.remove(0);
        let name = if r[8] == "i" {
            format!("pg_get_serial_sequence({}, {})", quoted_text(&r[9]), quoted_text(&r[11]))
        } else {
            a.before.push(format!(
                "CREATE SEQUENCE {} AS {} START WITH {} INCREMENT BY {} MINVALUE {} MAXVALUE {} CACHE {}{}",
                r[0], r[1], r[2], r[3], r[4], r[5], r[6], r[7]
            ));
            if r[8] == "a" {
                a.after.push(format!("ALTER SEQUENCE {} OWNED BY {}.{}", r[0], r[9], r[10]));
            }
            quoted_text(&r[0])
        };
        a.after.push(format!("SELECT setval({name}, {}, {})", now[0], now[1]));
    }
    // What the designer only keeps: named without its schema, for another.
    let own = texts(s, "SELECT quote_ident(current_schema())")?.remove(0).remove(0);
    for t in design::read(s, Kind::Postgres)? {
        for i in t.indexes.iter().filter(|i| i.special) {
            a.after.push(i.definition.replacen(&format!(" ON {own}."), " ON ", 1));
        }
    }
    Ok(())
}

/// Writes the current schema's tables, as they are at one moment where the
/// database can tell, to a script that makes them again.
pub fn backup(
    s: &mut dyn Session,
    kind: Kind,
    of: &str,
    path: &Path,
    rows: bool,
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
    let all = design::read(s, kind)?;
    let around = around(s, kind, &syntax, &all)?;
    b.notes.extend(around.notes);
    if rows {
        let mut total = 0;
        for t in &all {
            total +=
                migrate::run(s, &format!("SELECT count(*) FROM {}", syntax.quoted(&t.name)))?.unwrap_or(0);
        }
        progress.of.store(total.max(1), Relaxed);
    }

    let part = beside(path);
    let write = |s: &mut dyn Session, b: &mut Backup| -> Result<(), Failure> {
        let f = File::create(&part).map_err(|e| Failure::new(format!("{}: {e}", path.display())))?;
        let mut out = Counted { out: BufWriter::with_capacity(1 << 18, f), bytes: 0 };
        out.put(&format!("{MARK}{}\n-- {}\n-- {}\n", kind.word(), line(of), line(&s.server())))?;
        for n in &b.notes {
            out.put(&format!("-- {}\n", line(n)))?;
        }
        out.put("\n")?;
        for x in &around.before {
            out.statement(x)?;
        }
        if rows {
            for t in &all {
                *lock(&progress.note) = t.name.clone();
                // What the database makes itself is not given to it.
                let made = |ty: &str| kind == Kind::Sqlserver && matches!(ty, "timestamp" | "rowversion");
                let names: Vec<&str> = t
                    .columns
                    .iter()
                    .filter(|c| c.generated.is_empty() && !made(&c.type_name.to_ascii_lowercase()))
                    .map(|c| &*c.name)
                    .collect();
                if names.is_empty() {
                    continue;
                }
                let list = |f: fn(&Syntax, &str) -> String| {
                    names.iter().map(|n| f(&syntax, n)).collect::<Vec<_>>().join(", ")
                };
                let table = syntax.name(&t.name);
                // Its partitions' rows are theirs.
                let only = if kind == Kind::Postgres { "ONLY " } else { "" };
                let query = format!("SELECT {} FROM {only}{}", list(Syntax::quoted), syntax.quoted(&t.name));
                let own = kind == Kind::Sqlserver && t.columns.iter().any(|c| c.identity);
                out.put("\n")?;
                if own {
                    out.statement(&format!("SET IDENTITY_INSERT {table} ON"))?;
                }
                let mut sink = Rows {
                    out: &mut out,
                    inserts: Inserts::new(kind, &table, Some(&list(Syntax::name)), "\n"),
                    columns: Vec::new(),
                    rows: 0,
                    progress,
                };
                s.run(&query, &mut sink)
                    .map_err(|e| Failure { message: format!("{}: {}", t.name, e.message), ..e })?;
                sink.inserts.end();
                let last = sink.inserts.take();
                b.rows += sink.rows;
                out.put(&last)?;
                if own {
                    out.statement(&format!("SET IDENTITY_INSERT {table} OFF"))?;
                }
            }
        }
        out.put("\n")?;
        for x in &around.after {
            out.statement(x)?;
        }
        out.put(END)?;
        b.bytes = out.bytes;
        let f = out.out.into_inner().map_err(|e| Failure::new(e.to_string()))?;
        f.sync_all().map_err(|e| Failure::new(e.to_string()))?;
        drop(f);
        std::fs::rename(&part, path).map_err(|e| Failure::new(format!("{}: {e}", path.display())))
    };
    let r = write(s, &mut b);
    if r.is_err() {
        let _ = std::fs::remove_file(&part);
    } else if matches!(kind, Kind::Nucleus | Kind::Postgres | Kind::Mysql | Kind::Mariadb) {
        let _ = texts(s, "COMMIT");
    }
    b.tables = all.len();
    r.map(|()| b)
}

const MARK: &str = "-- nucleus workbench backup of ";
/// Without it the file was cut short.
const END: &str = "-- end of the backup\n";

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
}

/// Statements of a file, read as they are needed.
struct Statements<R> {
    from: R,
    syntax: Syntax,
    rest: Vec<u8>,
    ready: std::collections::VecDeque<(u64, String)>,
    line: u64,
    ended: bool,
    first: bool,
    read: u64,
}

/// What a statement may have, so that a quote never closed does not take
/// the memory.
const LONGEST: usize = 512 << 20;

impl<R: Read> Statements<R> {
    fn new(from: R, syntax: Syntax) -> Self {
        Self {
            from,
            syntax,
            rest: Vec::new(),
            ready: Default::default(),
            line: 1,
            ended: false,
            first: true,
            read: 0,
        }
    }

    fn next(&mut self) -> Result<Option<(u64, String)>, String> {
        while self.ready.is_empty() && !self.ended {
            // Twice as much as is left over: a long statement is not read
            // through again and again.
            let want = (self.rest.len() * 2).max(1 << 20) as u64;
            let n = self.from.by_ref().take(want).read_to_end(&mut self.rest).map_err(|e| e.to_string())?;
            self.read += n as u64;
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
                self.line += whole[at..s.start].matches('\n').count() as u64;
                self.ready.push_back((self.line, whole[s.clone()].into()));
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

/// Runs a script's statements to the first that fails; where the database
/// can, all of them or none.
pub fn run(
    s: &mut dyn Session,
    kind: Option<Kind>,
    path: &Path,
    progress: &Progress,
) -> Result<Ran, Failure> {
    let why = |e: io::Error| Failure::new(format!("{}: {e}", path.display()));
    let mut f = File::open(path).map_err(why)?;
    let size = f.metadata().map_err(why)?.len();
    progress.of.store(size.max(1), Relaxed);
    whole(&mut f, size).map_err(Failure::new)?;
    let together = kind.is_some_and(|k| k.rules().together);
    let mysql = matches!(kind, Some(Kind::Mysql | Kind::Mariadb));
    if together {
        texts(s, if kind == Some(Kind::Sqlserver) { "BEGIN TRANSACTION" } else { "BEGIN" })?;
    }
    if mysql {
        // As its own tool's files ask in comments only it reads.
        texts(s, "SET FOREIGN_KEY_CHECKS = 0")?;
    }
    let mut all = Statements::new(f, s.caps().syntax);
    let mut out = Ran::default();
    let end = loop {
        if progress.stop.load(Relaxed) {
            break Err(Failure::new("stopped"));
        }
        let (line, sql) = match all.next() {
            Ok(Some(x)) => x,
            Ok(None) => break Ok(()),
            Err(e) => break Err(Failure::new(e)),
        };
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
        if together {
            // The file's own transactions are inside this one.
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
        if let Err(e) = s.run(&sql, &mut Nowhere) {
            break Err(e);
        }
        out.statements += 1;
        progress.done.store(all.read.saturating_sub(all.rest.len() as u64), Relaxed);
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
    Ok(out)
}

fn floor(s: &str, mut i: usize) -> usize {
    i = i.min(s.len());
    while !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

/// A backup of ours that was cut short is not begun.
fn whole(f: &mut File, size: u64) -> Result<(), String> {
    use std::io::{Seek, SeekFrom};
    let why = |e: io::Error| e.to_string();
    let mut head = vec![0; MARK.len()];
    let ours = f.read_exact(&mut head).is_ok() && head == MARK.as_bytes();
    if ours {
        let mut tail = vec![0; END.len()];
        f.seek(SeekFrom::Start(size.saturating_sub(END.len() as u64))).map_err(why)?;
        if f.read_exact(&mut tail).is_err() || tail != END.as_bytes() {
            return Err("this backup is not whole: its end is missing".into());
        }
    }
    f.seek(SeekFrom::Start(0)).map_err(why).map(drop)
}

/// Whose backup a file is, if it is one of ours.
pub fn whose(path: &Path) -> Option<String> {
    let mut head = Vec::new();
    File::open(path).ok()?.take(200).read_to_end(&mut head).ok()?;
    let head = String::from_utf8_lossy(&head);
    head.strip_prefix(MARK).and_then(|r| r.lines().next()).map(String::from)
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
        while let Some((line, sql)) = s.next().unwrap() {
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
