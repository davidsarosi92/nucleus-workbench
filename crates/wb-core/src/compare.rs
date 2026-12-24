// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! Two schemas of the same kind of database side by side: what differs, and
//! the statements that make one like the other. Rows are not looked at.

use std::collections::HashSet;

use serde::Serialize;

use crate::design::{self, Index, Kind, Reference, Script, TableDesign};
use crate::sql::Syntax;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Difference {
    pub name: String,
    /// `new`, `gone`, `changed` or `same`, seen from the one to be changed.
    pub state: &'static str,
    /// In words.
    pub what: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Comparison {
    pub tables: Vec<Difference>,
    pub script: Script,
}

/// Without what is another in every schema: the schema's own name in it.
fn body(i: &Index) -> (&[String], bool, &str, bool, &str) {
    let own = if i.special { i.definition.split_once(" USING ").map_or(&*i.definition, |d| d.1) } else { "" };
    (&i.columns, i.unique, &i.method, i.constraint, own)
}

fn follows(a: &str) -> &str {
    if a.is_empty() { "no action" } else { a }
}

fn relation(k: &Reference) -> (&[String], &str, &str, &[String], &str, &str) {
    (&k.columns, &k.to_schema, &k.to, &k.to_columns, follows(&k.on_delete), follows(&k.on_update))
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
            Some(o) if body(o) == body(i) => *i = o.clone(),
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
        |a, b| a.expression == b.expression,
        |c, old| match old {
            Some(o) if o.expression == c.expression => *c = o.clone(),
            _ => c.was = None,
        },
    );
    matched(
        &mut t.foreign_keys,
        &b.foreign_keys,
        |k| &k.name,
        |a, b| relation(a) == relation(b),
        |k, old| match old {
            Some(o) if relation(o) == relation(k) => *k = o.clone(),
            _ => k.was = None,
        },
    );
    // Their order says nothing.
    t.indexes.sort_by_key(|i| {
        (b.indexes.iter().position(|o| o.name == i.name).unwrap_or(usize::MAX), i.name.clone())
    });
    t.checks.sort_by_key(|i| {
        (b.checks.iter().position(|o| o.name == i.name).unwrap_or(usize::MAX), i.name.clone())
    });
    t.foreign_keys.sort_by_key(|i| {
        (b.foreign_keys.iter().position(|o| o.name == i.name).unwrap_or(usize::MAX), i.name.clone())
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
        out.tables.push(Difference { name: name.clone(), state, what });
        if chosen && state != "same" {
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
