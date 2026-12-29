// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! What looks wrong with the rows of a table: values that are missing,
//! repeated, far from the others, or written in more than one way. Each with
//! the query that shows the rows. It only reads, and in SQL that every
//! database has.

use serde::Serialize;

use crate::design::Kind;
use crate::design::texts;
use crate::driver::{Failure, Session, Table};
use crate::migrate::type_for;
use crate::sort::Progress;
use crate::sql::Syntax;

/// What is odd about a column.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Oddity {
    /// NULL in some rows.
    Missing,
    /// Texts with nothing in them.
    Blank,
    /// The same in every row.
    Same,
    /// Nearly all differ, and a few do not.
    Repeated,
    /// Far from the others.
    Far,
    /// The same but for capitals, or for spaces at an end.
    Spelled,
    /// Days long ago, or yet to come.
    Day,
    /// What it refers to is not there.
    Lost,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Finding {
    pub column: String,
    pub what: Oddity,
    /// Rows, or for `Spelled` values.
    pub count: u64,
    /// More of it: the farthest value, the one that is everywhere.
    pub detail: String,
    /// Shows the rows.
    pub sql: String,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Quality {
    pub rows: u64,
    pub columns: usize,
    pub findings: Vec<Finding>,
    /// Columns that could not be looked at, and why.
    pub notes: Vec<String>,
}

fn number(s: &str) -> Option<f64> {
    s.trim().parse().ok().filter(|n: &f64| n.is_finite())
}

/// So that it is read as it was meant, and by a person too.
fn short(n: f64) -> String {
    let s = format!("{n:.2}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// How a day is written there.
fn day(kind: Option<Kind>, syntax: &Syntax, d: &str) -> String {
    match kind {
        Some(Kind::Sqlserver) => format!("CAST('{d}' AS date)"),
        _ if syntax.text_dates => format!("'{d}'"),
        _ => format!("DATE '{d}'"),
    }
}

struct Column<'a> {
    name: &'a str,
    sql: String,
    from: &'a str,
}

impl Column<'_> {
    fn found(&self, what: Oddity, count: u64, detail: String, filter: &str) -> Finding {
        let sql = format!("SELECT * FROM {} WHERE {filter}", self.from);
        Finding { column: self.name.into(), what, count, detail, sql }
    }
}

fn counts(s: &mut dyn Session, sql: &str) -> Result<Vec<String>, Failure> {
    texts(s, sql)?.into_iter().next().ok_or_else(|| Failure::new("no answer"))
}

fn count(v: &str) -> u64 {
    number(v).map_or(0, |n| n as u64)
}

/// Looks at every column of `table` in turn; `today` as days since 1970.
pub fn look(
    s: &mut dyn Session,
    kind: Option<Kind>,
    schema: &str,
    table: &str,
    today: i64,
    p: &Progress,
) -> Result<Quality, Failure> {
    let all = s.catalog()?;
    let t: &Table = all
        .tables
        .iter()
        .find(|t| t.name == table && t.schema == schema)
        .ok_or_else(|| Failure::new(format!("there is no table {table}")))?;
    let syntax = s.caps().syntax;
    let from = syntax.path(schema, table);
    let mut out = Quality { columns: t.columns.len(), ..Quality::default() };
    p.of.store(t.columns.len() as u64, std::sync::atomic::Ordering::Relaxed);
    out.rows = count(&counts(s, &format!("SELECT count(*) FROM {from}"))?[0]);
    if out.rows == 0 {
        return Ok(out);
    }
    let keys = t.columns.iter().filter(|c| c.primary_key).count();
    for c in &t.columns {
        *p.note.lock().unwrap() = c.name.clone();
        let one = Column { name: &c.name, sql: syntax.name(&c.name), from: &from };
        let key = c.primary_key && keys == 1;
        let refers = all.foreign_keys.iter().any(|f| f.of(t) && f.columns.contains(&c.name));
        match column(s, kind, &syntax, &one, &c.type_name, (key, refers), out.rows, today) {
            Ok(f) => out.findings.extend(f),
            // One type it has no order for, say; the others are looked at.
            Err(e) if !e.lost => out.notes.push(format!("{}: {}", c.name, e.message)),
            Err(e) => return Err(e),
        }
        p.step(1).map_err(|e| Failure::new(e.to_string()))?;
    }
    for f in all.foreign_keys.iter().filter(|f| f.of(t)) {
        let Some(to) = all.referred(f) else { continue };
        let pairs: Vec<String> = (f.columns.iter().zip(&f.referenced_columns))
            .map(|(a, b)| format!("p.{} = {from}.{}", syntax.name(b), syntax.name(a)))
            .collect();
        let given: Vec<String> =
            f.columns.iter().map(|a| format!("{} IS NOT NULL", syntax.name(a))).collect();
        let filter = format!(
            "{} AND NOT EXISTS (SELECT 1 FROM {} p WHERE {})",
            given.join(" AND "),
            syntax.path(&to.schema, &to.name),
            pairs.join(" AND ")
        );
        match counts(s, &format!("SELECT count(*) FROM {from} WHERE {filter}")) {
            Ok(n) if count(&n[0]) > 0 => {
                let c = Column { name: &f.columns.join(", "), sql: String::new(), from: &from };
                out.findings.push(c.found(Oddity::Lost, count(&n[0]), f.references.clone(), &filter));
            }
            Err(e) if e.lost => return Err(e),
            Err(e) => out.notes.push(format!("{}: {}", f.columns.join(", "), e.message)),
            Ok(_) => {}
        }
    }
    Ok(out)
}

#[allow(clippy::too_many_arguments)]
fn column(
    s: &mut dyn Session,
    kind: Option<Kind>,
    syntax: &Syntax,
    c: &Column,
    type_name: &str,
    (key, refers): (bool, bool),
    rows: u64,
    today: i64,
) -> Result<Vec<Finding>, Failure> {
    let (n, from) = (&c.sql, c.from);
    let mut out = Vec::new();
    let low = type_name.to_ascii_lowercase();
    let (ty, _) = type_for(type_name, Kind::Nucleus);
    let base = ty.split('(').next().unwrap_or("");
    // Those a database neither orders nor compares.
    let large = ["clob", "ntext", "image", "json", "xml", "vector", "blob"].iter().any(|w| low.contains(w))
        || low == "text" && matches!(kind, Some(Kind::Sqlserver))
        || ty.ends_with("[]")
        || base == "bytea";
    let a = if large {
        let r = counts(s, &format!("SELECT count({n}) FROM {from}"))?;
        [r[0].clone(), String::new()]
    } else {
        let r = counts(s, &format!("SELECT count({n}), count(DISTINCT {n}) FROM {from}"))?;
        [r[0].clone(), r[1].clone()]
    };
    let given = count(&a[0]);
    if given < rows {
        out.push(c.found(Oddity::Missing, rows - given, String::new(), &format!("{n} IS NULL")));
    }
    if large || given == 0 {
        return Ok(out);
    }
    let differ = count(&a[1]);
    if differ == 1 && given > 1 && given == rows {
        let v = counts(s, &format!("SELECT min({n}) FROM {from}"))
            .map(|r| r[0].chars().take(80).collect())
            .unwrap_or_default();
        out.push(c.found(Oddity::Same, given, v, &format!("{n} IS NOT NULL")));
    }
    // Of a hundred, one may be there twice before it is taken for a thing
    // that is meant to repeat.
    if !key && differ < given && given >= 20 && (given - differ) * 50 <= given {
        let again = format!("{n} IN (SELECT {n} FROM {from} GROUP BY {n} HAVING count(*) > 1)");
        let r = counts(s, &format!("SELECT count(*) FROM {from} WHERE {again}"))?;
        out.push(c.found(Oddity::Repeated, count(&r[0]), String::new(), &again));
    }
    match base {
        "smallint" | "integer" | "bigint" | "numeric" | "real" | "double precision" if !key && !refers => {
            // Summed as they are, whole numbers may not fit.
            let x = format!("({n} * 1.0)");
            let r = counts(s, &format!("SELECT avg({x}), avg({x} * {x}), min({n}), max({n}) FROM {from}"))?;
            if let (Some(mean), Some(squares), Some(min), Some(max)) =
                (number(&r[0]), number(&r[1]), number(&r[2]), number(&r[3]))
            {
                let off = (squares - mean * mean).max(0.0).sqrt() * 5.0;
                let (a, b) = (mean - off, mean + off);
                if off > 0.0 && given >= 30 && (min < a || max > b) {
                    let f = format!("({n} < {a:.4} OR {n} > {b:.4})");
                    let r = counts(s, &format!("SELECT count(*) FROM {from} WHERE {f}"))?;
                    let farthest = if max - mean > mean - min { max } else { min };
                    out.push(c.found(Oddity::Far, count(&r[0]), short(farthest), &f));
                }
            }
        }
        "date" | "timestamp" | "timestamptz" => {
            let (a, b) = ("1900-01-01", crate::seed::day(today + 366 * 5));
            let f = format!("({n} < {} OR {n} > {})", day(kind, syntax, a), day(kind, syntax, &b));
            let r = counts(s, &format!("SELECT count(*) FROM {from} WHERE {f}"))?;
            if count(&r[0]) > 0 {
                out.push(c.found(Oddity::Day, count(&r[0]), format!("{a} … {b}"), &f));
            }
        }
        "text" => {
            // For Oracle an empty text is NULL, and was counted.
            let blank = format!("({n} IS NOT NULL AND trim({n}) = '')");
            let r = counts(s, &format!("SELECT count(*) FROM {from} WHERE {blank}"))?;
            if count(&r[0]) > 0 {
                out.push(c.found(Oddity::Blank, count(&r[0]), String::new(), &blank));
            }
            // Among many that differ it says little, and takes long.
            if differ > 1 && differ <= 50_000 {
                let same = format!("lower(trim({n}))");
                // Grouped in a query of its own: MySQL does not see through it
                // otherwise.
                let twice = format!(
                    "SELECT k FROM (SELECT {same} AS k, {} AS v FROM {from}) x GROUP BY k \
                     HAVING count(DISTINCT v) > 1",
                    exact(kind, n)
                );
                let f = format!("{same} IN ({twice})");
                let r = counts(s, &format!("SELECT count(DISTINCT {same}) FROM {from} WHERE {f}"))?;
                if count(&r[0]) > 0 {
                    let mut one = c.found(Oddity::Spelled, count(&r[0]), String::new(), &f);
                    one.sql += &format!(" ORDER BY {same}");
                    out.push(one);
                }
            }
        }
        _ => {}
    }
    Ok(out)
}

/// A text so that capitals count: MySQL and SQL Server pass over them.
fn exact(kind: Option<Kind>, n: &str) -> String {
    match kind {
        Some(Kind::Mysql | Kind::Mariadb) => format!("CAST({n} AS BINARY)"),
        Some(Kind::Sqlserver) => format!("CAST({n} AS varbinary(4000))"),
        _ => n.into(),
    }
}
