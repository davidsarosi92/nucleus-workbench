// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! A diagram's plan, whole: tables of one schema or of several, and views,
//! beside what the database has; and the statements that make it so, in an
//! order in which nothing waits for what is not there yet.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::compare::{self, Comparison, Difference};
use crate::complete;
use crate::design::{self, Kind, TableDesign, texts};
use crate::driver::{Catalog, Failure, Session, Table, TableColumn, TableKind};
use crate::sql::{self, JOINT, Syntax};

/// A view as it is made: by its query.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct View {
    pub was: Option<String>,
    pub name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub schema: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub was_schema: String,
    /// Its rows are kept.
    pub materialized: bool,
    /// Between its name and its query: names of its columns, options.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub head: String,
    pub sql: String,
}

/// A plan, or what is there of it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Drawing {
    /// The schemas it is about, the database's names for them; none where
    /// there is only one.
    pub schemas: Vec<String>,
    pub tables: Vec<TableDesign>,
    pub views: Vec<View>,
}

// ---------------------------------------------------------------- reading

fn question(kind: Kind, several: bool) -> &'static str {
    match kind {
        Kind::Nucleus if several => {
            "SELECT schema_name, name, CASE kind WHEN 'view' THEN 'v' ELSE 'm' END, definition \
             FROM nc_catalog.definitions WHERE kind IN ('view', 'materialized view')"
        }
        Kind::Nucleus => {
            "SELECT '', name, CASE kind WHEN 'view' THEN 'v' ELSE 'm' END, definition \
             FROM nc_catalog.definitions WHERE kind IN ('view', 'materialized view')"
        }
        Kind::Postgres => {
            // Its options are not in its text, and would be lost with it.
            "SELECT n.nspname::text, c.relname::text, c.relkind::text, \
             CASE WHEN c.relkind = 'v' THEN coalesce('CREATE VIEW v WITH (' || array_to_string(c.reloptions, ', ') || ') AS ', '') \
             ELSE '' END || pg_get_viewdef(c.oid, true) \
             FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace \
             WHERE c.relkind IN ('v', 'm') AND n.nspname NOT IN ('pg_catalog', 'information_schema') \
               AND NOT EXISTS (SELECT 1 FROM pg_depend d WHERE d.objid = c.oid AND d.deptype = 'e')"
        }
        Kind::Mysql | Kind::Mariadb => {
            "SELECT TABLE_SCHEMA, TABLE_NAME, 'v', VIEW_DEFINITION FROM information_schema.VIEWS \
             WHERE TABLE_SCHEMA NOT IN ('sys', 'mysql', 'information_schema', 'performance_schema')"
        }
        Kind::Sqlserver => {
            "SELECT SCHEMA_NAME(schema_id), name, 'v', OBJECT_DEFINITION(object_id) FROM sys.views \
             WHERE is_ms_shipped = 0"
        }
        // One after the other: a LONG cannot be in a union.
        Kind::Oracle => {
            "SELECT owner, view_name, 'v', text FROM all_views WHERE owner IN (SELECT username FROM \
             all_users WHERE oracle_maintained = 'N')"
        }
    }
}

const ORACLE_KEPT: &str = "SELECT owner, mview_name, 'm', query FROM all_mviews";

/// The head and the query of a view's whole text; one that is a query
/// already is so.
fn body(text: &str, syntax: &Syntax) -> (String, String) {
    let tokens: Vec<_> =
        sql::tokens_in(text, syntax).into_iter().filter(|t| t.kind != sql::Kind::Comment).collect();
    let word = |i: usize| tokens.get(i).map_or("", |t| &text[t.span.clone()]);
    let whole = || (String::new(), text.trim().trim_end_matches(';').trim_end().to_string());
    if !word(0).eq_ignore_ascii_case("CREATE") {
        return whole();
    }
    let Some(view) = (0..tokens.len()).find(|&i| word(i).eq_ignore_ascii_case("VIEW")) else {
        return whole();
    };
    // Its name, with a schema before it perhaps.
    let mut i = view + 1;
    while word(i + 1) == "." {
        i += 2;
    }
    let mut deep = 0;
    for (n, t) in tokens.iter().enumerate().skip(i + 1) {
        match word(n) {
            "(" => deep += 1,
            ")" => deep -= 1,
            w if deep == 0 && w.eq_ignore_ascii_case("AS") => {
                let from = tokens[i].span.end;
                return (
                    text[from..t.span.start].trim().to_string(),
                    text[t.span.end..].trim().trim_end_matches(';').trim_end().to_string(),
                );
            }
            _ => {}
        }
    }
    whole()
}

/// What `schemas` have; without any, the one in use. Views are told as the
/// schema in use sees them, whichever they are in.
pub fn read(s: &mut dyn Session, kind: Kind, schemas: &[String]) -> Result<Drawing, Failure> {
    let syntax = s.caps().syntax;
    let mut out = Drawing::default();
    let home = if schemas.is_empty() { String::new() } else { s.catalog()?.schema };
    if schemas.is_empty() {
        out.tables = design::read(s, kind)?;
    } else {
        let there = s.catalog()?.schemas;
        for name in schemas.iter().filter(|n| there.contains(n)) {
            s.choose_schema(name)?;
            let mut all = design::read(s, kind)?;
            for t in &mut all {
                (t.schema, t.was_schema) = (name.clone(), name.clone());
            }
            out.tables.append(&mut all);
            out.schemas.push(name.clone());
        }
        s.choose_schema(&home)?;
    }
    let own = if schemas.is_empty() { s.catalog()?.schema } else { home };
    let several = design::several(s);
    let mut rows = design::steady(s, kind, |s| texts(s, question(kind, several)))?;
    if kind == Kind::Oracle {
        rows.append(&mut design::steady(s, kind, |s| texts(s, ORACLE_KEPT))?);
    }
    for r in rows {
        let [schema, name, what, text] = &r[..] else { continue };
        let here = if schemas.is_empty() {
            schema.is_empty() || *schema == own
        } else {
            out.schemas.contains(schema)
        };
        // Without a text it may not be seen: then it is not to be changed.
        if !here || text.trim().is_empty() {
            continue;
        }
        let (head, sql) = body(text, &syntax);
        let schema = if schemas.is_empty() { String::new() } else { schema.clone() };
        out.views.push(View {
            was: Some(name.clone()),
            name: name.clone(),
            was_schema: schema.clone(),
            schema,
            materialized: what == "m",
            head,
            sql,
        });
    }
    // nucleus always tells the columns' names; where they are the query's own
    // they would hold on to it when it is changed.
    if kind == Kind::Nucleus && out.views.iter().any(|v| !v.head.is_empty()) {
        let all = s.catalog()?;
        for v in &mut out.views {
            let told = named_columns(&v.head, &syntax);
            let own = columns(&v.sql, &all, &syntax);
            if !told.is_empty() && told.iter().eq(own.iter().map(|c| &c.0)) {
                v.head = v.head.split_once(')').map(|h| h.1.trim().to_string()).unwrap_or_default();
            }
        }
    }
    out.views.sort_by(|a, b| (&a.schema, &a.name).cmp(&(&b.schema, &b.name)));
    Ok(out)
}

// ----------------------------------------------------------- what is in one

/// The catalog a plan would have, `home` being the schema names are looked
/// up in.
fn catalog(d: &Drawing, home: &str) -> Catalog {
    let schema = |s: &String| if s == home { String::new() } else { s.clone() };
    let tables = d.tables.iter().map(|t| Table {
        schema: schema(&t.schema),
        name: t.name.clone(),
        kind: TableKind::Table,
        columns: t
            .columns
            .iter()
            .map(|c| TableColumn {
                name: c.name.clone(),
                type_name: c.type_name.clone(),
                nullable: c.nullable,
                primary_key: t.key.contains(&c.name),
            })
            .collect(),
    });
    let views = d.views.iter().map(|v| Table {
        schema: schema(&v.schema),
        name: v.name.clone(),
        kind: if v.materialized { TableKind::Materialized } else { TableKind::View },
        columns: Vec::new(),
    });
    Catalog {
        schema: home.into(),
        schemas: d.schemas.clone(),
        tables: tables.chain(views).collect(),
        ..Catalog::default()
    }
}

/// What a view shows and reads.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Shape {
    /// Name and type; no type where it is computed.
    pub columns: Vec<(String, String)>,
    /// Schema and name of each table or view it reads from.
    pub reads: Vec<(String, String)>,
}

fn unquoted(word: &str) -> String {
    let q = word.chars().next().filter(|c| matches!(c, '"' | '`' | '['));
    match q {
        Some(q) => {
            let close = if q == '[' { ']' } else { q };
            let inner = word[1..].strip_suffix(close).unwrap_or(&word[1..]);
            inner.replace(&format!("{close}{close}"), &close.to_string())
        }
        None => word.into(),
    }
}

/// The columns of a query, as far as its text tells: by their names and
/// aliases, a `*` by what it reads from.
fn columns(text: &str, all: &Catalog, syntax: &Syntax) -> Vec<(String, String)> {
    let tokens: Vec<_> =
        sql::tokens_in(text, syntax).into_iter().filter(|t| t.kind != sql::Kind::Comment).collect();
    let word = |i: usize| tokens.get(i).map_or("", |t| &text[t.span.clone()]);
    let is_name =
        |i: usize| tokens.get(i).is_some_and(|t| matches!(t.kind, sql::Kind::Word | sql::Kind::Quoted));
    // The outermost SELECT: after a WITH the ones in parentheses are not it.
    let mut deep = 0;
    let mut from = None;
    let mut items: Vec<(usize, usize)> = Vec::new();
    let mut start = 0;
    for i in 0..tokens.len() {
        match word(i) {
            "(" => deep += 1,
            ")" => deep -= 1,
            w if deep == 0 && from.is_none() && w.eq_ignore_ascii_case("SELECT") => {
                start = i + 1;
                if matches!(&*word(start).to_ascii_uppercase(), "DISTINCT" | "ALL") {
                    start += 1;
                }
                from = Some(tokens.len());
            }
            "," if deep == 0 && from.is_some() => {
                items.push((start, i));
                start = i + 1;
            }
            w if deep == 0
                && from.is_some()
                && matches!(
                    &*w.to_ascii_uppercase(),
                    "FROM"
                        | "WHERE"
                        | "GROUP"
                        | "HAVING"
                        | "ORDER"
                        | "LIMIT"
                        | "UNION"
                        | "EXCEPT"
                        | "INTERSECT"
                ) =>
            {
                items.push((start, i));
                start = usize::MAX;
                break;
            }
            _ => {}
        }
    }
    if from.is_none() {
        return Vec::new();
    }
    if start != usize::MAX && start < tokens.len() {
        items.push((start, tokens.len()));
    }
    let sources = complete::sources(text, all, syntax);
    let alike = |a: &str, b: &str| a.eq_ignore_ascii_case(b);
    let mut out: Vec<(String, String)> = Vec::new();
    for (a, b) in items.into_iter().filter(|(a, b)| a < b) {
        let last = b - 1;
        if word(last) == "*" && (last == a || word(last - 1) == ".") {
            let whose = (last >= a + 2).then(|| unquoted(word(last - 2)));
            for (t, alias) in &sources {
                if whose.as_ref().is_none_or(|w| alike(w, &unquoted(alias))) {
                    out.extend(t.columns.iter().map(|c| (c.name.clone(), c.type_name.clone())));
                }
            }
            continue;
        }
        // `t.c`, `c`, `… AS n`, `… n`.
        let path = (a..=last).all(|i| if (i - a) % 2 == 0 { is_name(i) } else { word(i) == "." });
        let plain = |from: usize, to: usize| {
            let column = unquoted(word(to));
            let whose = (to >= from + 2).then(|| unquoted(word(to - 2)));
            sources
                .iter()
                .filter(|(_, alias)| whose.as_ref().is_none_or(|w| alike(w, &unquoted(alias))))
                .find_map(|(t, _)| t.columns.iter().find(|c| alike(&c.name, &column)))
                .map_or(String::new(), |c| c.type_name.clone())
        };
        if path && (last - a) % 2 == 0 {
            out.push((unquoted(word(last)), plain(a, last)));
        } else if is_name(last)
            && last > a
            && !word(last).eq_ignore_ascii_case("END")
            && word(last - 1) != "."
        {
            let end = if word(last - 1).eq_ignore_ascii_case("AS") { last - 1 } else { last };
            let bare = end > a
                && (a..end).all(|i| if (i - a) % 2 == 0 { is_name(i) } else { word(i) == "." })
                && (end - 1 - a) % 2 == 0;
            out.push((unquoted(word(last)), if bare { plain(a, end - 1) } else { String::new() }));
        } else {
            // The database names it: after its function, mostly.
            let name =
                if is_name(a) { word(a).to_ascii_lowercase() } else { format!("column {}", out.len() + 1) };
            out.push((name, String::new()));
        }
    }
    out
}

/// The names at the head of a view: `(a, b)`.
fn named_columns(head: &str, syntax: &Syntax) -> Vec<String> {
    if !head.starts_with('(') {
        return Vec::new();
    }
    sql::tokens_in(head, syntax)
        .into_iter()
        .take_while(|t| &head[t.span.clone()] != ")")
        .filter(|t| matches!(t.kind, sql::Kind::Word | sql::Kind::Quoted))
        .map(|t| unquoted(&head[t.span]))
        .collect()
}

/// Of each view in the plan, one after the other: a view may read from one
/// before it or after it.
pub fn shapes(d: &Drawing, home: &str, syntax: &Syntax) -> Vec<Shape> {
    let mut all = catalog(d, home);
    let first = d.tables.len();
    let mut out = vec![Shape::default(); d.views.len()];
    for i in order(d, home, syntax) {
        let v = &d.views[i];
        let mut found = columns(&v.sql, &all, syntax);
        for (c, n) in found.iter_mut().zip(named_columns(&v.head, syntax)) {
            c.0 = n;
        }
        all.tables[first + i].columns = found
            .iter()
            .map(|(name, type_name)| TableColumn {
                name: name.clone(),
                type_name: type_name.clone(),
                ..TableColumn::default()
            })
            .collect();
        out[i] = Shape { columns: found, reads: sources(v, &all, home, syntax) };
    }
    out
}

/// Schema and name of what a view reads from.
fn sources(v: &View, all: &Catalog, home: &str, syntax: &Syntax) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = complete::tables_of(&v.sql, all, syntax)
        .into_iter()
        .map(|t| (if t.schema.is_empty() { home.to_string() } else { t.schema.clone() }, t.name.clone()))
        .filter(|(s, n)| !(*n == v.name && (*s == v.schema || v.schema.is_empty())))
        .collect();
    if v.schema.is_empty() {
        for s in &mut out {
            s.0.clear();
        }
    }
    let mut seen = HashSet::new();
    out.retain(|s| seen.insert(s.clone()));
    out
}

/// The views, each after those it reads from.
fn order(d: &Drawing, home: &str, syntax: &Syntax) -> Vec<usize> {
    let all = catalog(d, home);
    let at: HashMap<(&str, &str), usize> =
        d.views.iter().enumerate().map(|(i, v)| ((&*v.schema, &*v.name), i)).collect();
    let needs: Vec<Vec<usize>> = d
        .views
        .iter()
        .map(|v| {
            let of = sources(v, &all, home, syntax);
            of.iter().filter_map(|(s, n)| at.get(&(&**s, &**n)).copied()).collect()
        })
        .collect();
    let mut out: Vec<usize> = Vec::new();
    let mut left: Vec<usize> = (0..d.views.len()).collect();
    while !left.is_empty() {
        let ready = left.iter().position(|&i| needs[i].iter().all(|n| out.contains(n)));
        // In a circle no order serves: the database says so.
        out.push(left.remove(ready.unwrap_or(0)));
    }
    out
}

/// The query that joins these by their keys, for a view begun with them.
pub fn joined(d: &Drawing, home: &str, names: &[(String, String)], syntax: &Syntax) -> String {
    let of = |s: &str, n: &str| d.tables.iter().find(|t| t.schema == s && t.name == n);
    let path = |s: &str, n: &str| if s == home { syntax.name(n) } else { syntax.path(s, n) };
    let mut short: Vec<String> = Vec::new();
    for (_, n) in names {
        let first: String =
            n.chars().find(|c| c.is_ascii_alphabetic()).unwrap_or('t').to_lowercase().collect();
        let mut a = first.clone();
        for i in 2.. {
            if !short.contains(&a) {
                break;
            }
            a = format!("{first}{i}");
        }
        short.push(a);
    }
    if let [(s, n)] = names {
        return format!("SELECT *\nFROM {}", path(s, n));
    }
    // One name for two columns no view takes.
    let mut seen = HashSet::new();
    let mut items = Vec::new();
    for ((s, n), a) in names.iter().zip(&short) {
        let Some(t) = of(s, n) else {
            items.push(format!("{a}.*"));
            continue;
        };
        for c in &t.columns {
            let own = format!("{a}.{}", syntax.name(&c.name));
            let mut name = c.name.clone();
            if !seen.insert(name.to_ascii_lowercase()) {
                name = format!("{n}_{}", c.name);
                for i in 2.. {
                    if seen.insert(name.to_ascii_lowercase()) {
                        break;
                    }
                    name = format!("{n}_{}_{i}", c.name);
                }
            }
            items.push(if name == c.name { own } else { format!("{own} AS {}", syntax.name(&name)) });
        }
    }
    let mut out = format!("SELECT {}", items.join(", "));
    for (i, ((s, n), a)) in names.iter().zip(&short).enumerate() {
        if i == 0 {
            out += &format!("\nFROM {} {a}", path(s, n));
            continue;
        }
        let refers = |x: usize, y: usize| {
            let ((xs, xn), (ys, yn)) = (&names[x], &names[y]);
            of(xs, xn)?
                .foreign_keys
                .iter()
                .find(|k| k.to == *yn && (k.to_schema == *ys || k.to_schema.is_empty() && xs == ys))
                .map(|k| {
                    let on = k.columns.iter().zip(&k.to_columns);
                    on.map(|(m, t)| {
                        format!("{}.{} = {}.{}", short[x], syntax.name(m), short[y], syntax.name(t))
                    })
                    .collect::<Vec<_>>()
                    .join(" AND ")
                })
        };
        let on = (0..i).find_map(|o| refers(i, o).or_else(|| refers(o, i)));
        match on {
            Some(on) => out += &format!("\nJOIN {} {a} ON {on}", path(s, n)),
            None => out += &format!("\nCROSS JOIN {} {a}", path(s, n)),
        }
    }
    out
}

// -------------------------------------------------------------- comparing

fn join(schema: &str, name: &str) -> String {
    if schema.is_empty() { name.into() } else { format!("{schema}{JOINT}{name}") }
}

fn shown(s: &str) -> String {
    s.replace(JOINT, ".")
}

/// Its tables, each called by its schema too.
fn joined_names(d: &Drawing, known: &[String]) -> Vec<TableDesign> {
    let mut out = d.tables.clone();
    for t in &mut out {
        for k in &mut t.foreign_keys {
            let to = if k.to_schema.is_empty() { t.schema.clone() } else { k.to_schema.clone() };
            // One that is not looked at stays named beside.
            if to.is_empty() || known.contains(&to) {
                k.to = join(&to, &k.to);
                k.to_schema.clear();
            }
        }
        t.was = t.was.take().map(|w| join(&t.was_schema, &w));
        t.name = join(&t.schema, &t.name);
        (t.schema, t.was_schema) = (String::new(), String::new());
    }
    out
}

/// What makes `there` like `plan`; of `only` these, if given, by their names
/// as they are told (`schema.name`). `home`: the schema names are looked up
/// in.
pub fn compare(
    kind: Kind,
    syntax: &Syntax,
    plan: &Drawing,
    there: &Drawing,
    home: &str,
    only: Option<&[String]>,
) -> Result<Comparison, String> {
    let known: Vec<String> =
        plan.schemas.iter().chain(&there.schemas).cloned().collect::<BTreeSet<_>>().into_iter().collect();
    let (from, to) = (joined_names(plan, &known), joined_names(there, &known));
    let pick: Option<Vec<String>> = only.map(|o| {
        let all = from.iter().chain(&to).map(|t| t.name.clone());
        let capitals = all.clone().map(|n| {
            let (s, own) = sql::parted(&n);
            join(s, &own.to_ascii_uppercase())
        });
        all.chain(capitals).filter(|n| o.contains(&shown(n))).collect()
    });
    let mut out = compare::planned(kind, syntax, &from, &to, pick.as_deref())?;
    let chosen = |name: &String| only.is_none_or(|o| o.contains(name));

    let mut first: Vec<String> = Vec::new();
    for s in plan.schemas.iter().filter(|s| !there.schemas.contains(s)) {
        first.push(format!("CREATE SCHEMA {}", syntax.name(s)));
    }

    // Views.
    let path = |s: &str, n: &str| if s.is_empty() { syntax.name(n) } else { syntax.path(s, n) };
    let full = |v: &View| shown(&join(&v.schema, &v.name));
    let was = |v: &View| {
        let w = v.was.as_ref()?;
        there.views.iter().find(|o| o.name == *w && o.schema == v.was_schema)
    };
    let same_text = |a: &str, b: &str| {
        let plain = |s: &str| s.trim().trim_end_matches(';').split_whitespace().collect::<Vec<_>>().join(" ");
        plain(a) == plain(b)
    };
    let mut names = BTreeMap::new();
    for v in &plan.views {
        if names.insert(full(v), ()).is_some()
            || out.tables.iter().any(|t| t.state != "gone" && shown(&t.name) == full(v))
        {
            return Err(format!("two are called {}", full(v)));
        }
    }
    // Those that stand on a column that goes or changes: PostgreSQL gives
    // neither up while a view reads it.
    let strict = matches!(kind, Kind::Postgres | Kind::Nucleus);
    let mut moved: HashSet<(String, String)> = HashSet::new();
    let mut touched: HashSet<(String, String)> = HashSet::new();
    for d in &out.tables {
        if d.state != "changed" || !chosen(&shown(&d.name)) {
            continue;
        }
        let Some(t) = from.iter().find(|t| t.name == d.name) else { continue };
        let old = t
            .was
            .as_ref()
            .and_then(|w| to.iter().find(|o| o.name == *w))
            .or(to.iter().find(|o| o.name == t.name));
        let Some(old) = old else { continue };
        let at = |n: &str| {
            let (s, n) = sql::parted(n);
            (s.to_string(), n.to_string())
        };
        for c in &old.columns {
            let now = t.columns.iter().find(|n| n.was.as_ref() == Some(&c.name) || n.name == c.name);
            if now.is_none_or(|n| !n.type_name.eq_ignore_ascii_case(&c.type_name)) {
                touched.insert(at(&old.name));
            }
            if now.is_none_or(|n| n.name != c.name) || t.name != old.name {
                moved.insert(at(&old.name));
            }
        }
    }
    for d in out.tables.iter().filter(|d| d.state == "gone" && chosen(&shown(&d.name))) {
        let (s, n) = sql::parted(&d.name);
        touched.insert((s.into(), n.into()));
    }

    let now = catalog(there, home);
    let (mut drops, mut makes): (Vec<&View>, Vec<&View>) = (Vec::new(), Vec::new());
    let mut warnings = Vec::new();
    for i in order(plan, home, syntax) {
        let v = &plan.views[i];
        let old = was(v).or_else(|| there.views.iter().find(|o| o.name == v.name && o.schema == v.schema));
        let mut what = Vec::new();
        if let Some(o) = old {
            if (&o.name, &o.schema) != (&v.name, &v.schema) {
                what.push(format!("it was called {}", full(o)));
            }
            if !same_text(&o.sql, &v.sql) || !same_text(&o.head, &v.head) {
                what.push("its query is another".into());
            }
            if o.materialized != v.materialized {
                what.push(if v.materialized { "its rows are kept" } else { "its rows are not kept" }.into());
            }
        }
        let problem = if v.name.trim().is_empty() {
            "it needs a name"
        } else if v.sql.trim().is_empty() {
            "it needs a query"
        } else {
            ""
        };
        let state = match old {
            None => "new",
            Some(_) if what.is_empty() => "same",
            _ => "changed",
        };
        out.tables.push(Difference { name: full(v), state, what, problem: problem.into(), view: true });
        if state == "same" || !problem.is_empty() || !chosen(&full(v)) {
            continue;
        }
        makes.push(v);
        if let Some(o) = old {
            let replaced =
                !strict && o.name == v.name && o.schema == v.schema && !o.materialized && !v.materialized;
            if !replaced {
                drops.push(o);
            }
        }
    }
    for o in &there.views {
        let gone = !plan.views.iter().any(|v| {
            (v.name == o.name && v.schema == o.schema)
                || was(v).is_some_and(|w| w.name == o.name && w.schema == o.schema)
        });
        if gone {
            out.tables.push(Difference {
                name: full(o),
                state: "gone",
                what: Vec::new(),
                problem: String::new(),
                view: true,
            });
            // Not without being asked for.
            if only.is_some_and(|l| l.contains(&full(o))) {
                drops.push(o);
            }
        }
    }
    // And those that read from one of these step aside, and come back.
    if strict {
        loop {
            let gone: HashSet<(String, String)> =
                drops.iter().map(|v| (v.schema.clone(), v.name.clone())).collect();
            let next = there.views.iter().find(|o| {
                !gone.contains(&(o.schema.clone(), o.name.clone()))
                    && sources(o, &now, home, syntax).iter().any(|s| gone.contains(s) || touched.contains(s))
            });
            let Some(o) = next else { break };
            drops.push(o);
            let mine =
                plan.views.iter().find(|v| was(v).is_some_and(|w| w.name == o.name && w.schema == o.schema));
            let back = mine.filter(|v| chosen(&full(v))).unwrap_or(o);
            if !makes.iter().any(|m| m.name == back.name && m.schema == back.schema) {
                makes.push(back);
            }
        }
    } else {
        for v in &there.views {
            let reads = sources(v, &now, home, syntax);
            let own = makes.iter().any(|m| was(m).is_some_and(|w| w.name == v.name && w.schema == v.schema));
            if let Some((s, n)) =
                reads.iter().find(|s| touched.contains(s) || moved.contains(s)).filter(|_| !own)
            {
                warnings.push(format!(
                    "{} reads from {}, which is changed: look it over.",
                    full(v),
                    shown(&join(s, n))
                ));
            }
        }
    }
    let kind_of = |v: &View| if v.materialized { "MATERIALIZED VIEW" } else { "VIEW" };
    // What reads goes before what it reads from.
    let back = order(there, home, syntax);
    let place = |v: &View| {
        back.iter().position(|&i| there.views[i].name == v.name && there.views[i].schema == v.schema)
    };
    drops.sort_by_key(|v| std::cmp::Reverse(place(v)));
    for v in &drops {
        first.push(format!("DROP {} {}", kind_of(v), path(&v.schema, &v.name)));
        if v.materialized {
            warnings.push(format!("{} is made anew: indexes and privileges it had go with it.", full(v)));
        } else if strict {
            warnings
                .push(format!("{} is made anew: privileges given on it have to be given again.", full(v)));
        }
    }
    let gone = |v: &View| !makes.iter().any(|m| m.name == v.name && m.schema == v.schema);
    warnings
        .retain(|w| !drops.iter().any(|v| gone(v) && w.starts_with(&format!("{} is made anew", full(v)))));
    let made = Drawing {
        schemas: plan.schemas.clone(),
        tables: plan.tables.clone(),
        views: makes.iter().map(|v| (*v).clone()).collect(),
    };
    let mut last = Vec::new();
    for i in order(&made, home, syntax) {
        let v = &made.views[i];
        let dropped = drops.iter().any(|d| d.name == v.name && d.schema == v.schema);
        let there = there.views.iter().any(|o| o.name == v.name && o.schema == v.schema);
        let verb = match kind {
            _ if !there || dropped => "CREATE",
            Kind::Sqlserver => "CREATE OR ALTER",
            _ => "CREATE OR REPLACE",
        };
        let head = if v.head.trim().is_empty() { String::new() } else { format!(" {}", v.head.trim()) };
        let sql = v.sql.trim().trim_end_matches(';').trim_end();
        last.push(format!("{verb} {} {}{head} AS\n{sql}", kind_of(v), path(&v.schema, &v.name)));
    }

    first.append(&mut out.script.statements);
    first.append(&mut last);
    out.script.statements = first;
    out.script.warnings.append(&mut warnings);
    for d in &mut out.tables {
        d.name = shown(&d.name);
        d.problem = shown(&d.problem);
        d.what.iter_mut().for_each(|w| *w = shown(w));
    }
    out.script.warnings.iter_mut().for_each(|w| *w = shown(w));
    out.tables.sort_by(|a, b| (a.view, &a.name).cmp(&(b.view, &b.name)));
    Ok(out)
}
