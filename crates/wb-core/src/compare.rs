// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! Two schemas of the same kind of database side by side: what differs, and
//! the statements that make one like the other. Rows are not looked at.

use std::collections::HashSet;

use serde::Serialize;

use crate::design::{self, Index, Kind, Reference, Script, TableDesign};
use crate::sql::{JOINT, Syntax, parted};

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Difference {
    pub name: String,
    /// `new`, `gone`, `changed` or `same`, seen from the one to be changed.
    pub state: &'static str,
    /// In words.
    pub what: Vec<String>,
    /// Why it cannot be made so: the script is without it.
    pub problem: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub view: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Comparison {
    pub tables: Vec<Difference>,
    pub script: Script,
}

/// Without what is another in every schema: the schema's own name in it.
fn body(i: &Index) -> (&[String], bool, &str, bool, &str, &str) {
    let own = if i.special { i.definition.split_once(" USING ").map_or(&*i.definition, |d| d.1) } else { "" };
    // The usual kind goes without saying.
    let method = if i.method == "btree" { "" } else { &*i.method };
    (&i.columns, i.unique, method, i.constraint, own, &i.condition)
}

fn follows(a: &str) -> &str {
    if a.is_empty() { "no action" } else { a }
}

type Relation<'a> = (&'a [String], &'a str, &'a str, &'a [String], &'a str, &'a str, &'a str, bool);

fn relation(k: &Reference) -> Relation<'_> {
    let does = (follows(&k.on_delete), follows(&k.on_update));
    (&k.columns, &k.to_schema, &k.to, &k.to_columns, does.0, does.1, &k.late, k.unchecked)
}

/// `list`'s part that is the same as one of `there`, by its name first; one
/// alike under another name (given by the database itself) is the same too.
fn matched<T>(
    list: &mut [T],
    there: &[T],
    name: fn(&T) -> &String,
    alike: impl Fn(&T, &T) -> bool,
    take: impl Fn(&mut T, Option<&T>),
) {
    let mut free: Vec<usize> = (0..there.len()).collect();
    let mut left = Vec::new();
    for (n, one) in list.iter_mut().enumerate() {
        match free.iter().position(|&i| name(&there[i]) == name(one)) {
            Some(p) => take(one, Some(&there[free.remove(p)])),
            None => left.push(n),
        }
    }
    for n in left {
        let p = free.iter().position(|&i| alike(&there[i], &list[n]));
        let found = p.map(|p| &there[free.remove(p)]);
        take(&mut list[n], found);
    }
}

/// Its name, if it was given another on paper since it was read. One read
/// from a database is called as it was.
fn renamed(was: &Option<String>, name: &str) -> Option<String> {
    (!name.is_empty() && was.as_ref().is_some_and(|w| w != name)).then(|| name.to_string())
}

/// `from`, as a change of `to`: what is there already is called as it is.
fn aimed(
    kind: Kind,
    from: &TableDesign,
    to: Option<&TableDesign>,
    warnings: &mut Vec<String>,
) -> TableDesign {
    let mut t = from.clone();
    t.was = to.and_then(|b| b.was.clone());
    for c in &mut t.columns {
        let old = to.and_then(|b| b.columns.iter().find(|o| o.name == c.name));
        c.was = old.and_then(|o| o.was.clone());
        let counted = |d: &str| d.trim_start().to_ascii_lowercase().starts_with("nextval(");
        match old {
            // The name of its default's constraint.
            Some(o) if kind == Kind::Sqlserver => c.extra.clone_from(&o.extra),
            None if kind == Kind::Sqlserver => c.extra.clear(),
            _ => {}
        }
        if counted(&c.default) {
            match old {
                // Each counts by a sequence of its own.
                Some(o) if counted(&o.default) => c.default.clone_from(&o.default),
                _ if kind == Kind::Postgres => {
                    c.default.clear();
                    c.identity = true;
                }
                _ => {
                    warnings.push(format!("{}.{} counts by a sequence that has to be there.", t.name, c.name))
                }
            }
        }
    }
    let none = TableDesign::default();
    let b = to.unwrap_or(&none);
    if b.key == t.key {
        t.key_name.clone_from(&b.key_name);
    }
    let table = kind_name(kind, &t.name);
    matched(
        &mut t.indexes,
        &b.indexes,
        |i| &i.name,
        |a, b| body(a) == body(b),
        |i, old| match old {
            Some(o) if body(o) == body(i) => {
                let name = renamed(&i.was, &i.name).unwrap_or_else(|| o.name.clone());
                *i = o.clone();
                i.name = name;
            }
            // One with more to it is made anew, not changed.
            _ => {
                i.was = None;
                if i.special
                    && let Some((head, rest)) = i.definition.split_once(" USING ")
                    && let Some((head, _)) = head.split_once(" ON ")
                {
                    i.definition = format!("{head} ON {table} USING {rest}");
                }
            }
        },
    );
    matched(
        &mut t.checks,
        &b.checks,
        |c| &c.name,
        |a, b| a.expression == b.expression && a.unchecked == b.unchecked,
        |c, old| match old {
            Some(o) if o.expression == c.expression && o.unchecked == c.unchecked => {
                let name = renamed(&c.was, &c.name).unwrap_or_else(|| o.name.clone());
                *c = o.clone();
                c.name = name;
            }
            _ => c.was = None,
        },
    );
    matched(
        &mut t.foreign_keys,
        &b.foreign_keys,
        |k| &k.name,
        |a, b| relation(a) == relation(b),
        |k, old| match old {
            // Under another name it goes, and is made again.
            Some(o) if relation(o) == relation(k) && renamed(&k.was, &k.name).is_none_or(|n| n == o.name) => {
                *k = o.clone();
            }
            _ => k.was = None,
        },
    );
    // Their order says nothing.
    t.indexes.sort_by_key(|i| {
        (b.indexes.iter().position(|o| o.was == i.was).unwrap_or(usize::MAX), i.name.clone())
    });
    t.checks.sort_by_key(|i| {
        (b.checks.iter().position(|o| o.was == i.was).unwrap_or(usize::MAX), i.name.clone())
    });
    t.foreign_keys.sort_by_key(|i| {
        (b.foreign_keys.iter().position(|o| o.was == i.was).unwrap_or(usize::MAX), i.name.clone())
    });
    t
}

fn kind_name(kind: Kind, name: &str) -> String {
    kind.syntax().name(name)
}

/// What is different between a table and what it is to be.
fn told(b: &TableDesign, a: &TableDesign) -> Vec<String> {
    let mut out = Vec::new();
    let none = |s: &str| if s.is_empty() { "none".to_string() } else { s.to_string() };
    for c in &a.columns {
        let Some(o) = b.columns.iter().find(|o| o.name == c.name) else {
            out.push(format!("{} is new: {}", c.name, c.type_name));
            continue;
        };
        if o.type_name != c.type_name {
            out.push(format!("{}: {} becomes {}", c.name, o.type_name, c.type_name));
        }
        if o.nullable != c.nullable {
            out.push(format!("{}: {}", c.name, if c.nullable { "may be NULL" } else { "may not be NULL" }));
        }
        if o.default != c.default {
            out.push(format!("{}: the default {} becomes {}", c.name, none(&o.default), none(&c.default)));
        }
        if (&o.generated, o.identity, &o.extra) != (&c.generated, c.identity, &c.extra) {
            out.push(format!("{}: how its values are made", c.name));
        }
        if o.check != c.check {
            out.push(format!("{}: its check {} becomes {}", c.name, none(&o.check), none(&c.check)));
        }
        if o.comment != c.comment {
            out.push(format!("{}: its comment", c.name));
        }
    }
    for c in b.columns.iter().filter(|c| !a.columns.iter().any(|n| n.name == c.name)) {
        out.push(format!("{} goes: {}", c.name, c.type_name));
    }
    if a.key != b.key {
        out.push(format!("the primary key ({}) becomes ({})", b.key.join(", "), a.key.join(", ")));
    }
    fn lists<T: PartialEq>(out: &mut Vec<String>, what: &str, b: &[T], a: &[T], name: fn(&T) -> &String) {
        for n in a.iter().filter(|n| !b.contains(n)) {
            let known = b.iter().any(|o| name(o) == name(n));
            out.push(format!("{what} {} is {}", name(n), if known { "another" } else { "new" }));
        }
        for o in b.iter().filter(|o| !a.iter().any(|n| name(n) == name(o))) {
            out.push(format!("{what} {} goes", name(o)));
        }
    }
    lists(&mut out, "the index", &b.indexes, &a.indexes, |i| &i.name);
    lists(&mut out, "the check", &b.checks, &a.checks, |i| &i.name);
    lists(&mut out, "the relation", &b.foreign_keys, &a.foreign_keys, |i| &i.name);
    if a.comment != b.comment {
        out.push("its comment".into());
    }
    out
}

/// What makes `to` like `from`; of `only` these tables, if given.
pub fn compare(
    kind: Kind,
    syntax: &Syntax,
    from: &[TableDesign],
    to: &[TableDesign],
    only: Option<&[String]>,
) -> Result<Comparison, String> {
    let mut out = Comparison::default();
    let mut warnings = Vec::new();
    // What is there, and what it is to be.
    let mut pairs: Vec<(Option<&TableDesign>, Option<TableDesign>)> = Vec::new();
    let mut names: Vec<&String> = from.iter().chain(to).map(|t| &t.name).collect();
    names.sort();
    names.dedup();
    for name in names {
        let chosen = only.is_none_or(|o| o.contains(name));
        let old = to.iter().find(|t| t.name == *name);
        let mut said = Vec::new();
        let new = from.iter().find(|t| t.name == *name).map(|t| aimed(kind, t, old, &mut said));
        let what = match (old, &new) {
            (Some(b), Some(a)) => told(b, a),
            _ => Vec::new(),
        };
        let state = match (old, &new) {
            (None, _) => "new",
            (_, None) => "gone",
            _ if what.is_empty() => "same",
            _ => "changed",
        };
        // Those with more to them are made by their own words.
        let own = new.clone().map(|mut t| {
            t.indexes.retain(|i| !i.special || i.was.is_some());
            t
        });
        let problem = match (&own, state) {
            (Some(own), "new" | "changed") => design::script(kind, syntax, to, old, Some(own)).err(),
            _ => None,
        };
        let fine = problem.is_none();
        out.tables.push(Difference {
            name: name.clone(),
            state,
            what,
            problem: problem.unwrap_or_default(),
            view: false,
        });
        if chosen && fine && state != "same" {
            warnings.append(&mut said);
            pairs.push((old, new));
        }
    }

    // Relations go first and come last, so that no table waits for another.
    let there: HashSet<&String> = to
        .iter()
        .map(|t| &t.name)
        .filter(|n| !pairs.iter().any(|(b, a)| a.is_none() && b.is_some_and(|b| b.name == **n)))
        .chain(pairs.iter().filter_map(|(_, a)| a.as_ref().map(|a| &a.name)))
        .collect();
    let mut steps: [Vec<Script>; 5] = Default::default();
    // One that stays refers to one that goes: that is said by the drop.
    let mut left: Vec<TableDesign> = to.to_vec();
    let mut middle = Vec::new();
    for (b, a) in &pairs {
        let kept: Vec<Reference> = b.map_or(Vec::new(), |b| {
            let stays = |k: &&Reference| a.as_ref().is_some_and(|a| a.foreign_keys.contains(k));
            b.foreign_keys.iter().filter(stays).cloned().collect()
        });
        let bare = b.map(|b| TableDesign { foreign_keys: kept.clone(), ..b.clone() });
        if let (Some(b), Some(bare)) = (b, &bare) {
            if b.foreign_keys.len() != kept.len() {
                steps[0].push(design::script(kind, syntax, to, Some(b), Some(bare))?);
            }
            if let Some(l) = left.iter_mut().find(|l| l.name == b.name) {
                l.foreign_keys.clone_from(&kept);
            }
        }
        middle.push((bare, kept));
    }
    for ((_, a), (bare, kept)) in pairs.iter().zip(middle) {
        let Some(a) = a else {
            steps[1].push(design::script(kind, syntax, &left, bare.as_ref(), None)?);
            continue;
        };
        let mut made = TableDesign { foreign_keys: kept, ..a.clone() };
        // Those with more to them are made by their own words.
        for i in made.indexes.extract_if(.., |i| i.special && i.was.is_none()) {
            if i.definition.starts_with("CREATE ") {
                steps[4].push(Script { statements: vec![i.definition], ..Script::default() });
            } else {
                warnings.push(format!(
                    "{}: the index {} is left out: it has more to it than is shown here.",
                    a.name, i.name
                ));
            }
        }
        let one = design::script(kind, syntax, &left, bare.as_ref(), Some(&made))
            .map_err(|e| format!("{}: {e}", a.name))?;
        steps[if bare.is_some() { 3 } else { 2 }].push(one);
        // As it is by then.
        let mut now = made.clone();
        now.was = Some(now.name.clone());
        for c in &mut now.columns {
            c.was = Some(c.name.clone());
        }
        for i in &mut now.indexes {
            i.was = Some(i.name.clone());
        }
        let mut all = now.clone();
        for k in a.foreign_keys.iter().filter(|k| k.was.is_none()) {
            if k.to_schema.is_empty() && !there.contains(&k.to) {
                warnings
                    .push(format!("{}: its relation to {} is left out: that is not there.", a.name, k.to));
            } else {
                all.foreign_keys.push(k.clone());
            }
        }
        if all != now {
            steps[4].push(design::script(kind, syntax, &left, Some(&now), Some(&all))?);
        }
    }
    for s in steps.into_iter().flatten() {
        out.script.statements.extend(s.statements);
        warnings.extend(s.warnings);
    }
    let mut seen = HashSet::new();
    warnings.retain(|w| seen.insert(w.clone()));
    out.script.warnings = warnings;
    Ok(out)
}

/// The same type under another of its names.
fn plainly(kind: Kind, t: &str) -> String {
    let t = t.trim().to_ascii_lowercase().replace(", ", ",");
    let (name, rest) = t.split_once('(').map_or((t.as_str(), String::new()), |(n, r)| (n, format!("({r}")));
    let postgres = matches!(kind, Kind::Nucleus | Kind::Postgres);
    let (name, rest) = match name.trim() {
        // How wide it is shown.
        "int" | "integer" | "bigint" | "smallint" | "tinyint" | "mediumint"
            if kind == Kind::Mariadb && !rest.starts_with("(1)") =>
        {
            (name.trim(), rest.split_once(')').map_or(String::new(), |r| r.1.to_string()))
        }
        n => (n, rest),
    };
    let name = match name {
        "int4" | "int" if postgres => "integer",
        "integer" if !postgres => "int",
        "int8" if postgres => "bigint",
        "int2" if postgres => "smallint",
        "bool" if postgres => "boolean",
        "float8" if postgres => "double precision",
        "float4" if postgres => "real",
        "decimal" if postgres => "numeric",
        "numeric" if !postgres => "decimal",
        "character varying" => "varchar",
        "character" => "char",
        "timestamp with time zone" if postgres => "timestamptz",
        "timestamp without time zone" => "timestamp",
        n => n,
    };
    format!("{name}{rest}")
}

/// What was drawn, called as the database would call it: names it takes in
/// capitals are so, types by the names it has for them.
fn settled(kind: Kind, syntax: &Syntax, plan: &[TableDesign], to: &[TableDesign]) -> Vec<TableDesign> {
    let capitals = syntax.plain == crate::sql::Plain::Upper;
    let fold = |n: &str, known: bool| {
        let (schema, own) = parted(n);
        let plain = own.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
        if !capitals || !plain || known {
            n.to_string()
        } else if schema.is_empty() {
            own.to_ascii_uppercase()
        } else {
            format!("{schema}{JOINT}{}", own.to_ascii_uppercase())
        }
    };
    let table = |n: &str| fold(n, to.iter().any(|t| t.name == n));
    let column = |t: &str, n: &str| {
        let there = to.iter().find(|x| x.name == table(t));
        fold(n, there.is_some_and(|x| x.columns.iter().any(|c| c.name == n)))
    };
    let mut plan = plan.to_vec();
    for t in &mut plan {
        let own = t.name.clone();
        t.name = table(&own);
        let all = |names: &mut Vec<String>, of: &str| {
            for n in names.iter_mut().filter(|n| !n.starts_with('(')) {
                *n = column(of, n);
            }
        };
        all(&mut t.key, &own);
        for i in &mut t.indexes {
            all(&mut i.columns, &own);
        }
        for k in &mut t.foreign_keys {
            all(&mut k.columns, &own);
            if k.to_schema.is_empty() {
                let there = k.to.clone();
                all(&mut k.to_columns, &there);
                k.to = table(&there);
            }
        }
        let there = to.iter().find(|x| x.name == t.name || Some(&x.name) == t.was.as_ref());
        for c in &mut t.columns {
            c.name = column(&own, &c.name);
            let old = there.and_then(|t| {
                let by = |n: &String| t.columns.iter().find(|o| o.name == *n);
                by(&c.name).or_else(|| c.was.as_ref().and_then(by))
            });
            if let Some(o) = old
                && plainly(kind, &o.type_name) == plainly(kind, &c.type_name)
            {
                c.type_name.clone_from(&o.type_name);
            }
        }
        // MySQL makes an index for each relation itself, and refuses at once
        // or in the end alike.
        if let Some(there) = there.filter(|_| matches!(kind, Kind::Mysql | Kind::Mariadb)) {
            let refuses = |a: &str| matches!(a, "" | "no action" | "restrict");
            for k in &mut t.foreign_keys {
                let old = there.foreign_keys.iter().find(|o| {
                    (&o.columns, &o.to_schema, &o.to, &o.to_columns)
                        == (&k.columns, &k.to_schema, &k.to, &k.to_columns)
                });
                if let Some(o) = old {
                    for (a, b) in [(&mut k.on_delete, &o.on_delete), (&mut k.on_update, &o.on_update)] {
                        if refuses(a) && refuses(b) {
                            a.clone_from(b);
                        }
                    }
                }
            }
            // One it made itself it gives up silently once another serves.
            let all = t.indexes.clone();
            t.indexes.retain(|i| {
                i.unique
                    || there.indexes.iter().any(|o| o.name == i.name)
                    || !t.foreign_keys.iter().any(|k| k.columns == i.columns)
                    || !all.iter().any(|o| o.name != i.name && o.columns.starts_with(&i.columns))
            });
            for i in there.indexes.iter().filter(|i| !i.unique) {
                let serves = t.foreign_keys.iter().any(|k| k.columns == i.columns);
                if serves && !t.indexes.iter().any(|o| o.columns == i.columns || o.name == i.name) {
                    t.indexes.push(i.clone());
                }
            }
        }
    }
    plan
}

/// PostgreSQL takes a table's indexes with it to another schema: one whose
/// name is taken there is given another before.
fn make_room(
    kind: Kind,
    syntax: &Syntax,
    t: &mut TableDesign,
    goes_to: &str,
    to: &[TableDesign],
) -> Vec<String> {
    let ((from, old), (schema, new)) = (parted(&t.name), parted(goes_to));
    if !matches!(kind, Kind::Postgres | Kind::Nucleus) || from == schema {
        return Vec::new();
    }
    let mut taken: HashSet<String> = to
        .iter()
        .filter(|o| parted(&o.name).0 == schema)
        .flat_map(|o| o.indexes.iter().map(|i| i.name.clone()).chain([o.key_name.clone()]))
        .collect();
    let mut out = Vec::new();
    let (from, old) = (from.to_string(), old.to_string());
    let own: HashSet<String> = t.indexes.iter().map(|i| i.name.clone()).chain([t.key_name.clone()]).collect();
    for name in t.indexes.iter_mut().map(|i| &mut i.name).chain([&mut t.key_name]) {
        if name.is_empty() || !taken.contains(name) {
            continue;
        }
        let base = match name.strip_prefix(&old) {
            Some(rest) => format!("{new}{rest}"),
            None => format!("{new}_{name}"),
        };
        let mut free = base.clone();
        for i in 2.. {
            if !taken.contains(&free) && !own.contains(&free) {
                break;
            }
            free = format!("{base}_{i}");
        }
        taken.insert(free.clone());
        let was = if from.is_empty() { name.clone() } else { format!("{from}{JOINT}{name}") };
        out.push(format!("ALTER INDEX {} RENAME TO {}", syntax.name(&was), syntax.name(&free)));
        *name = free;
    }
    for i in &mut t.indexes {
        i.was = Some(i.name.clone());
    }
    out
}

/// What makes `to` as it was planned. Unlike two schemas, a plan knows what
/// its tables and columns were called when it took them from the database: a
/// new name is a new name, not a table lost and another made.
pub fn planned(
    kind: Kind,
    syntax: &Syntax,
    plan: &[TableDesign],
    to: &[TableDesign],
    only: Option<&[String]>,
) -> Result<Comparison, String> {
    let plan = settled(kind, syntax, plan, to);
    for (i, t) in plan.iter().enumerate() {
        if plan[..i].iter().any(|o| o.name == t.name) {
            return Err(format!("two tables are called {}", t.name));
        }
    }
    let mut now = to.to_vec();
    let mut out = Script::default();
    let mut said: Vec<(String, Vec<String>, Script)> = Vec::new();
    for t in &plan {
        let free = |n: &str| !to.iter().any(|o| o.name == n);
        let was = t
            .was
            .as_ref()
            .filter(|w| **w != t.name && !free(w) && free(&t.name) && !plan.iter().any(|p| p.name == **w));
        let Some(at) = to.iter().position(|o| o.name == *was.unwrap_or(&t.name)) else { continue };
        let mut old = to[at].clone();
        let aside = make_room(kind, syntax, &mut old, &t.name, to);
        let old = &old;
        let mut names: Vec<(String, String)> = Vec::new();
        for c in &t.columns {
            let has = |n: &String| old.columns.iter().any(|o| o.name == *n);
            if let Some(w) = c.was.as_ref().filter(|w| **w != c.name)
                && has(w)
                && !has(&c.name)
                && !t.columns.iter().any(|o| o.name == *w)
                && !names.iter().any(|(o, _)| o == w)
            {
                names.push((w.clone(), c.name.clone()));
            }
        }
        if was.is_none() && names.is_empty() {
            continue;
        }
        let called = |list: &mut Vec<String>| {
            for n in list {
                if let Some((_, new)) = names.iter().find(|(o, _)| o == n) {
                    n.clone_from(new);
                }
            }
        };
        let mut new = old.clone();
        new.name.clone_from(&t.name);
        for c in &mut new.columns {
            if let Some((_, n)) = names.iter().find(|(o, _)| *o == c.name) {
                c.name.clone_from(n);
            }
        }
        called(&mut new.key);
        for i in &mut new.indexes {
            called(&mut i.columns);
        }
        for k in &mut new.foreign_keys {
            called(&mut k.columns);
            if k.to_schema.is_empty() && k.to == old.name {
                k.to.clone_from(&t.name);
                called(&mut k.to_columns);
            }
        }
        let mut what = Vec::new();
        if let Some(w) = was {
            what.push(format!("it was called {w}"));
        }
        what.extend(names.iter().map(|(o, n)| format!("{n} was called {o}")));
        let mut script = Script::default();

        // One that others refer to by its new name has it by then.
        let needed = |o: &[String]| {
            o.contains(&t.name)
                || plan.iter().any(|p| o.contains(&p.name) && p.foreign_keys.iter().any(|k| k.to == t.name))
        };
        if only.is_none_or(needed) {
            script = design::script(kind, syntax, to, Some(old), Some(&new))
                .map_err(|e| format!("{}: {e}", old.name))?;
            script.statements.splice(0..0, aside);
        }
        said.push((t.name.clone(), what, script));
        // From here on it is as if it had been called so.
        new.was = Some(new.name.clone());
        for c in &mut new.columns {
            c.was = Some(c.name.clone());
        }
        for (i, o) in now.iter_mut().enumerate() {
            for k in o.foreign_keys.iter_mut().filter(|k| k.to_schema.is_empty() && k.to == old.name) {
                k.to.clone_from(&t.name);
                called(&mut k.to_columns);
            }
            if i == at {
                let relations = std::mem::take(&mut o.foreign_keys);
                *o = new.clone();
                // Others' new names in them stay.
                for (k, had) in o.foreign_keys.iter_mut().zip(relations) {
                    if k.to != t.name {
                        (k.to, k.to_columns) = (had.to, had.to_columns);
                    }
                }
            }
        }
    }
    let mut c = compare(kind, syntax, &plan, &now, only)?;
    for (name, what, script) in said {
        if let Some(d) = c.tables.iter_mut().find(|d| d.name == name) {
            d.state = "changed";
            d.what.splice(0..0, what);
            if !d.problem.is_empty() {
                continue;
            }
        }
        out.statements.extend(script.statements);
        out.warnings.extend(script.warnings);
    }
    out.statements.append(&mut c.script.statements);
    out.warnings.append(&mut c.script.warnings);
    c.script = out;
    Ok(c)
}
