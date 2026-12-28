// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! A result's cells changed: which results can be (rows of one table, found
//! again by its primary key), and the statements that do it.

use serde::{Deserialize, Serialize};

use crate::design::Kind as Db;
use crate::driver::{Catalog, Table};
use crate::migrate;
use crate::params::{self, Type};
use crate::script;
use crate::sql::{self, Kind, Syntax};
use crate::store::{ColumnInfo, ResultSet};

/// A column of the table, as one of the result shows it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SourceColumn {
    pub name: String,
    pub type_name: String,
    pub nullable: bool,
    pub key: bool,
}

/// Where a result's rows are from.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Source {
    /// The table as SQL names it.
    pub table: String,
    /// For each of the result's columns; `None`: computed.
    pub columns: Vec<Option<SourceColumn>>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Change {
    /// Values by the result's column; `None`: NULL.
    Update {
        row: u64,
        values: Vec<(usize, Option<String>)>,
    },
    /// Columns not given get their default.
    Insert {
        values: Vec<(usize, Option<String>)>,
    },
    Delete {
        row: u64,
    },
}

const AFTER_TABLE: &[&str] = &["WHERE", "ORDER", "LIMIT", "OFFSET", "FETCH", "FOR", "WITH", "USE", "FORCE"];
const NOT_ROWS: &[&str] = &[
    "JOIN",
    "UNION",
    "INTERSECT",
    "EXCEPT",
    "MINUS",
    "GROUP",
    "HAVING",
    "WINDOW",
    "CONNECT",
    "QUALIFY",
    "PIVOT",
    "LATERAL",
];

/// The table `text`'s result is made of, if each row is one of its rows; or
/// why it cannot be changed.
pub fn source(
    text: &str,
    syntax: &Syntax,
    catalog: &Catalog,
    columns: &[ColumnInfo],
) -> Result<Source, String> {
    let (table, columns) = origin(text, syntax, catalog, columns, true)?;
    let missing: Vec<_> = table
        .columns
        .iter()
        .filter(|k| k.primary_key && !columns.iter().flatten().any(|c| c.name == k.name))
        .map(|k| &*k.name)
        .collect();
    if !missing.is_empty() {
        return Err(format!("Add {} to the query: a row is found again by it.", missing.join(", ")));
    }
    Ok(Source { table: syntax.path(&table.schema, &table.name), columns })
}

/// The table each row is a row of, and which of its columns each of the
/// result's is.
fn origin<'a>(
    text: &str,
    syntax: &Syntax,
    catalog: &'a Catalog,
    columns: &[ColumnInfo],
    keyed: bool,
) -> Result<(&'a Table, Vec<Option<SourceColumn>>), String> {
    let all: Vec<_> = sql::tokens_in(text, syntax).into_iter().filter(|t| t.kind != Kind::Comment).collect();
    let end = all.iter().rposition(|t| &text[t.span.clone()] != ";").map_or(0, |i| i + 1);
    let all = &all[..end];
    let part = |i: usize| all.get(i).map_or("", |t| &text[t.span.clone()]);
    let word = |i: usize| match all.get(i) {
        Some(t) if t.kind == Kind::Word => part(i).to_ascii_uppercase(),
        _ => String::new(),
    };
    let named = |i: usize| all.get(i).is_some_and(|t| matches!(t.kind, Kind::Word | Kind::Quoted));
    let same = |i: usize, name: &str| match all[i].kind {
        Kind::Quoted => unquoted(part(i)) == name,
        _ => part(i).to_lowercase() == name.to_lowercase(),
    };
    if word(0) != "SELECT" {
        return Err("Only the rows of a SELECT can be changed.".into());
    }
    let mut depth = 0;
    let mut outer = Vec::new(); // the tokens in no parentheses
    for i in 0..all.len() {
        match part(i) {
            "(" => depth += 1,
            ")" => depth -= 1,
            _ if depth == 0 => outer.push(i),
            _ => {}
        }
    }
    let mut first = 1;
    match &*word(1) {
        "DISTINCT" => return Err("DISTINCT puts rows together: they cannot be changed here.".into()),
        "ALL" => first = 2,
        "TOP" if part(2) == "(" => {
            first = (3..all.len()).find(|&i| part(i) == ")").map_or(3, |i| i + 1);
        }
        "TOP" => first = 3,
        _ => {}
    }
    let from = *outer.iter().find(|&&i| word(i) == "FROM").ok_or("There is no table in this query.")?;
    if let Some(w) = outer.iter().map(|&i| word(i)).find(|w| NOT_ROWS.contains(&&**w)) {
        return Err(format!("A row here is not one row of one table ({w}): it cannot be changed."));
    }

    // The table: a path, and what it is called here.
    let mut path = Vec::new();
    let mut i = from + 1;
    while named(i) {
        path.push(i);
        i += 1;
        if part(i) != "." {
            break;
        }
        i += 1;
    }
    let Some(&last) = path.last() else {
        return Err("The rows are not a table's: they cannot be changed.".into());
    };
    if word(i) == "AS" {
        if word(i + 1) == "OF" {
            return Err("These rows are how the table was: they cannot be changed.".into());
        }
        i += 1;
    }
    let alias = (named(i) && !AFTER_TABLE.contains(&&*word(i))).then_some(i);
    if alias.is_some() {
        i += 1;
    }
    if i < all.len() && !AFTER_TABLE.contains(&&*word(i)) {
        return Err("A row here is not one row of one table: it cannot be changed.".into());
    }
    let schema = (path.len() > 1).then(|| path[path.len() - 2]);
    let fits = |t: &&Table| same(last, &t.name) && schema.is_none_or(|s| same(s, &t.schema));
    let table = catalog
        .tables
        .iter()
        .filter(fits)
        .max_by_key(|t| (t.schema == catalog.schema, t.name == unquoted(part(last))))
        .ok_or_else(|| format!("{} is not among the tables known here.", part(last)))?;
    if keyed && !table.columns.iter().any(|c| c.primary_key) {
        return Err(format!("{} has no primary key: a row could not be found again.", table.name));
    }

    // What each column of the result is.
    let of = |c: &crate::driver::TableColumn| SourceColumn {
        name: c.name.clone(),
        type_name: c.type_name.clone(),
        nullable: c.nullable,
        key: c.primary_key,
    };
    let owner = |i: usize| alias.is_some_and(|a| same_part(part(a), part(i))) || same(i, &table.name);
    let mut is: Vec<Option<SourceColumn>> = Vec::new();
    let mut start = first;
    let commas = outer.iter().copied().filter(|&i| i < from && part(i) == ",");
    for stop in commas.chain([from]) {
        let item = start..stop;
        start = stop + 1;
        let (mut at, n) = (item.start, item.len());
        if n >= 3 && named(at) && part(at + 1) == "." && owner(at) {
            at += 2;
        }
        let left = item.end.saturating_sub(at);
        if part(at) == "*" && left == 1 {
            is.extend(table.columns.iter().map(|c| Some(of(c))));
        } else if named(at) && (left == 1 || left == 2 && named(at + 1) || left == 3 && word(at + 1) == "AS")
        {
            is.push(table.columns.iter().find(|c| same(at, &c.name)).map(of));
        } else {
            is.push(None);
        }
    }
    let starred = all[first..from].iter().any(|t| &text[t.span.clone()] == "*");
    let changed = is.len() != columns.len()
        || starred
            && all[first..from].len() == 1
            && is
                .iter()
                .zip(columns)
                .any(|(a, b)| a.as_ref().is_some_and(|a| a.name.to_lowercase() != b.name.to_lowercase()));
    if changed {
        return Err(format!("{} is not as it was read: refresh the tables and run it again.", table.name));
    }
    Ok((table, is))
}

/// What a new row must have to be among those `text` selects, by the result's
/// column: what its WHERE says a column is.  Only what is certain (`a = 1`,
/// `b IS NULL`, `c` alone, joined by AND), and never the whole key: that row
/// is there already.
pub fn given(
    text: &str,
    syntax: &Syntax,
    catalog: &Catalog,
    columns: &[ColumnInfo],
) -> Result<Vec<(usize, Option<String>)>, String> {
    let (table, is) = origin(text, syntax, catalog, columns, true)?;
    let mut all: Vec<sql::Token> = Vec::new();
    for t in sql::tokens_in(text, syntax).into_iter().filter(|t| t.kind != Kind::Comment) {
        match all.last_mut() {
            // `'it''s'` comes in two.
            Some(l)
                if l.kind == t.kind
                    && l.span.end == t.span.start
                    && matches!(t.kind, Kind::Text | Kind::Quoted) =>
            {
                l.span.end = t.span.end;
            }
            _ => all.push(t),
        }
    }
    let mut depth = 0;
    let mut from = None;
    let mut to = all.len();
    for (i, t) in all.iter().enumerate() {
        match &text[t.span.clone()] {
            "(" => depth += 1,
            ")" => depth -= 1,
            ";" if depth == 0 => to = to.min(i),
            w if depth == 0 && t.kind == Kind::Word => {
                let w = w.to_ascii_uppercase();
                if from.is_none() && w == "WHERE" {
                    from = Some(i + 1);
                } else if from.is_some() && AFTER_TABLE.contains(&&*w) {
                    to = to.min(i);
                }
            }
            _ => {}
        }
    }
    let Some(from) = from else { return Ok(Vec::new()) };
    let mut found = Vec::new();
    Conditions { text, syntax, table }.read(&all[from..to.max(from)], &mut found);

    let mut out: Vec<(&str, Option<String>)> = Vec::new();
    let mut unclear: Vec<&str> = Vec::new();
    for (name, v) in found {
        match out.iter().find(|(n, _)| *n == name) {
            Some((_, had)) if *had != v => unclear.push(name),
            Some(_) => {}
            None => out.push((name, v)),
        }
    }
    out.retain(|(n, _)| !unclear.contains(n));
    let key = |n: &str| table.columns.iter().any(|c| c.primary_key && c.name == n);
    if table.columns.iter().filter(|c| c.primary_key).all(|c| out.iter().any(|(n, _)| *n == c.name)) {
        out.retain(|(n, _)| !key(n));
    }
    Ok(out
        .into_iter()
        .filter_map(|(n, v)| Some((is.iter().position(|c| c.as_ref().is_some_and(|c| c.name == n))?, v)))
        .collect())
}

struct Conditions<'a> {
    text: &'a str,
    syntax: &'a Syntax,
    table: &'a Table,
}

impl<'a> Conditions<'a> {
    fn part(&self, t: &sql::Token) -> &'a str {
        &self.text[t.span.clone()]
    }

    fn word(&self, t: &sql::Token) -> String {
        if t.kind == Kind::Word { self.part(t).to_ascii_uppercase() } else { String::new() }
    }

    /// Without the parentheses around all of it.
    fn bare<'t>(&self, mut t: &'t [sql::Token]) -> &'t [sql::Token] {
        while t.len() > 2 && self.part(&t[0]) == "(" {
            let mut depth = 0;
            let end = t.iter().position(|x| {
                depth += match self.part(x) {
                    "(" => 1,
                    ")" => -1,
                    _ => 0,
                };
                depth == 0
            });
            if end != Some(t.len() - 1) {
                break;
            }
            t = &t[1..t.len() - 1];
        }
        t
    }

    fn read(&self, t: &[sql::Token], out: &mut Vec<(&'a str, Option<String>)>) {
        let t = self.bare(t);
        let mut depth = 0;
        let mut between = false;
        let mut ands = Vec::new();
        for (i, x) in t.iter().enumerate() {
            match self.part(x) {
                "(" => depth += 1,
                ")" => depth -= 1,
                _ if depth > 0 => {}
                _ => match &*self.word(x) {
                    "OR" | "XOR" => return,
                    "BETWEEN" => between = true,
                    "AND" if between => between = false,
                    "AND" => ands.push(i),
                    _ => {}
                },
            }
        }
        if ands.is_empty() {
            out.extend(self.one(t));
            return;
        }
        let mut start = 0;
        for end in ands.into_iter().chain([t.len()]) {
            self.read(&t[start..end], out);
            start = end + 1;
        }
    }

    /// A single condition.
    fn one(&self, t: &[sql::Token]) -> Option<(&'a str, Option<String>)> {
        let yes = |v: bool| Some(if v { "true" } else { "false" }.to_string());
        let logical = |c: &'a crate::driver::TableColumn| {
            let ty = c.type_name.to_ascii_lowercase();
            (ty.starts_with("bool") || ty == "bit" || ty == "bit(1)" || ty == "tinyint(1)")
                .then_some(&*c.name)
        };
        if let Some(c) = self.column(t) {
            return Some((logical(c)?, yes(true)));
        }
        if self.word(t.first()?) == "NOT" {
            return Some((logical(self.column(self.bare(&t[1..]))?)?, yes(false)));
        }
        let mut depth = 0;
        let at = t.iter().position(|x| {
            depth += match self.part(x) {
                "(" => 1,
                ")" => -1,
                _ => 0,
            };
            depth == 0 && (self.part(x) == "=" || matches!(&*self.word(x), "IS" | "IN"))
        })?;
        let (left, right) = (&t[..at], &t[at + 1..]);
        match &*self.word(&t[at]) {
            "IS" => {
                let c = self.column(left)?;
                match (right.len(), &*self.word(right.first()?)) {
                    (1, "NULL") => Some((&c.name, None)),
                    (1, "TRUE") => Some((logical(c)?, yes(true))),
                    (1, "FALSE") => Some((logical(c)?, yes(false))),
                    _ => None,
                }
            }
            "IN" => Some((&self.column(left)?.name, Some(self.value(right)?))),
            _ => match self.column(left) {
                Some(c) => Some((&c.name, Some(self.value(right)?))),
                None => Some((&self.column(right)?.name, Some(self.value(left)?))),
            },
        }
    }

    /// There is one table: what is before the dot can only be it.
    fn column(&self, t: &[sql::Token]) -> Option<&'a crate::driver::TableColumn> {
        let t = self.bare(t);
        let named = |x: &sql::Token| matches!(x.kind, Kind::Word | Kind::Quoted);
        let last = match t {
            [x] if named(x) => x,
            [o, dot, x] if named(o) && self.part(dot) == "." && named(x) => x,
            _ => return None,
        };
        self.table.columns.iter().find(|c| match last.kind {
            Kind::Quoted => unquoted(self.part(last)) == c.name,
            _ => self.part(last).to_lowercase() == c.name.to_lowercase(),
        })
    }

    /// A value written as it is; not one to be computed.
    fn value(&self, t: &[sql::Token]) -> Option<String> {
        let mut t = self.bare(t);
        // `'x'::mood`
        if let [rest @ .., a, b, ty] = t
            && self.part(a) == ":"
            && self.part(b) == ":"
            && ty.kind == Kind::Word
        {
            t = self.bare(rest);
        }
        match t {
            [x] => match (x.kind, &*self.word(x)) {
                (Kind::Number, _) => Some(self.part(x).into()),
                (Kind::Text, _) => self.plain(x),
                (Kind::Quoted, _) if self.syntax.quotes.starts_with('`') && self.part(x).starts_with('"') => {
                    self.plain(x)
                }
                (_, "TRUE") => Some("true".into()),
                (_, "FALSE") => Some("false".into()),
                _ => None,
            },
            [sign, x] if x.kind == Kind::Number && matches!(self.part(sign), "-" | "+") => {
                Some(format!("{}{}", self.part(sign).trim_matches('+'), self.part(x)))
            }
            [w, x] if x.kind == Kind::Text => {
                matches!(&*self.word(w), "DATE" | "TIME" | "TIMESTAMP" | "DATETIME" | "TIMESTAMPTZ" | "N")
                    .then(|| self.plain(x))?
            }
            [cast, open, x, by, _, close]
                if self.word(cast) == "CAST"
                    && self.part(open) == "("
                    && x.kind == Kind::Text
                    && self.word(by) == "AS"
                    && self.part(close) == ")" =>
            {
                self.plain(x)
            }
            _ => None,
        }
    }

    /// A text without its quotes.
    fn plain(&self, t: &sql::Token) -> Option<String> {
        let s = self.part(t);
        if s.starts_with('$') {
            let tag = &s[..s.match_indices('$').nth(1)?.0 + 1];
            return Some(s.strip_prefix(tag)?.strip_suffix(tag)?.into());
        }
        let quote = s.chars().next()?;
        let mut from = s.get(1..)?.strip_suffix(quote)?.chars().peekable();
        let mut out = String::new();
        while let Some(c) = from.next() {
            if c == '\\' && self.syntax.backslash {
                match from.next()? {
                    'n' => out.push('\n'),
                    't' => out.push('\t'),
                    'r' => out.push('\r'),
                    '0' => out.push('\0'),
                    'b' | 'Z' => return None,
                    c => out.push(c),
                }
            } else {
                if c == quote {
                    from.next_if_eq(&quote);
                }
                out.push(c);
            }
        }
        Some(out)
    }
}

/// Rows elsewhere that belong to a row of the result.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Related {
    pub label: String,
    pub sql: String,
}

/// What the value of `column` in `row` leads to: the row it refers to, and
/// those that refer to it.
pub fn related(
    db: Db,
    syntax: &Syntax,
    catalog: &Catalog,
    text: &str,
    set: &ResultSet,
    (row, column): (u64, usize),
) -> Result<Vec<Related>, String> {
    let (table, columns) = origin(text, syntax, catalog, &set.columns, false)?;
    let Some(Some(this)) = columns.get(column) else { return Ok(Vec::new()) };
    // The rows of `to` whose columns have the values of this row's `own`.
    let find = |there: Option<&Table>, theirs: &[String], own: &[String]| -> Result<Option<String>, String> {
        let Some(there) = there else { return Ok(None) };
        let mut parts = Vec::new();
        for (theirs, own) in theirs.iter().zip(own) {
            let at = columns.iter().position(|c| c.as_ref().is_some_and(|c| c.name == *own));
            let Some(at) = at else { return Ok(None) };
            let Some(v) = set.value(row, at).map_err(|e| e.to_string())? else { return Ok(None) };
            let ty = columns[at].as_ref().map_or("", |c| &c.type_name);
            parts.push(format!("{} = {}", syntax.name(theirs), literal(db, syntax, ty, Some(&v))?));
        }
        let path = syntax.path(&there.schema, &there.name);
        Ok(Some(format!("SELECT * FROM {path} WHERE {}", parts.join(" AND "))))
    };
    let mut out = Vec::new();
    for k in catalog.foreign_keys.iter().filter(|k| k.of(table) && k.columns.contains(&this.name)) {
        if let Some(sql) = find(catalog.referred(k), &k.referenced_columns, &k.columns)? {
            out.push(Related { label: format!("Its row in {}", k.references), sql });
        }
    }
    let to_this = |k: &&crate::driver::ForeignKey| k.to(table) && k.referenced_columns.contains(&this.name);
    for k in catalog.foreign_keys.iter().filter(to_this) {
        if let Some(sql) = find(catalog.tables.iter().find(|t| k.of(t)), &k.columns, &k.referenced_columns)? {
            out.push(Related { label: format!("Rows of {} by {}", k.table, k.columns.join(", ")), sql });
        }
    }
    Ok(out)
}

fn unquoted(s: &str) -> String {
    let mut c = s.chars();
    match (c.next(), c.next_back()) {
        (Some(a @ ('"' | '`')), Some(b)) if a == b => c.as_str().replace(&format!("{a}{a}"), &a.to_string()),
        (Some('['), Some(']')) => c.as_str().replace("]]", "]"),
        _ => s.into(),
    }
}

fn same_part(a: &str, b: &str) -> bool {
    unquoted(a).to_lowercase() == unquoted(b).to_lowercase()
}

/// A value typed for a column, as `db` reads it.
pub fn literal(db: Db, syntax: &Syntax, type_name: &str, v: Option<&str>) -> Result<String, String> {
    let Some(v) = v else { return Ok("NULL".into()) };
    let plain = matches!(db, Db::Nucleus | Db::Postgres);
    let (ty, _) = migrate::type_for(type_name, Db::Nucleus);
    let text = |v: &str| {
        let mut out = String::new();
        script::text(&mut out, db, v);
        out
    };
    let low = v.trim().to_ascii_lowercase();
    Ok(match ty.split('(').next().unwrap_or("") {
        "smallint" | "integer" | "bigint" | "real" | "double precision" | "numeric"
            if !ty.ends_with("[]") =>
        {
            match &*low {
                "nan" | "infinity" | "-infinity" | "inf" | "-inf" if plain => text(v),
                "true" => "1".into(),
                "false" => "0".into(),
                _ => params::literal(db, Type::Number, v)?,
            }
        }
        "boolean" => params::literal(db, Type::Boolean, v)?,
        _ if plain => text(v),
        "date" if syntax.text_dates => text(v),
        "date" if v.trim().len() <= 12 => params::literal(db, Type::Date, v)?,
        "timestamp" if syntax.text_dates => text(v),
        "date" | "timestamp" => params::literal(db, Type::Timestamp, v)?,
        "timestamptz" => {
            let v = v.trim();
            let v = v.strip_suffix("+00").map_or_else(|| v.to_string(), |v| format!("{v} +00:00"));
            if db == Db::Oracle { format!("TIMESTAMP {}", text(&v)) } else { text(&v) }
        }
        "bytea" => {
            let hex = low.strip_prefix("\\x").or_else(|| low.strip_prefix("0x")).unwrap_or("");
            if low.len() < 2
                || hex.len() + 2 != low.len()
                || hex.len() % 2 == 1
                || !hex.bytes().all(|b| b.is_ascii_hexdigit())
            {
                return Err("bytes are written as \\x and hexadecimal digits".into());
            }
            match db {
                Db::Mysql | Db::Mariadb => format!("X'{hex}'"),
                Db::Sqlserver => format!("0x{hex}"),
                _ => format!("HEXTORAW('{hex}')"),
            }
        }
        _ => text(v),
    })
}

/// Whether the database can say that a value is still this one.
pub(crate) fn comparable(db: Db, type_name: &str) -> bool {
    let low = type_name.trim().to_ascii_lowercase();
    let base = low.split('(').next().unwrap_or("").trim();
    if matches!(base, "clob" | "nclob" | "ntext" | "image" | "json" | "jsonb" | "xml")
        || base == "text" && db == Db::Sqlserver
    {
        return false;
    }
    let (ty, stand_in) = migrate::type_for(type_name, Db::Nucleus);
    let plain = matches!(db, Db::Nucleus | Db::Postgres);
    !stand_in
        && match ty.split('(').next().unwrap_or("") {
            "smallint" | "integer" | "bigint" | "numeric" | "text" | "boolean" => !ty.ends_with("[]"),
            "date" | "timestamp" | "timestamptz" | "uuid" => plain,
            _ => false,
        }
}

/// The statements for `changes`, one each; every one is to touch one row.
pub fn statements(
    db: Db,
    syntax: &Syntax,
    source: &Source,
    set: &ResultSet,
    changes: &[Change],
) -> Result<Vec<String>, String> {
    let column = |i: usize| {
        source.columns.get(i).and_then(Option::as_ref).ok_or_else(|| {
            let name = set.columns.get(i).map_or("?", |c| &c.name);
            format!("{name} is computed: it cannot be changed")
        })
    };
    let value = |i: usize, v: Option<&str>| {
        let c = column(i)?;
        literal(db, syntax, &c.type_name, v).map_err(|e| format!("{}: {e}", c.name))
    };
    let was = |row: u64, i: usize| set.value(row, i).map_err(|e| e.to_string());
    let find = |row: u64, touched: &[usize]| {
        let mut all = Vec::new();
        for (i, c) in source.columns.iter().enumerate() {
            let Some(c) = c else { continue };
            let again = source.columns[..i].iter().flatten().any(|b| b.name == c.name);
            if again || !c.key && !(touched.contains(&i) && comparable(db, &c.type_name)) {
                continue;
            }
            let v = was(row, i)?;
            // Oracle's empty text is its NULL.
            let v = v.filter(|v| !(v.is_empty() && db == Db::Oracle));
            all.push(match v {
                None if c.key => return Err(format!("{} is NULL: the row cannot be found again", c.name)),
                None => format!("{} IS NULL", syntax.name(&c.name)),
                Some(v) => format!("{} = {}", syntax.name(&c.name), value(i, Some(&v))?),
            });
        }
        Ok::<_, String>(all.join(" AND "))
    };
    let mut out = Vec::new();
    for change in changes {
        out.push(match change {
            Change::Update { values, .. } if values.is_empty() => continue,
            Change::Update { row, values } => {
                let mut sets = Vec::new();
                for (i, v) in values {
                    sets.push(format!("{} = {}", syntax.name(&column(*i)?.name), value(*i, v.as_deref())?));
                }
                let touched: Vec<usize> = values.iter().map(|v| v.0).collect();
                format!("UPDATE {} SET {} WHERE {}", source.table, sets.join(", "), find(*row, &touched)?)
            }
            Change::Delete { row } => format!("DELETE FROM {} WHERE {}", source.table, find(*row, &[])?),
            Change::Insert { values } if values.is_empty() => {
                return Err("a new row has no value yet".into());
            }
            Change::Insert { values } => {
                let (mut names, mut all) = (Vec::new(), Vec::new());
                for (i, v) in values {
                    names.push(syntax.name(&column(*i)?.name));
                    all.push(value(*i, v.as_deref())?);
                }
                format!("INSERT INTO {} ({}) VALUES ({})", source.table, names.join(", "), all.join(", "))
            }
        });
    }
    Ok(out)
}

/// Runs what [`statements`] made: all of it or none, and none when a row is
/// not found as it was. `run` runs one and tells how many rows it touched;
/// `open`: within the user's own transaction, which stays open.
pub fn apply(
    db: Option<Db>,
    open: bool,
    all: &[String],
    run: &mut dyn FnMut(&str) -> Result<u64, String>,
) -> Result<(), String> {
    if open && db == Some(Db::Sqlserver) {
        return Err("Commit or roll back the open transaction first.".into());
    }
    let (begin, back, end) = if open {
        ("SAVEPOINT wb_edit", "ROLLBACK TO SAVEPOINT wb_edit", None)
    } else {
        ("BEGIN", "ROLLBACK", Some("COMMIT"))
    };
    run(begin)?;
    let mut done = || {
        for sql in all {
            match run(sql) {
                Ok(1) => {}
                Ok(0) => {
                    return Err(format!(
                        "A row was changed or deleted by someone else since it was read.\n\nIn: {sql}"
                    ));
                }
                Ok(n) => {
                    return Err(format!("{n} rows would have been touched instead of one.\n\nIn: {sql}"));
                }
                Err(e) => return Err(format!("{e}\n\nIn: {sql}")),
            }
        }
        end.map_or(Ok(()), |end| run(end).map(|_| ()))
    };
    done().map_err(|e| match run(back) {
        Ok(_) => format!("{e}\n\nNothing was changed."),
        Err(_) => e,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::driver::TableColumn;

    fn catalog() -> Catalog {
        let c = |name: &str, ty: &str, key: bool| TableColumn {
            name: name.into(),
            type_name: ty.into(),
            nullable: !key,
            primary_key: key,
        };
        Catalog {
            schema: "public".into(),
            tables: vec![
                Table {
                    schema: "public".into(),
                    name: "orders".into(),
                    kind: Default::default(),
                    columns: vec![
                        c("id", "int", true),
                        c("Név", "text", false),
                        c("total", "numeric(10,2)", false),
                    ],
                },
                Table {
                    schema: "public".into(),
                    name: "log".into(),
                    columns: vec![c("a", "int", false)],
                    ..Table::default()
                },
            ],
            ..Catalog::default()
        }
    }

    fn from(sql: &str, names: &[&str]) -> Result<Vec<String>, String> {
        let columns: Vec<_> = names
            .iter()
            .map(|n| ColumnInfo { name: (*n).into(), type_name: String::new(), numeric: false })
            .collect();
        source(sql, &Syntax::default(), &catalog(), &columns)
            .map(|s| s.columns.into_iter().map(|c| c.map_or("-".into(), |c| c.name)).collect())
    }

    #[test]
    fn what_can_be_changed() {
        let all = ["id", "Név", "total"];
        for s in [
            "SELECT * FROM orders",
            "select * from public.orders o where o.id > 1 order by id limit 5;",
            "SELECT o.* FROM orders AS o -- x\n WHERE id IN (SELECT a FROM log JOIN b ON true GROUP BY a)",
            "SELECT TOP (5) * FROM orders",
        ] {
            assert_eq!(from(s, &all).unwrap(), all, "{s}");
        }
        assert_eq!(
            from("SELECT id AS n, total * 2 AS twice, orders.\"Név\" x FROM orders", &["n", "twice", "x"])
                .unwrap(),
            ["id", "-", "Név"]
        );
        for (s, why) in [
            ("SELECT * FROM orders, log", "one table"),
            ("SELECT o.id FROM orders o JOIN log l ON true", "JOIN"),
            ("SELECT id FROM orders GROUP BY id", "GROUP"),
            ("SELECT id FROM orders UNION SELECT a FROM log", "UNION"),
            ("SELECT DISTINCT id FROM orders", "DISTINCT"),
            ("SELECT * FROM orders AS OF COMMIT 5", "how the table was"),
            ("SELECT total FROM orders", "Add id"),
            ("SELECT * FROM log", "primary key"),
            ("SELECT * FROM (SELECT 1) x", "not a table"),
            ("SELECT * FROM nothing", "not among"),
            ("WITH x AS (SELECT 1) SELECT * FROM x", "Only"),
            ("SELECT * FROM orders", "not as it was read"),
        ] {
            let e = from(s, &["id"]).unwrap_err();
            assert!(e.contains(why), "{s}: {e}");
        }
    }

    #[test]
    fn what_a_new_row_must_have() {
        let c = |name: &str, ty: &str, key: bool| TableColumn {
            name: name.into(),
            type_name: ty.into(),
            nullable: !key,
            primary_key: key,
        };
        let table = |name: &str, columns| Table {
            schema: "public".into(),
            name: name.into(),
            columns,
            ..Table::default()
        };
        let catalog = Catalog {
            schema: "public".into(),
            tables: vec![
                table(
                    "t",
                    vec![
                        c("id", "int", true),
                        c("city", "text", false),
                        c("active", "boolean", false),
                        c("n", "int", false),
                        c("day", "date", false),
                    ],
                ),
                table("line", vec![c("a", "int", true), c("b", "int", true)]),
            ],
            ..Catalog::default()
        };
        let read = |syntax: &Syntax, table: &str, names: &[&str], rest: &str| {
            let columns: Vec<_> = names
                .iter()
                .map(|n| ColumnInfo { name: (*n).into(), type_name: String::new(), numeric: false })
                .collect();
            given(&format!("SELECT * FROM {table} {rest}"), syntax, &catalog, &columns)
                .unwrap()
                .into_iter()
                .map(|(i, v)| format!("{}={}", names[i], v.unwrap_or("NULL".into())))
                .collect::<Vec<_>>()
                .join(" ")
        };
        let all = ["id", "city", "active", "n", "day"];
        for (rest, is) in [
            ("", ""),
            ("WHERE city = 'Pécs'", "city=Pécs"),
            ("x WHERE x.city = 'it''s' ORDER BY n = 5", "city=it's"),
            ("WHERE 'a' = city AND active AND n = -5 LIMIT 3;", "city=a active=true n=-5"),
            ("WHERE (n = (-5)) AND (NOT active AND city IS NULL)", "n=-5 active=false city=NULL"),
            ("WHERE active IS TRUE AND city IN ('one')", "active=true city=one"),
            ("WHERE day = DATE '2024-01-02' AND n = 1", "day=2024-01-02 n=1"),
            ("WHERE day = CAST('2024-01-02' AS date)", "day=2024-01-02"),
            ("WHERE city = 'x'::text AND active = false", "city=x active=false"),
            ("WHERE city = $$it's$$", "city=it's"),
            ("WHERE n BETWEEN 1 AND 5 AND city = 'a'", "city=a"),
            // Not certain.
            ("WHERE city = 'a' OR n = 1", ""),
            ("WHERE n = 1 AND (city = 'a' OR city = 'b')", "n=1"),
            ("WHERE n > 1 AND n >= 2 AND n <> 3 AND n != 4 AND city LIKE 'a%'", ""),
            ("WHERE city IN ('a', 'b') AND n IN (SELECT a FROM line WHERE b = 2)", ""),
            ("WHERE n = 1 AND n = 2 AND city = 'a'", "city=a"),
            ("WHERE n = 1 + 1 AND lower(city) = 'a' AND city = upper('b')", ""),
            ("WHERE city IS NOT NULL AND NOT n = 1 AND n AND city = NULL", ""),
            ("WHERE EXISTS (SELECT 1 FROM line WHERE n = 5)", ""),
            // The key: that row is there.
            ("WHERE id = 5 AND city = 'a'", "city=a"),
        ] {
            assert_eq!(read(&Syntax::default(), "t", &all, rest), is, "{rest}");
        }
        assert_eq!(read(&Syntax::default(), "line", &["a", "b"], "WHERE a = 1"), "a=1");
        assert_eq!(read(&Syntax::default(), "line", &["a", "b"], "WHERE a = 1 AND b = 2"), "");
        let my = Db::Mysql.syntax();
        assert_eq!(read(&my, "t", &all, r#"WHERE city = "a\\b\'c""#), "city=a\\b'c");
        assert_eq!(read(&my, "t", &all, "WHERE `city` = 'x'"), "city=x");
    }

    #[test]
    fn values() {
        let v = |db: Db, ty: &str, v: &str| literal(db, &db.syntax(), ty, Some(v));
        assert_eq!(v(Db::Nucleus, "int", "-5").unwrap(), "(-5)");
        assert_eq!(v(Db::Postgres, "text", "it's").unwrap(), "'it''s'");
        assert_eq!(
            v(Db::Postgres, "timestamptz", "2024-01-01 00:00:00+00").unwrap(),
            "'2024-01-01 00:00:00+00'"
        );
        assert_eq!(v(Db::Mysql, "tinyint(1)", "true").unwrap(), "1");
        assert_eq!(v(Db::Mysql, "varbinary(4)", "\\x01FF").unwrap(), "X'01ff'");
        assert_eq!(v(Db::Oracle, "DATE", "2024-01-02").unwrap(), "DATE '2024-01-02'");
        assert_eq!(v(Db::Oracle, "DATE", "2024-01-02 03:04:05").unwrap(), "TIMESTAMP '2024-01-02 03:04:05'");
        assert!(v(Db::Nucleus, "int", "1; DROP TABLE x").is_err());
        assert!(v(Db::Mysql, "blob", "x'; --").is_err());
        assert_eq!(literal(Db::Nucleus, &Syntax::default(), "int", None).unwrap(), "NULL");
    }
}
