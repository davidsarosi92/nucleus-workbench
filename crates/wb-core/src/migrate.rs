// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! Tables with their rows from one database into another, page by page. A
//! table is there with all its rows or not at all; nothing already there is
//! replaced. What stands on the rows — indexes, checks, relations — comes
//! after them, each by itself: one the other database refuses is reported.

use std::sync::atomic::Ordering::Relaxed;

use arrow_array::cast::AsArray;
use arrow_array::types::Int64Type;
use arrow_array::{Array, RecordBatch};
use arrow_schema::{DataType, SchemaRef};
use serde::{Deserialize, Serialize};

use crate::design::{self, Column, Kind, TableDesign};
use crate::driver::*;
use crate::format;
use crate::script;
use crate::sort::Progress;
use crate::sql::{self, Plain, Syntax};
use crate::store::{ColumnInfo, lock};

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

/// In the source's own quotes.
fn table_sql(schema: &str, name: &str, s: &Syntax) -> String {
    if schema.is_empty() { s.quoted(name) } else { format!("{}.{}", s.quoted(schema), s.quoted(name)) }
}

/// The type a column gets, and whether it is only a stand-in.
pub(crate) fn type_for(from: &str, to: Kind) -> (String, bool) {
    let low = from.trim().to_ascii_lowercase();
    if let Some(e) = low.strip_prefix('_').or_else(|| low.strip_suffix("[]")) {
        let (t, stand_in) = type_for(e, to);
        return if stand_in { ("text".into(), true) } else { (format!("{t}[]"), false) };
    }
    let mut base = low.split('(').next().unwrap_or("").trim();
    // MariaDB puts a width between: bigint(20) unsigned.
    if low.contains(") unsigned") {
        base = match base {
            "tinyint" => "tinyint unsigned",
            "smallint" => "smallint unsigned",
            "int" | "integer" => "int unsigned",
            "bigint" => "bigint unsigned",
            other => other,
        };
    }
    let detail = low.find('(').and_then(|i| low[i..].find(')').map(|j| &low[i..=i + j])).unwrap_or("");
    if base.starts_with("timestamp") && low.contains("with") && !low.contains("without") {
        return ("timestamptz".into(), false);
    }
    // Oracle has one type for them all: by its digits it is one of these.
    if base == "number" && !detail.is_empty() {
        let n: Vec<i32> =
            detail.trim_matches(['(', ')']).split(',').filter_map(|n| n.trim().parse().ok()).collect();
        return match n[..] {
            [d] | [d, 0] if d < 5 => ("smallint".into(), false),
            [d] | [d, 0] if d < 10 => ("integer".into(), false),
            [d] | [d, 0] if d < 19 => ("bigint".into(), false),
            // Its scale may be more than all its digits, or less than none.
            [d, s] if s >= 0 && s <= d => (format!("numeric{detail}"), false),
            _ => ("numeric".into(), false),
        };
    }
    let t = match base {
        // MySQL's way to say yes or no, and what its drivers give for it.
        "tinyint" if detail == "(1)" => "boolean",
        "tinyint" | "smallint" | "int2" | "smallserial" | "year" | "tinyint unsigned" => "smallint",
        "int" | "integer" | "int4" | "serial" | "mediumint" | "smallint unsigned" => "integer",
        "bigint" | "int8" | "bigserial" | "int unsigned" | "integer unsigned" => "bigint",
        "bigint unsigned" => "numeric",
        "real" | "float4" | "binary_float" => "real",
        "float" | "double" | "double precision" | "float8" | "binary_double" => "double precision",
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
        "json" | "jsonb" if to == Kind::Postgres => "jsonb",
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
    kind: Kind,
    table: String,
    columns: String,
    infos: Vec<ColumnInfo>,
    rows: u64,
    /// Texts of no length: Oracle has none, and keeps NULL.
    empty: u64,
    progress: &'a Progress,
}

impl Sink for Pour<'_> {
    fn columns(&mut self, _: SchemaRef, c: Vec<ColumnInfo>) -> Result<(), Failure> {
        self.infos = c;
        Ok(())
    }
    fn batch(&mut self, b: RecordBatch) -> Result<Flow, Failure> {
        if b.num_rows() > 0 {
            if self.kind == Kind::Oracle {
                for a in b.columns() {
                    if let Some(a) = a.as_string_opt::<i32>() {
                        self.empty += a.iter().filter(|v| *v == Some("")).count() as u64;
                    }
                }
            }
            self.to.load(&self.table, &self.columns, &self.infos, &b)?;
            self.rows += b.num_rows() as u64;
            self.progress.step(b.num_rows()).map_err(|e| Failure::new(e.to_string()))?;
        }
        Ok(Flow::More)
    }
}

/// How the other database would have a name nobody put in quotes.
pub(crate) fn fold(name: &str, to: &Syntax) -> String {
    let plain = name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
    if to.plain == Plain::Upper && plain { name.to_ascii_uppercase() } else { name.into() }
}

/// Every name in quotes: what is no word here may be one there.
fn strict(s: &Syntax) -> Syntax {
    Syntax { plain: Plain::Never, ..s.clone() }
}

/// The longest text an index of `kind` takes everywhere it matters.
const KEYED: usize = 255;

/// The type a column has in `to`, and what is to be said about it.
fn column_type(
    from: Option<Kind>,
    own: &str,
    plain: &str,
    to: Kind,
    keyed: bool,
) -> (String, Option<String>) {
    let low = plain.trim().to_ascii_lowercase();
    let (_, stand_in) = type_for(plain, to);
    if from == Some(to) && (!stand_in || !matches!(to, Kind::Nucleus | Kind::Postgres)) {
        return (own.into(), None);
    }
    let mut ty = script::type_in(to, plain);
    // A text keeps its length where one without a length can do less.
    let (long, short, most) = match to {
        Kind::Mysql | Kind::Mariadb => ("longtext", "varchar", 1000),
        Kind::Sqlserver => ("nvarchar(max)", "nvarchar", 4000),
        Kind::Oracle => ("CLOB", "VARCHAR2", 1000),
        _ => ("", "", 0),
    };
    let mut note = stand_in.then(|| format!("{own} is kept as text"));
    if ty == long {
        let unit = if to == Kind::Oracle { " CHAR" } else { "" };
        let length = low
            .split_once('(')
            .filter(|(b, _)| b.contains("char"))
            .and_then(|(_, n)| n.split([')', ' ', ',']).next()?.trim().parse::<usize>().ok())
            .filter(|n| (1..=most).contains(n));
        if let Some(n) = length {
            ty = format!("{short}({n}{unit})");
        } else if keyed {
            ty = format!("{short}({KEYED}{unit})");
            note = Some(format!("at most {KEYED} characters there: it is in a key or an index"));
        }
    }
    if to == Kind::Sqlserver && ty == "varbinary(max)" && keyed {
        ty = "varbinary(900)".into();
    }
    if matches!(to, Kind::Mysql | Kind::Mariadb) {
        if ty == "longblob" && keyed {
            ty = "varbinary(255)".into();
        }
        if low.contains("with time zone") || low == "timestamptz" || low.starts_with("datetimeoffset") {
            note = Some("the moments are kept in UTC, without a zone".into());
        }
    }
    (ty, note)
}

/// An expression of one database as another writes it, if its parts are
/// known in both; `columns`: those it may name.
fn expression(e: &str, from: &Syntax, to: &Syntax, columns: &[String]) -> Option<String> {
    let mut out = String::new();
    let mut at = 0;
    let all = sql::tokens_in(e, from);
    let mut i = 0;
    while i < all.len() {
        let t = &all[i];
        let word = &e[t.span.clone()];
        let gap = &e[at..t.span.start];
        // `'x'::text` is PostgreSQL's way only.
        if word == ":" && all.get(i + 1).is_some_and(|n| &e[n.span.clone()] == ":") {
            i += 2;
            let mut some = false;
            while let Some(n) = all.get(i) {
                let w = &e[n.span.clone()];
                let part = matches!(
                    &*w.to_ascii_lowercase(),
                    "text"
                        | "character"
                        | "varying"
                        | "varchar"
                        | "bpchar"
                        | "numeric"
                        | "integer"
                        | "bigint"
                        | "smallint"
                        | "date"
                        | "timestamp"
                        | "time"
                        | "with"
                        | "without"
                        | "zone"
                        | "double"
                        | "precision"
                        | "real"
                        | "boolean"
                );
                if !part {
                    break;
                }
                some = true;
                at = n.span.end;
                i += 1;
            }
            if !some {
                return None;
            }
            continue;
        }
        out.push_str(gap);
        at = t.span.end;
        i += 1;
        let open = from.quotes.chars().next().unwrap_or('"');
        if word.starts_with('\'') {
            if from.backslash && word.contains('\\') {
                return None;
            }
            // SQL Server's N'…' leaves its letter in front.
            if to.backslash {
                out.push_str(&word.replace('\\', "\\\\"))
            } else {
                out.push_str(word)
            }
            continue;
        }
        let name = word.strip_prefix(open).map(|w| {
            let close = from.quotes.chars().nth(1).unwrap_or(open);
            w.strip_suffix(close).unwrap_or(w).to_string()
        });
        let known = |n: &str| {
            columns.iter().find(|c| *c == n).or_else(|| columns.iter().find(|c| c.eq_ignore_ascii_case(n)))
        };
        match (&name, known(name.as_deref().unwrap_or(word))) {
            (_, Some(c)) => out.push_str(&to.quoted(&fold(c, to))),
            (Some(_), None) => return None,
            (None, None) => {
                let up = word.to_ascii_uppercase();
                let next = all.get(i).map(|n| &e[n.span.clone()]);
                if word.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') {
                    if up == "N" && next.is_some_and(|n| n.starts_with('\'')) {
                        continue;
                    }
                    // Functions and settings differ: only words all share.
                    let shared = [
                        "AND", "OR", "NOT", "NULL", "IS", "IN", "BETWEEN", "LIKE", "ABS", "LOWER", "UPPER",
                        "COALESCE", "CASE", "WHEN", "THEN", "ELSE", "END",
                    ];
                    if !shared.contains(&&*up) {
                        return None;
                    }
                }
                out.push_str(word);
            }
        }
    }
    Some(out)
}

/// A default as `to` writes it.
fn default(d: &str, from: Option<Kind>, ty: &str, to: Kind) -> Option<String> {
    if from == Some(to) {
        return Some(d.into());
    }
    let from = from.map(Kind::syntax).unwrap_or_default();
    let e = expression(d, &from, &to.syntax(), &[]);
    let e = e.as_deref().unwrap_or(d).trim();
    let bare = e.trim_start_matches('(').trim_end_matches(')').trim();
    let up = d.trim_matches(['(', ')', ' ']).to_ascii_uppercase();
    let low = ty.to_ascii_lowercase();
    let boolean = matches!(&*low, "boolean" | "bit" | "tinyint(1)" | "number(1)");
    if boolean {
        let yes = match &*up {
            "TRUE" | "1" | "'T'" | "B'1'" => true,
            "FALSE" | "0" | "'F'" | "B'0'" => false,
            _ => return None,
        };
        return Some(
            match (low == "boolean", yes) {
                (true, true) => "true",
                (true, false) => "false",
                (false, true) => "1",
                (false, false) => "0",
            }
            .into(),
        );
    }
    let call = up.split('(').next().unwrap_or("").trim();
    let now = matches!(
        call,
        "NOW"
            | "CURRENT_TIMESTAMP"
            | "GETDATE"
            | "SYSDATETIME"
            | "SYSDATE"
            | "SYSTIMESTAMP"
            | "LOCALTIMESTAMP"
            | "GETUTCDATE"
            | "SYSUTCDATETIME"
            | "SYSDATETIMEOFFSET"
    ) && !up.contains([' ', '+', '-']);
    if now {
        return Some(match to {
            // As many places as the column has, or it is refused.
            Kind::Mysql | Kind::Mariadb if low == "datetime(6)" => "CURRENT_TIMESTAMP(6)".into(),
            Kind::Sqlserver => "SYSDATETIME()".into(),
            _ if low == "date" && !matches!(to, Kind::Oracle) => return None,
            _ => "CURRENT_TIMESTAMP".into(),
        });
    }
    let number = !bare.is_empty()
        && bare.bytes().any(|b| b.is_ascii_digit())
        && bare.bytes().all(|b| b.is_ascii_digit() || matches!(b, b'.' | b'-'));
    let text = bare.len() > 1
        && bare.starts_with('\'')
        && bare.ends_with('\'')
        && !bare[1..bare.len() - 1].replace("''", "").contains('\'');
    // Days are written otherwise in each.
    let day = low.contains("date") || low.contains("time") || low.contains("interval");
    if !number && (!text || day) {
        return None;
    }
    // A long text takes only what is computed.
    let long = to == Kind::Mysql && matches!(&*low, "longtext" | "json" | "longblob");
    Some(if long { format!("({bare})") } else { bare.into() })
}

/// A table as the other database is to have it.
struct Made {
    /// With its key, to be filled.
    table: TableDesign,
    /// What comes after the rows: the table with one more thing each.
    later: Vec<(String, TableDesign)>,
    /// Columns of the source whose values are taken.
    taken: Vec<String>,
    notes: Vec<String>,
    /// Rows without a value are alike to SQL Server's unique indexes, and to
    /// no other's: they are left out of them.
    unalike: bool,
}

fn translated(
    t: &Table,
    own: Option<&TableDesign>,
    from: &dyn Session,
    kind: Option<Kind>,
    to: Kind,
    known: &dyn Fn(&str) -> Option<TableDesign>,
) -> Made {
    let (from_syntax, syntax) = (from.caps().syntax, to.syntax());
    let rules = to.rules();
    let mut notes = Vec::new();
    let mut d = own.cloned().unwrap_or_else(|| TableDesign {
        name: t.name.clone(),
        key: t.columns.iter().filter(|c| c.primary_key).map(|c| c.name.clone()).collect(),
        columns: t
            .columns
            .iter()
            .map(|c| Column {
                name: c.name.clone(),
                type_name: c.type_name.clone(),
                nullable: c.nullable,
                ..Column::default()
            })
            .collect(),
        ..TableDesign::default()
    });
    let same = kind == Some(to);
    let names: Vec<String> = d.columns.iter().map(|c| c.name.clone()).collect();
    let f = |n: &str| fold(n, &syntax);
    let all = |v: &[String]| v.iter().map(|n| f(n)).collect::<Vec<_>>();
    let keyed = |n: &String| {
        d.key.contains(n)
            || d.indexes.iter().any(|i| !i.special && i.columns.contains(n))
            || d.foreign_keys.iter().any(|k| k.columns.contains(n))
    };
    let mut columns = Vec::new();
    let mut taken = Vec::new();
    if !same {
        // There a check is the table's; that a text is JSON the type says.
        let own = d.columns.iter().filter(|c| !c.check.is_empty() && !c.check.starts_with("json_valid("));
        let own = own.map(|c| design::Check {
            was: None,
            name: format!("{}_{}_check", d.name, c.name),
            expression: c.check.clone(),
            ..design::Check::default()
        });
        d.checks.extend(own.collect::<Vec<_>>());
    }
    for c in &d.columns {
        // The server's own mark on a row: it makes a new one.
        let mark = kind == Some(Kind::Sqlserver)
            && matches!(&*c.type_name.to_ascii_lowercase(), "timestamp" | "rowversion");
        let plain = from.type_elsewhere(&c.type_name).unwrap_or_else(|| c.type_name.clone());
        let (type_name, note) = column_type(kind, &c.type_name, &plain, to, keyed(&c.name));
        if let Some(n) = note {
            notes.push(format!("{}: {n}", c.name));
        }
        let mut n = Column {
            // As if read from there: what comes later is told from it.
            was: Some(f(&c.name)),
            name: f(&c.name),
            nullable: c.nullable,
            comment: if rules.comments { c.comment.clone() } else { String::new() },
            type_name,
            check: if same { c.check.clone() } else { String::new() },
            ..Column::default()
        };
        if !(same && (mark || !c.generated.is_empty())) {
            taken.push(c.name.clone());
        }
        if !c.generated.is_empty() {
            if same {
                (n.generated, n.extra) = (c.generated.clone(), c.extra.clone());
            } else {
                notes.push(format!("{}: its values are taken, not how they are computed", c.name));
            }
            columns.push(n);
            continue;
        }
        if same && to != Kind::Sqlserver {
            n.extra = c.extra.clone();
        } else if c.extra.to_ascii_lowercase().contains("on update") {
            notes.push(format!("{}: it no longer changes by itself ({})", c.name, c.extra));
        }
        let serial = c.default.to_ascii_lowercase().starts_with("nextval(");
        let whole = ["int", "bigint", "smallint", "integer"].iter().any(|t| n.type_name.starts_with(t))
            || (to == Kind::Oracle && n.type_name.starts_with("NUMBER"));
        let first = d.key.first() == Some(&c.name);
        if c.identity || serial {
            // MySQL numbers only what a key begins with.
            let can = rules.identity && whole && (first || !matches!(to, Kind::Mysql | Kind::Mariadb));
            if can {
                n.identity = true;
            } else {
                notes.push(format!("{}: new rows are not numbered by themselves there", c.name));
            }
        } else if !c.default.is_empty() {
            match default(&c.default, kind, &n.type_name, to) {
                Some(v) => n.default = v,
                None => notes.push(format!("{}: its default is left out ({})", c.name, c.default)),
            }
        }
        columns.push(n);
    }
    let mut table = TableDesign {
        name: f(&d.name),
        comment: if rules.comments { std::mem::take(&mut d.comment) } else { String::new() },
        columns,
        key: all(&d.key),
        ..TableDesign::default()
    };
    if to == Kind::Oracle && table.key.is_empty() {
        table.key_name.clear();
    }

    let mut later = Vec::new();
    for i in &d.indexes {
        let expressions = i.columns.iter().any(|c| c.starts_with('('));
        let usual = i.method.is_empty() || i.method.eq_ignore_ascii_case("btree");
        if i.special || (!same && (expressions || !usual)) {
            notes.push(format!("the index {} is left out: it is of this database's own kind", i.name));
            continue;
        }
        // Unique among some of the rows is not unique among all.
        if !i.condition.is_empty() && !(same && rules.partial) {
            notes.push(format!("the index {} is left out: it is of some of the rows only", i.name));
            continue;
        }
        let mut n = design::Index {
            condition: i.condition.clone(),
            name: f(&i.name),
            columns: all(&i.columns),
            unique: i.unique,
            method: if same { i.method.clone() } else { String::new() },
            // What relations refer to is a constraint there.
            constraint: i.constraint || (i.unique && to == Kind::Oracle),
            ..design::Index::default()
        };
        let nullable = |n: &String| table.columns.iter().any(|c| c.name == *n && c.nullable);
        if matches!(to, Kind::Mysql | Kind::Mariadb)
            || (to == Kind::Sqlserver && n.columns.iter().any(nullable))
        {
            n.constraint = false;
        }
        let mut one = table.clone();
        one.indexes = vec![n];
        later.push((format!("the index {}", i.name), one));
    }
    for c in &d.checks {
        let e = if same {
            Some(c.expression.clone())
        } else {
            expression(&c.expression, &from_syntax, &syntax, &names)
        };
        let Some(e) = e else {
            notes.push(format!("the check {} is left out: {}", c.name, c.expression));
            continue;
        };
        let mut one = table.clone();
        one.checks = vec![design::Check { name: f(&c.name), expression: e, ..design::Check::default() }];
        later.push((format!("the check {}", c.name), one));
    }
    for k in &d.foreign_keys {
        let what = format!("the relation ({}) to {}", k.columns.join(", "), k.to);
        let Some(there) = known(&k.to).filter(|_| k.to_schema.is_empty()) else {
            notes.push(format!("{what} is left out: {} is not there", k.to));
            continue;
        };
        let mut n = design::Reference {
            name: f(&k.name),
            columns: all(&k.columns),
            to: there.name,
            to_columns: all(&k.to_columns),
            late: if rules.late { k.late.clone() } else { String::new() },
            ..design::Reference::default()
        };
        if !k.late.is_empty() && !rules.late {
            notes.push(format!("{}: it is looked at at once, not when a transaction ends", k.name));
        }
        for (what, a, can, into) in [
            ("deleted", &k.on_delete, &rules.on_delete, &mut n.on_delete),
            ("changed", &k.on_update, &rules.on_update, &mut n.on_update),
        ] {
            // Both words refuse it.
            let a = if a == "restrict" && !can.contains(&"restrict") { "no action" } else { a };
            if a.is_empty() || a == "no action" || can.contains(&a) {
                *into = a.into();
            } else {
                notes.push(format!("{}: nothing follows when a row of {} is {what} (was {a})", k.name, k.to));
            }
        }
        let mut one = table.clone();
        one.foreign_keys = vec![n];
        later.push((what, one));
    }
    Made { table, later, taken, notes, unalike: to == Kind::Sqlserver && !same }
}

fn one(
    from: &mut dyn Session,
    to: &mut dyn Session,
    t: &Table,
    made: &Made,
    exists: Option<&Table>,
    (kind, append): (Kind, bool),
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
    let syntax = from.caps().syntax;
    let there = kind.syntax();
    let source = table_sql(&t.schema, &t.name, &syntax);
    let target = there.quoted(&made.table.name);
    // Where a table made ends a transaction, it is made before it.
    let apart = matches!(kind, Kind::Mysql | Kind::Mariadb | Kind::Oracle);
    let begin = if kind == Kind::Sqlserver { "BEGIN TRANSACTION" } else { "BEGIN" };
    if !apart {
        run(to, begin)?;
    }
    if let Some(e) = exists {
        let missing: Vec<&str> = made
            .taken
            .iter()
            .map(|n| &**n)
            .filter(|n| !e.columns.iter().any(|c| c.name == fold(n, &there)))
            .collect();
        if !missing.is_empty() {
            return Err(Failure::new(format!("the table there has no column {}", missing.join(", "))));
        }
    } else {
        report.notes.clone_from(&made.notes);
        let s = design::script(kind, &strict(&there), &[], None, Some(&made.table)).map_err(Failure::new)?;
        for sql in &s.statements {
            if let Err(e) = run(to, sql) {
                // Only a table this copy has made is taken away again.
                if apart && sql != &s.statements[0] {
                    let _ = run(to, &format!("DROP TABLE {target}"));
                }
                return Err(e);
            }
        }
    }
    let mut fill = || -> Result<(u64, u64), Failure> {
        if apart {
            run(to, begin)?;
        }
        let count = format!("SELECT count(*) FROM {target}");
        let before = if exists.is_some() { run(to, &count)?.unwrap_or(0) } else { 0 };
        // It numbers rows by itself unless it is told.
        let own = kind == Kind::Sqlserver
            && if exists.is_some() {
                let sql = format!(
                    "SELECT count(*) FROM sys.identity_columns WHERE object_id = OBJECT_ID(N'{}')",
                    target.replace('\'', "''")
                );
                run(to, &sql)?.unwrap_or(0) > 0
            } else {
                made.table.columns.iter().any(|c| c.identity)
            };
        if own {
            run(to, &format!("SET IDENTITY_INSERT {target} ON"))?;
        }
        let names: Vec<String> = made.taken.iter().map(|n| syntax.quoted(n)).collect();
        let mut pour = Pour {
            to: &mut *to,
            kind,
            table: target.clone(),
            columns: made.taken.iter().map(|n| there.quoted(&fold(n, &there))).collect::<Vec<_>>().join(", "),
            infos: Vec::new(),
            rows: 0,
            empty: 0,
            progress,
        };
        let r = from.run(&format!("SELECT {} FROM {source}", names.join(", ")), &mut pour);
        let (rows, empty) = (pour.rows, pour.empty);
        if own {
            let off = run(to, &format!("SET IDENTITY_INSERT {target} OFF"));
            if r.is_ok() {
                off?;
            }
        }
        if let Err(mut e) = r {
            if empty > 0 && e.message.contains("ORA-01400") {
                e.message += " (Oracle knows no empty text: it takes one for NULL)";
            }
            return Err(e);
        }
        let after = run(to, &count)?.unwrap_or(0);
        if after != before + rows {
            return Err(Failure::new(format!(
                "{rows} rows were read but {} arrived",
                after.saturating_sub(before)
            )));
        }
        run(to, "COMMIT")?;
        Ok((rows, empty))
    };
    match fill() {
        Ok((rows, empty)) => {
            report.rows = rows;
            if empty > 0 {
                report.notes.push(format!("{empty} empty texts are NULL there: Oracle knows none"));
            }
            Ok(report)
        }
        Err(e) => {
            if apart && !e.lost {
                let _ = run(to, "ROLLBACK");
                if exists.is_none() {
                    let _ = run(to, &format!("DROP TABLE {target}"));
                }
            }
            Err(e)
        }
    }
}

/// New rows are numbered from where the copied ones end.
fn go_on(to: &mut dyn Session, kind: Kind, t: &TableDesign) -> Result<(), Failure> {
    let syntax = kind.syntax();
    for c in t.columns.iter().filter(|c| c.identity) {
        let (table, column) = (syntax.quoted(&t.name), syntax.quoted(&c.name));
        let text = |s: &str| s.replace('\'', "''");
        match kind {
            Kind::Postgres => run(
                to,
                &format!(
                    "SELECT setval(pg_get_serial_sequence('{}', '{}'), max({column})) FROM {table} HAVING max({column}) > 0",
                    text(&table),
                    text(&c.name)
                ),
            )?,
            Kind::Oracle => run(
                to,
                &format!(
                    "ALTER TABLE {table} MODIFY ({column} GENERATED BY DEFAULT AS IDENTITY (START WITH LIMIT VALUE))"
                ),
            )?,
            // The others go on from the highest by themselves.
            _ => None,
        };
    }
    Ok(())
}

/// Copies the tables, then what stands on their rows.
pub fn migrate(
    from: &mut dyn Session,
    to: &mut dyn Session,
    plan: &Plan,
    progress: &Progress,
) -> Result<Vec<Report>, Failure> {
    let Some(kind) = to.caps().design.map(|r| r.kind) else {
        return Err(Failure::new("this database can be copied from, but not into"));
    };
    let source_kind = from.caps().design.map(|r| r.kind);
    let (source, there) = (from.catalog()?, to.catalog()?);
    let designs = match source_kind {
        Some(k) => design::read(from, k)?,
        None => Vec::new(),
    };
    // All tables as they are at one moment.
    let mut held = true;
    match source_kind {
        Some(Kind::Nucleus) => drop(run(from, "BEGIN READ ONLY")?),
        Some(Kind::Postgres) => {
            run(from, "BEGIN")?;
            run(from, "SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")?;
        }
        _ => held = false,
    }
    let syntax = from.caps().syntax;
    let mut tables = Vec::new();
    let mut total = 0;
    for (schema, name) in &plan.tables {
        let t = source
            .tables
            .iter()
            .find(|t| t.schema == *schema && t.name == *name)
            .ok_or_else(|| Failure::new(format!("{name}: no such table")))?;
        total +=
            run(from, &format!("SELECT count(*) FROM {}", table_sql(schema, name, &syntax)))?.unwrap_or(0);
        tables.push(t);
    }
    progress.of.store(total.max(1), Relaxed);
    let names = kind.syntax();
    let there_already =
        |n: &str| there.tables.iter().find(|x| x.schema.is_empty() && x.name == fold(n, &names));
    let known = |n: &str| {
        (tables.iter().any(|t| t.name == n) || there_already(n).is_some())
            .then(|| TableDesign { name: fold(n, &names), ..TableDesign::default() })
    };
    let made: Vec<Made> = tables
        .iter()
        .map(|t| {
            let own = designs.iter().find(|d| t.schema.is_empty() && d.name == t.name);
            let mut m = translated(t, own, from, source_kind, kind, &known);
            // Only its drivers' word for it: the relations are there too.
            if own.is_none() {
                m.notes.push(
                    "only its columns, key and relations are known, as far as its driver tells them: \
                     indexes, defaults and checks are not taken"
                        .into(),
                );
                for k in source.foreign_keys.iter().filter(|k| t.schema.is_empty() && k.of(t)) {
                    let Some(other) = known(&k.references) else { continue };
                    let mut one = m.table.clone();
                    let all = |v: &[String]| v.iter().map(|n| fold(n, &names)).collect::<Vec<_>>();
                    one.foreign_keys = vec![design::Reference {
                        columns: all(&k.columns),
                        to: other.name,
                        to_columns: all(&k.referenced_columns),
                        ..design::Reference::default()
                    }];
                    m.later
                        .push((format!("the relation ({}) to {}", k.columns.join(", "), k.references), one));
                }
            }
            m
        })
        .collect();
    let mut reports: Vec<Report> = Vec::new();
    for (t, m) in tables.iter().zip(&made) {
        *lock(&progress.note) = t.name.clone();
        let r = if reports.iter().any(|r| r.table == t.name) {
            Err(Failure::new("another table of this name was copied"))
        } else {
            one(from, to, t, m, there_already(&t.name), (kind, plan.append), progress)
        };
        // One left alone has begun nothing.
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
    if held {
        let _ = run(from, "COMMIT");
    }
    // Relations last: what they refer to is unique by then.
    for relations in [false, true] {
        for ((t, m), i) in tables.iter().zip(&made).zip(0..) {
            if reports[i].state != State::Copied || there_already(&t.name).is_some() {
                continue;
            }
            if !relations && let Err(e) = go_on(to, kind, &m.table) {
                reports[i].notes.push(format!("new rows are numbered from the start: {}", e.message));
            }
            for (what, with) in m.later.iter().filter(|(_, d)| d.foreign_keys.is_empty() != relations) {
                if progress.stop.load(Relaxed) {
                    return Err(Failure::new("stopped: the rows are there, not all that stands on them"));
                }
                *lock(&progress.note) = format!("{}: {what}", t.name);
                let mut r = add(to, kind, &names, m, with);
                // Names of indexes belong to the table in one database, to
                // all of them in another.
                if r.is_err() && !relations {
                    let mut other = with.clone();
                    for i in &mut other.indexes {
                        i.name = format!("{}_{}", m.table.name, i.name);
                    }
                    for c in &mut other.checks {
                        c.name = format!("{}_{}", m.table.name, c.name);
                    }
                    if add(to, kind, &names, m, &other).is_ok() {
                        r = Ok(());
                    }
                }
                if let Err(e) = r {
                    if e.lost {
                        return Err(e);
                    }
                    reports[i].notes.push(format!("{what} is left out: {}", e.message));
                }
            }
        }
    }
    Ok(reports)
}

fn add(
    to: &mut dyn Session,
    kind: Kind,
    syntax: &Syntax,
    made: &Made,
    with: &TableDesign,
) -> Result<(), Failure> {
    let s =
        design::script(kind, &strict(syntax), &[], Some(&made.table), Some(with)).map_err(Failure::new)?;
    for mut sql in s.statements {
        if let Some(i) = with.indexes.first().filter(|i| i.unique && !i.constraint && made.unalike) {
            let nullable: Vec<String> = i
                .columns
                .iter()
                .filter(|n| with.columns.iter().any(|c| c.name == **n && c.nullable))
                .map(|n| format!("{} IS NOT NULL", syntax.quoted(n)))
                .collect();
            if !nullable.is_empty() {
                sql += &format!(" WHERE {}", nullable.join(" AND "));
            }
        }
        run(to, &sql)?;
    }
    Ok(())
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
        let n = |t: &str| type_for(t, Kind::Nucleus);
        assert_eq!(n("int4"), ("integer".into(), false));
        assert_eq!(n("numeric(10,2)"), ("numeric(10,2)".into(), false));
        assert_eq!(n("_text"), ("text[]".into(), false));
        assert_eq!(n("VARCHAR(20)"), ("text".into(), false));
        assert_eq!(n("tsvector"), ("text".into(), true));
        assert_eq!(type_for("json", Kind::Postgres).0, "jsonb");
        assert_eq!(n("tinyint(1)").0, "boolean");
        assert_eq!(n("bigint(20) unsigned").0, "numeric");
        assert_eq!(n("int(10) unsigned").0, "bigint");
        assert_eq!(n("TIMESTAMP(6) WITH TIME ZONE").0, "timestamptz");
        assert_eq!(n("timestamp(3) without time zone").0, "timestamp");
        for (from, to) in [
            ("(4)", "smallint"),
            ("(9,0)", "integer"),
            ("(10)", "bigint"),
            ("(19)", "numeric"),
            ("(12,2)", "numeric(12,2)"),
            ("(3,5)", "numeric"),
        ] {
            assert_eq!(n(&format!("NUMBER{from}")), (to.into(), false));
        }
        let c = |from: &str, to| column_type(None, from, from, to, false).0;
        assert_eq!(c("varchar(50)", Kind::Mysql), "varchar(50)");
        assert_eq!(c("character varying(50)", Kind::Oracle), "VARCHAR2(50 CHAR)");
        assert_eq!(c("nvarchar(max)", Kind::Mariadb), "longtext");
        assert_eq!(column_type(None, "text", "text", Kind::Sqlserver, true).0, "nvarchar(255)");
        assert_eq!(
            column_type(Some(Kind::Mysql), "enum('a')", "enum('a')", Kind::Mysql, false).0,
            "enum('a')"
        );
    }

    #[test]
    fn expressions() {
        let (pg, my, ms, or) =
            (Kind::Postgres.syntax(), Kind::Mysql.syntax(), Kind::Sqlserver.syntax(), Kind::Oracle.syntax());
        let columns = ["price".to_string(), "Kind".to_string()];
        let e = |s: &str, a: &Syntax, b: &Syntax| expression(s, a, b, &columns);
        assert_eq!(
            e("price > 0 AND \"Kind\" <> 'a'::text", &pg, &my).unwrap(),
            "`price` > 0 AND `Kind` <> 'a'"
        );
        assert_eq!(
            e("[price]>(0) OR [Kind]=N'it''s'", &ms, &pg).unwrap(),
            "\"price\">(0) OR \"Kind\"='it''s'"
        );
        assert_eq!(e("price > 0", &pg, &or).unwrap(), "\"PRICE\" > 0");
        assert_eq!(e("`price` in (1,2)", &my, &ms).unwrap(), "[price] in (1,2)");
        // What only one of them knows is not guessed at.
        for x in ["price ~ 'a'::regclass", "length(price) > 3", "other > 1"] {
            assert_eq!(e(x, &pg, &my), None, "{x}");
        }
    }

    #[test]
    fn defaults() {
        let d = |v: &str, from, ty: &str, to| default(v, Some(from), ty, to);
        let (pg, my, ms, or) = (Kind::Postgres, Kind::Mysql, Kind::Sqlserver, Kind::Oracle);
        assert_eq!(d("'x'::text", pg, "varchar(9)", my).unwrap(), "'x'");
        assert_eq!(d("'x'::text", pg, "longtext", my).unwrap(), "('x')");
        assert_eq!(d("(0)", ms, "integer", pg).unwrap(), "0");
        assert_eq!(d("(1)", ms, "boolean", pg).unwrap(), "true");
        assert_eq!(d("true", pg, "bit", ms).unwrap(), "1");
        assert_eq!(d("now()", pg, "datetime(6)", my).unwrap(), "CURRENT_TIMESTAMP(6)");
        assert_eq!(d("getdate()", ms, "timestamp", pg).unwrap(), "CURRENT_TIMESTAMP");
        assert_eq!(d("SYSDATE", or, "timestamp", pg).unwrap(), "CURRENT_TIMESTAMP");
        assert_eq!(d("now() + '1 day'::interval", pg, "datetime2", ms), None);
        assert_eq!(d("gen_random_uuid()", pg, "char(36)", my), None);
        assert_eq!(d("'2024-01-01'::date", pg, "date", my), None);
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
