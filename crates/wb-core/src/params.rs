// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! Queries with parameters: `:name` in a statement, filled in as a literal
//! of the database it is for; and which of the statements run again and
//! again would be better as one.

use std::collections::HashSet;
use std::ops::Range;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::design::Kind as Db;
use crate::driver::Catalog;
use crate::sql::{self, Kind, Syntax, Token};
use crate::{migrate, script};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Type {
    #[default]
    Text,
    Number,
    Date,
    Timestamp,
    Boolean,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct Param {
    pub name: String,
    #[serde(rename = "type")]
    pub kind: Type,
    /// A list, for `IN (:name)`: between commas, or one a line.
    pub many: bool,
    pub null: bool,
    /// `None`: not given yet.
    pub value: Option<String>,
}

/// A statement's tokens without comments; a text with doubled quotes is one.
fn words(text: &str, syntax: &Syntax) -> Vec<Token> {
    let mut out: Vec<Token> = Vec::new();
    for t in sql::tokens_in(text, syntax) {
        match out.last_mut() {
            _ if t.kind == Kind::Comment => {}
            Some(l) if l.kind == Kind::Text && t.kind == Kind::Text && l.span.end == t.span.start => {
                l.span.end = t.span.end;
            }
            _ => out.push(t),
        }
    }
    out
}

/// Where a parameter stands, and what it is called. In a block a colon is
/// the block's own.
fn places(text: &str, syntax: &Syntax) -> Vec<(Range<usize>, String)> {
    let mut out = Vec::new();
    for s in sql::statements_in(text, syntax) {
        let part = &text[s.clone()];
        if syntax.blocks && sql::block(part, syntax) {
            continue;
        }
        for t in sql::tokens_in(part, syntax) {
            if t.kind == Kind::Parameter && part[t.span.clone()].starts_with(':') {
                let name = part[t.span.start + 1..t.span.end].to_string();
                out.push((s.start + t.span.start..s.start + t.span.end, name));
            }
        }
    }
    out
}

/// The column that the value at `at` is compared with or put into, and what
/// its type tells.
fn column<'a>(text: &'a str, all: &[Token], at: usize, catalog: &Catalog) -> (Option<&'a str>, Option<Type>) {
    let word = |i: usize| text[all[i].span.clone()].to_ascii_uppercase();
    let mut i = at;
    let mut between = false;
    while i > 0 {
        i -= 1;
        match (all[i].kind, &*word(i)) {
            (Kind::Symbol, "=" | "<" | ">" | "!" | "(" | ",") => {}
            (Kind::Word, "LIKE" | "ILIKE" | "IN" | "NOT" | "ANY" | "DATE" | "TIMESTAMP" | "BETWEEN") => {
                between = false;
            }
            // Of `BETWEEN a AND b`, the second.
            (Kind::Word, "AND")
                if !between && i > 1 && (1..=2).any(|n| i > n && word(i - 1 - n) == "BETWEEN") =>
            {
                between = true;
            }
            (Kind::Text | Kind::Number | Kind::Parameter, _) if between || i + 1 < at => {}
            (Kind::Word, w @ ("LIMIT" | "OFFSET" | "TOP" | "FETCH")) => {
                let _ = w;
                return (Some(&text[all[i].span.clone()]), Some(Type::Number));
            }
            (Kind::Word | Kind::Quoted, w) => {
                if matches!(w, "VALUES" | "SELECT" | "WHERE" | "AND" | "OR" | "ON" | "BY" | "THEN" | "ELSE") {
                    return (None, None);
                }
                let name = text[all[i].span.clone()].trim_matches(['"', '`', '[', ']']);
                return (Some(name), of_column(text, all, name, catalog));
            }
            _ => return (None, None),
        }
    }
    (None, None)
}

fn of_column(text: &str, all: &[Token], name: &str, catalog: &Catalog) -> Option<Type> {
    let named: HashSet<String> = all
        .iter()
        .filter(|t| matches!(t.kind, Kind::Word | Kind::Quoted))
        .map(|t| text[t.span.clone()].trim_matches(['"', '`', '[', ']']).to_lowercase())
        .collect();
    let c = catalog
        .tables
        .iter()
        .filter(|t| named.contains(&t.name.to_lowercase()))
        .flat_map(|t| &t.columns)
        .find(|c| c.name.to_lowercase() == name.to_lowercase())?;
    let (t, _) = migrate::type_for(&c.type_name, crate::design::Kind::Nucleus);
    Some(match t.split('(').next().unwrap_or("") {
        "smallint" | "integer" | "bigint" | "real" | "double precision" | "numeric" => Type::Number,
        "date" => Type::Date,
        "timestamp" | "timestamptz" => Type::Timestamp,
        "boolean" => Type::Boolean,
        _ => Type::Text,
    })
}

/// The parameters of a text, each once, of the type their use tells.
pub fn find(text: &str, syntax: &Syntax, catalog: &Catalog) -> Vec<Param> {
    let mut out: Vec<Param> = Vec::new();
    let all = places(text, syntax);
    if all.is_empty() {
        return out;
    }
    let statements: Vec<_> =
        sql::statements_in(text, syntax).into_iter().map(|s| (words(&text[s.clone()], syntax), s)).collect();
    for (span, name) in all {
        if out.iter().any(|p| p.name == name) {
            continue;
        }
        let Some((tokens, s)) = statements.iter().find(|(_, s)| s.contains(&span.start)) else { continue };
        let at = tokens.iter().position(|t| s.start + t.span.start == span.start).unwrap_or(0);
        let part = &text[s.clone()];
        let (_, kind) = column(part, tokens, at, catalog);
        let word = |n: usize| {
            at.checked_sub(n).map_or(String::new(), |i| part[tokens[i].span.clone()].to_ascii_uppercase())
        };
        let many = word(1) == "(" && word(2) == "IN";
        out.push(Param { name, kind: kind.unwrap_or_default(), many, ..Param::default() });
    }
    out
}

fn date(s: &str) -> Option<String> {
    let p: Vec<&str> = s.trim().trim_end_matches('.').split(['-', '.', '/']).map(str::trim).collect();
    let [y, m, d] = p[..] else { return None };
    if y.len() != 4 || p.iter().any(|x| x.is_empty() || !x.bytes().all(|b| b.is_ascii_digit())) {
        return None;
    }
    let (year, m, d): (u32, u32, u32) = (y.parse().ok()?, m.parse().ok()?, d.parse().ok()?);
    let leap = year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
    let days = match m {
        2 => 28 + u32::from(leap),
        4 | 6 | 9 | 11 => 30,
        1..=12 => 31,
        _ => return None,
    };
    (1..=days).contains(&d).then(|| format!("{y}-{m:02}-{d:02}"))
}

fn timestamp(s: &str) -> Option<String> {
    let s = s.trim();
    let (d, t) = s.split_once(['T', ' ']).unwrap_or((s, "00:00"));
    let d = date(d)?;
    let (t, fraction) = t.trim().split_once('.').unwrap_or((t.trim(), ""));
    let mut p = t.split(':').map(|x| {
        (x.len() <= 2 && !x.is_empty() && x.bytes().all(|b| b.is_ascii_digit()))
            .then(|| x.parse::<u32>().ok())?
    });
    let (h, m, sec) = (p.next()??, p.next()??, p.next().unwrap_or(Some(0))?);
    if p.next().is_some() || h > 23 || m > 59 || sec > 59 || !fraction.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let dot = if fraction.is_empty() { "" } else { "." };
    Some(format!("{d} {h:02}:{m:02}:{sec:02}{dot}{fraction}"))
}

pub(crate) fn literal(db: Db, kind: Type, v: &str) -> Result<String, String> {
    let mut out = String::new();
    match kind {
        Type::Text => script::text(&mut out, db, v),
        Type::Number => {
            let v = v.trim();
            let digits = v.strip_prefix(['-', '+']).unwrap_or(v);
            let exponent = |c: char| matches!(c, 'e' | 'E');
            let (base, power) = digits.split_once(exponent).unwrap_or((digits, "0"));
            let power = power.strip_prefix(['-', '+']).unwrap_or(power);
            let plain = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
            let (whole, part) = base.split_once('.').unwrap_or((base, "0"));
            if !plain(power) || !(plain(whole) || whole.is_empty() && base.starts_with('.')) || !plain(part) {
                return Err(format!("“{v}” is not a number"));
            }
            // `a -:x` must not become a comment.
            if v.starts_with(['-', '+']) { out = format!("({v})") } else { out.push_str(v) }
        }
        Type::Date => {
            let d = date(v).ok_or_else(|| format!("“{}” is not a day: year-month-day", v.trim()))?;
            out = if db == Db::Sqlserver { format!("CAST('{d}' AS date)") } else { format!("DATE '{d}'") };
        }
        Type::Timestamp => {
            let t = timestamp(v)
                .ok_or_else(|| format!("“{}” is not a time: year-month-day hour:minute", v.trim()))?;
            out = if db == Db::Sqlserver {
                format!("CAST('{}' AS datetime2)", t.replacen(' ', "T", 1))
            } else {
                format!("TIMESTAMP '{t}'")
            };
        }
        Type::Boolean => {
            let yes = match v.trim().to_lowercase().as_str() {
                "true" | "1" | "yes" => true,
                "false" | "0" | "no" => false,
                _ => return Err(format!("“{}” is neither true nor false", v.trim())),
            };
            let words = matches!(db, Db::Nucleus | Db::Postgres);
            out.push_str(match (words, yes) {
                (true, true) => "TRUE",
                (true, false) => "FALSE",
                (false, true) => "1",
                (false, false) => "0",
            });
        }
    }
    Ok(out)
}

/// `p`'s value as `db` reads it.
fn value(db: Db, p: &Param) -> Result<String, String> {
    if p.null {
        return Ok("NULL".into());
    }
    let v = match &p.value {
        Some(v) if p.kind == Type::Text && !p.many || !v.trim().is_empty() => v,
        _ => return Err("a value is needed".into()),
    };
    if !p.many {
        return literal(db, p.kind, v);
    }
    let by = if v.trim().contains('\n') { '\n' } else { ',' };
    let all: Result<Vec<_>, _> =
        v.split(by).map(str::trim).filter(|v| !v.is_empty()).map(|v| literal(db, p.kind, v)).collect();
    match all? {
        all if all.is_empty() => Err("a value is needed".into()),
        all => Ok(all.join(", ")),
    }
}

/// The statement with the values in their places; or whose value is
/// missing or wrong, and why.
pub fn fill(text: &str, syntax: &Syntax, db: Db, given: &[Param]) -> Result<String, Vec<(String, String)>> {
    let mut out = String::with_capacity(text.len());
    let mut wrong: Vec<(String, String)> = Vec::new();
    let mut from = 0;
    for (span, name) in places(text, syntax) {
        out.push_str(&text[from..span.start]);
        from = span.end;
        let v = given.iter().find(|p| p.name == name).map_or_else(
            || Err("a value is needed".into()),
            |p| match p.kind {
                // Of days and times only: a text may hold these very words.
                Type::Date | Type::Timestamp if syntax.text_dates => {
                    value(Db::Postgres, p).map(|v| v.replace("DATE '", "'").replace("TIMESTAMP '", "'"))
                }
                _ => value(db, p),
            },
        );
        match v {
            Ok(v) => out.push_str(&v),
            Err(_) if wrong.iter().any(|(n, _)| *n == name) => {}
            Err(why) => wrong.push((name, why)),
        }
    }
    out.push_str(&text[from..]);
    if wrong.is_empty() { Ok(out) } else { Err(wrong) }
}

// ----------------------------------------------------------------- offers

/// The statement without its values: the same for all that differ in them
/// only.
pub fn shape(text: &str, syntax: &Syntax) -> String {
    let mut out = String::new();
    for t in words(text, syntax) {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(match t.kind {
            Kind::Text | Kind::Number | Kind::Parameter => "?",
            _ => &text[t.span],
        });
    }
    out
}

/// Different values a statement was run with before it is offered.
const TIMES: usize = 3;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Offer {
    pub sql: String,
    /// With the last values.
    pub params: Vec<Param>,
    pub times: usize,
    pub shape: String,
}

/// `text` as a query with parameters, if it was run several times with
/// only its values changed; `earlier`: what was run before.
pub fn offer(
    text: &str,
    syntax: &Syntax,
    catalog: &Catalog,
    earlier: impl IntoIterator<Item = String>,
) -> Option<Offer> {
    let text = text.trim();
    let all = words(text, syntax);
    let is_value = |t: &Token| matches!(t.kind, Kind::Text | Kind::Number);
    if !matches!(&*sql::first_word(text), "SELECT" | "WITH" | "UPDATE" | "DELETE" | "INSERT")
        || !all.iter().any(is_value)
        || all.iter().any(|t| t.kind == Kind::Parameter)
        || text.contains("'***'")
        || sql::redacted(text) != text
    {
        return None;
    }
    let same = shape(text, syntax);
    let values = |s: &str, all: &[Token]| -> Vec<String> {
        all.iter().filter(|t| is_value(t)).map(|t| s[t.span.clone()].to_string()).collect()
    };
    let mut runs = vec![values(text, &all)];
    for e in earlier {
        if e.len() < text.len() * 4 + 1000 && shape(&e, syntax) == same {
            let v = values(&e, &words(&e, syntax));
            if !runs.contains(&v) {
                runs.push(v);
            }
        }
    }
    if runs.len() < TIMES {
        return None;
    }

    let mut out = Offer { sql: String::new(), params: Vec::new(), times: runs.len(), shape: same };
    // The values a parameter had in each run: where two always had the same
    // for a column of one name, they are one.
    let mut had: Vec<(String, Vec<&String>)> = Vec::new();
    let (mut from, mut n) = (0, 0);
    for (i, t) in all.iter().enumerate().filter(|(_, t)| is_value(t)) {
        let mine: Vec<&String> = runs.iter().map(|r| &r[n]).collect();
        n += 1;
        if mine.iter().all(|v| *v == mine[0]) {
            continue;
        }
        let (name, known) = column(text, &all, i, catalog);
        let mut start = t.span.start;
        let mut kind = known.unwrap_or(if t.kind == Kind::Number { Type::Number } else { Type::Text });
        let raw = &text[t.span.clone()];
        let shown = if t.kind == Kind::Number {
            kind = Type::Number;
            raw.to_string()
        } else {
            if !raw.starts_with('\'') || (syntax.backslash && raw.contains('\\')) {
                return None;
            }
            // The word before it says what it is: the parameter does then.
            if let Some(p) = i.checked_sub(1).map(|p| &all[p]).filter(|p| p.kind == Kind::Word) {
                match &*text[p.span.clone()].to_ascii_uppercase() {
                    "DATE" => (start, kind) = (p.span.start, Type::Date),
                    "TIMESTAMP" => (start, kind) = (p.span.start, Type::Timestamp),
                    "INTERVAL" | "TIME" | "E" | "N" | "X" | "B" | "U" => return None,
                    _ => {}
                }
            }
            raw[1..raw.len() - 1].replace("''", "'")
        };
        if literal(Db::Postgres, kind, &shown).is_err() {
            kind = Type::Text;
        }
        let mut base: String = name
            .unwrap_or("value")
            .to_lowercase()
            .chars()
            .map(|c| if c.is_alphanumeric() || c == '_' { c } else { '_' })
            .collect();
        if !base.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') {
            base.insert(0, '_');
        }
        let key = |p: &str| p == base || p.strip_prefix(&*base).is_some_and(|r| r.starts_with('_'));
        let name = match had.iter().find(|(p, v)| key(p) && *v == mine) {
            Some((p, _)) => p.clone(),
            None => {
                let mut name = base.clone();
                let mut k = 2;
                while had.iter().any(|(p, _)| *p == name) {
                    name = format!("{base}_{k}");
                    k += 1;
                }
                had.push((name.clone(), mine));
                out.params.push(Param { name: name.clone(), kind, value: Some(shown), ..Param::default() });
                name
            }
        };
        out.sql.push_str(&text[from..start]);
        out.sql.push(':');
        out.sql.push_str(&name);
        from = t.span.end;
    }
    out.sql.push_str(&text[from..]);
    Some(out)
}

// ------------------------------------------------------------------ files

/// A query the user keeps.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct Query {
    /// Empty for a new one.
    pub id: String,
    pub name: String,
    pub tags: Vec<String>,
    /// The saved connection it is for; empty: any.
    pub connection: String,
    pub sql: String,
    pub params: Vec<Param>,
}

const HEAD: &str = "-- name: ";

/// The query as a file any other tool reads as well: what is not SQL is in
/// comments at its top.
pub fn to_file(q: &Query) -> String {
    let one = |s: &str| s.replace(['\r', '\n'], " ");
    let mut out = format!("{HEAD}{}\n", one(&q.name));
    if !q.tags.is_empty() {
        out += &format!("-- tags: {}\n", one(&q.tags.join(", ")));
    }
    for p in &q.params {
        let kind = serde_json::to_value(p.kind).ok().and_then(|v| v.as_str().map(String::from));
        out += &format!("-- param {}: {}", p.name, kind.unwrap_or_default());
        if p.many {
            out += " list";
        }
        if p.null {
            out += " = NULL";
        } else if let Some(v) = &p.value {
            out += &format!(" = {}", serde_json::Value::from(&**v));
        }
        out.push('\n');
    }
    out.push('\n');
    out + q.sql.trim_end() + "\n"
}

/// Reads [`to_file`]'s, or any other SQL file: `name` is its own name.
pub fn from_file(text: &str, name: &str) -> Query {
    let text = text.trim_start_matches('\u{feff}').replace("\r\n", "\n");
    let mut q = Query { name: name.into(), ..Query::default() };
    let mut rest = &*text;
    if text.starts_with(HEAD) {
        while let Some((line, more)) = rest.split_once('\n') {
            if let Some(n) = line.strip_prefix(HEAD).filter(|n| !n.trim().is_empty()) {
                q.name = n.trim().into();
            } else if let Some(t) = line.strip_prefix("-- tags:") {
                q.tags = t.split(',').map(str::trim).filter(|t| !t.is_empty()).map(Into::into).collect();
            } else if let Some((name, of)) = line.strip_prefix("-- param ").and_then(|p| p.split_once(':')) {
                let (kind, value) = of.split_once(" = ").map_or((of, None), |(k, v)| (k, Some(v.trim())));
                let (kind, many) = match kind.trim().strip_suffix(" list") {
                    Some(k) => (k, true),
                    None => (kind.trim(), false),
                };
                q.params.push(Param {
                    name: name.trim().into(),
                    kind: serde_json::from_value(kind.into()).unwrap_or_default(),
                    many,
                    null: value == Some("NULL"),
                    value: value
                        .filter(|v| *v != "NULL")
                        .map(|v| serde_json::from_str(v).unwrap_or_else(|_| v.into())),
                });
            } else {
                break;
            }
            rest = more;
        }
    }
    q.sql = rest.trim().into();
    q
}

/// Writes each into a file of its own in `dir`, over none that is there.
pub fn write_files(all: &[Query], dir: &Path) -> Result<usize, String> {
    for q in all {
        let name: String =
            q.name.chars().map(|c| if c.is_alphanumeric() || " -_.".contains(c) { c } else { '_' }).collect();
        let name = name.trim().trim_matches('.').chars().take(80).collect::<String>();
        let name = if name.is_empty() { "query" } else { &name };
        let mut n = 1;
        loop {
            let file = if n == 1 { format!("{name}.sql") } else { format!("{name} ({n}).sql") };
            let path = dir.join(file);
            match std::fs::OpenOptions::new().write(true).create_new(true).open(&path) {
                Ok(mut f) => {
                    use std::io::Write;
                    f.write_all(to_file(q).as_bytes()).map_err(|e| format!("{}: {e}", path.display()))?;
                    break;
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => n += 1,
                Err(e) => return Err(format!("{}: {e}", path.display())),
            }
        }
    }
    Ok(all.len())
}

pub fn read_files(paths: &[PathBuf]) -> Result<Vec<Query>, String> {
    paths
        .iter()
        .map(|p| {
            let name = p.file_stem().map_or("query".into(), |n| n.to_string_lossy());
            let q = from_file(&script::open(p)?.text, &name);
            if q.sql.is_empty() { Err(format!("{}: there is no SQL in it", p.display())) } else { Ok(q) }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::driver::{Table, TableColumn};

    fn catalog() -> Catalog {
        let c = |name: &str, t: &str| TableColumn {
            name: name.into(),
            type_name: t.into(),
            ..TableColumn::default()
        };
        Catalog {
            tables: vec![Table {
                name: "orders".into(),
                kind: Default::default(),
                columns: vec![
                    c("id", "int"),
                    c("placed", "timestamp"),
                    c("day", "date"),
                    c("paid", "boolean"),
                    c("Név", "varchar(20)"),
                    c("total", "numeric(10,2)"),
                ],
                ..Table::default()
            }],
            ..Catalog::default()
        }
    }

    fn p(name: &str, kind: Type, value: &str) -> Param {
        Param { name: name.into(), kind, value: Some(value.into()), ..Param::default() }
    }

    #[test]
    fn found_with_their_types() {
        let s = "SELECT ':no', x::text, a[1:n] /* :no */ FROM orders o WHERE o.id = :id AND paid = :paid \
                 AND placed BETWEEN :from AND :to AND total IN (:totals) AND \"Név\" LIKE :name AND day >= :day \
                 AND id <> :id LIMIT :n; SELECT :other";
        let all = find(s, &Syntax::default(), &catalog());
        let is: Vec<_> = all.iter().map(|p| (&*p.name, p.kind, p.many)).collect();
        assert_eq!(
            is,
            [
                ("id", Type::Number, false),
                ("paid", Type::Boolean, false),
                ("from", Type::Timestamp, false),
                ("to", Type::Timestamp, false),
                ("totals", Type::Number, true),
                ("name", Type::Text, false),
                ("day", Type::Date, false),
                ("n", Type::Number, false),
                ("other", Type::Text, false),
            ]
        );
        // A trigger's own names.
        let ora = Syntax { blocks: true, ..Syntax::default() };
        assert!(
            find("CREATE TRIGGER t BEFORE INSERT ON x BEGIN :NEW.a := 1; END;", &ora, &catalog()).is_empty()
        );
    }

    #[test]
    fn filled() {
        let f = |s: &str, db, all: &[Param]| fill(s, &db_syntax(db), db, all);
        fn db_syntax(db: Db) -> Syntax {
            db.syntax()
        }
        let all = [
            p("n", Type::Number, " -5 "),
            p("t", Type::Text, "it's; -- \\ :n"),
            p("d", Type::Date, "2024. 2. 29."),
            p("s", Type::Timestamp, "2024-02-29T7:05"),
            p("b", Type::Boolean, "true"),
            Param { many: true, ..p("l", Type::Number, "1, 2,\n3") },
            Param { many: true, ..p("m", Type::Text, "a, b") },
            Param { null: true, ..p("z", Type::Number, "x") },
        ];
        let s = "SELECT a-:n, :t, :d, :s, :b, :z WHERE x IN (:m) AND ':n' = :n";
        assert_eq!(
            f(s, Db::Postgres, &all).unwrap(),
            "SELECT a-(-5), 'it''s; -- \\ :n', DATE '2024-02-29', TIMESTAMP '2024-02-29 07:05:00', TRUE, NULL \
             WHERE x IN ('a', 'b') AND ':n' = (-5)"
        );
        assert_eq!(f("SELECT :t, :b", Db::Mysql, &all).unwrap(), "SELECT 'it''s; -- \\\\ :n', 1");
        assert_eq!(
            f("SELECT :d, :s, :t", Db::Sqlserver, &all).unwrap(),
            "SELECT CAST('2024-02-29' AS date), CAST('2024-02-29T07:05:00' AS datetime2), N'it''s; -- \\ :n'"
        );
        // Lists by lines, whose items may have commas; here one is no number.
        assert_eq!(
            f("SELECT :l, :q", Db::Nucleus, &all).unwrap_err(),
            [
                ("l".to_string(), "“1, 2,” is not a number".to_string()),
                ("q".to_string(), "a value is needed".to_string())
            ]
        );
        for (kind, bad) in [
            (Type::Number, "1; DROP TABLE x"),
            (Type::Number, "."),
            (Type::Number, "1e"),
            (Type::Number, ""),
            (Type::Date, "2023-02-29"),
            (Type::Date, "24-01-01"),
            (Type::Timestamp, "2024-01-01 25:00"),
            (Type::Boolean, "maybe"),
        ] {
            assert!(literal(Db::Postgres, kind, bad).is_err(), "{bad}");
        }
        for good in ["1", "-1.50", "+3", ".5", "1e-7", "12345678901234567890.123"] {
            assert!(literal(Db::Postgres, Type::Number, good).is_ok(), "{good}");
        }
        assert_eq!(f("SELECT :e", Db::Postgres, &[p("e", Type::Text, "")]).unwrap(), "SELECT ''");
    }

    #[test]
    fn offered_after_three_values() {
        let c = catalog();
        let s = Syntax::default();
        let sql = |id: i32, day: &str, name: &str| {
            format!(
                "SELECT * FROM orders WHERE id = {id} AND day > DATE '{day}'\n  AND \"Név\" = '{name}' AND total > 10"
            )
        };
        let last = sql(3, "2024-01-03", "it''s");
        let before = [sql(1, "2024-01-01", "a"), "SELECT 1".into(), sql(1, "2024-01-01", "a")];
        assert_eq!(offer(&last, &s, &c, before.clone()), None);
        let o =
            offer(&last, &s, &c, before.into_iter().chain([sql(2, "2024-01-03", "a").replace('\n', " ")]))
                .unwrap();
        assert_eq!(
            o.sql,
            "SELECT * FROM orders WHERE id = :id AND day > :day\n  AND \"Név\" = :név AND total > 10"
        );
        assert_eq!(o.times, 3);
        assert_eq!(
            o.params,
            [p("id", Type::Number, "3"), p("day", Type::Date, "2024-01-03"), p("név", Type::Text, "it's")]
        );
        assert_eq!(shape(&o.sql.replace(":day", "DATE :day"), &s), o.shape);
        assert_eq!(fill(&o.sql, &s, Db::Postgres, &o.params).unwrap(), last);
        // One value in two places is one parameter; two are two.
        let two = |a: i32, b: i32| format!("SELECT * FROM orders WHERE id = {a} OR id = {a} OR id = {b}");
        let o = offer(&two(1, 9), &s, &c, [two(2, 8), two(3, 7)]).unwrap();
        assert_eq!(o.sql, "SELECT * FROM orders WHERE id = :id OR id = :id OR id = :id_2");
        assert_eq!(offer("SELECT * FROM orders", &s, &c, ["SELECT * FROM orders".into()]), None);
    }

    #[test]
    fn files_and_back() {
        let q = Query {
            name: "Rendelések / nap".into(),
            tags: vec!["shop".into(), "napi".into()],
            sql: "-- by day\nSELECT :a, :b, :c".into(),
            params: vec![
                p("a", Type::Date, "2024-01-01"),
                Param { many: true, ..p("b", Type::Text, "x\n\"y\" = 1") },
                Param { name: "c".into(), null: true, ..Param::default() },
            ],
            ..Query::default()
        };
        assert_eq!(from_file(&to_file(&q), "x"), q);
        assert_eq!(from_file(&to_file(&q).replace('\n', "\r\n"), "x"), q);
        let plain = from_file("\u{feff}-- mine\nSELECT 1;\n", "file");
        assert_eq!((&*plain.name, &*plain.sql), ("file", "-- mine\nSELECT 1;"));
        let dir = std::env::temp_dir().join(format!("wb-queries-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(write_files(&[q.clone(), q.clone()], &dir), Ok(2));
        let names = ["Rendelések _ nap.sql", "Rendelések _ nap (2).sql"].map(|n| dir.join(n));
        assert_eq!(read_files(&names).unwrap(), [q.clone(), q]);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
