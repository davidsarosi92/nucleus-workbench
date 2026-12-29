// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! Rows made up for tables, to try things on: of the right types, by what a
//! column seems to hold, and by the table's own rules. What refers to a row
//! refers to one that is there. Nobody in them is real.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::Ordering::Relaxed;

use serde::{Deserialize, Serialize};

use crate::design::{self, Column, Kind, Reference, TableDesign};
use crate::driver::{Failure, Session};
use crate::edit;
use crate::migrate::type_for;
use crate::sort::Progress;
use crate::sql::Syntax;

/// How many rows a table gets.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Want {
    pub table: String,
    pub rows: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Seeded {
    /// Tables and the rows they got, in the order they were filled.
    pub tables: Vec<(String, usize)>,
    /// What came out otherwise than wanted.
    pub notes: Vec<String>,
}

/// Rows that are referred to, or that a new one must differ from: so many
/// are read at most.
const KNOWN: usize = 20_000;
const AT_ONCE: usize = 200;

/// Splitmix64: the same rows for the same seed, and no more is asked of it.
pub struct Chance(u64);

impl Chance {
    pub fn new(seed: u64) -> Self {
        Self(seed)
    }
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    /// From `a` to `b`, both among them.
    fn within(&mut self, a: i64, b: i64) -> i64 {
        if b <= a {
            return a;
        }
        let span = (b as i128 - a as i128 + 1) as u128;
        (a as i128 + (u128::from(self.next()) % span) as i128) as i64
    }
    fn one<'a, T: ?Sized>(&mut self, of: &[&'a T]) -> &'a T {
        of[self.next() as usize % of.len()]
    }
}

const FIRST: &[&str] = &[
    "Anna", "Bence", "Clara", "Dénes", "Emma", "Ferenc", "Greta", "Hugo", "Ilona", "Jakob", "Katalin", "Leo",
    "Marie", "Noah", "Olga", "Péter", "Rosa", "Simon", "Teréz", "Victor", "Wanda", "Zoltán",
];
const LAST: &[&str] = &[
    "Bakker",
    "Conti",
    "Dubois",
    "Eriksen",
    "Fischer",
    "García",
    "Horváth",
    "Ivanova",
    "Jensen",
    "Kovács",
    "Lindqvist",
    "Moreau",
    "Novák",
    "Okafor",
    "Papp",
    "Rossi",
    "Szűcs",
    "Tanaka",
    "Varga",
    "Weiß",
];
const CITIES: &[&str] = &[
    "Amsterdam",
    "Barcelona",
    "Budapest",
    "Dublin",
    "Firenze",
    "Győr",
    "Hamburg",
    "Kraków",
    "Lyon",
    "Pécs",
    "Porto",
    "Praha",
    "Szeged",
    "Wien",
];
const COUNTRIES: &[&str] = &[
    "Austria",
    "Czechia",
    "France",
    "Germany",
    "Hungary",
    "Ireland",
    "Italy",
    "Netherlands",
    "Poland",
    "Spain",
];
const STREETS: &[&str] =
    &["Station Road", "Mill Lane", "Church Street", "Park Avenue", "Kossuth utca", "Hauptstraße"];
const THINGS: &[&str] = &[
    "lamp", "chair", "notebook", "kettle", "backpack", "clock", "blanket", "mug", "shelf", "umbrella",
    "scarf",
];
const KINDS: &[&str] = &["blue", "wooden", "small", "large", "light", "folding", "red", "striped", "sturdy"];
const WORDS: &[&str] = &[
    "ordered", "again", "before", "noon", "please", "call", "first", "the", "left", "at", "door", "with",
    "a", "second", "box", "and", "paper", "after", "weekend", "as", "agreed", "last", "time",
];
const STATES: &[&str] = &["new", "open", "active", "done", "closed"];

/// What a column may hold, as far as its checks say it in simple words.
#[derive(Clone, Debug, Default, PartialEq)]
struct Bounds {
    among: Vec<String>,
    low: Option<f64>,
    high: Option<f64>,
    /// The bound itself is not allowed.
    above: bool,
    below: bool,
}

/// Reads `price > 0`, `n BETWEEN 1 AND 5`, `kind IN ('a', 'b')`, and
/// PostgreSQL's way to write the last; what it does not know it leaves, and
/// the database says if a row is against it.
fn bounds(checks: &[design::Check], column: &str) -> Bounds {
    let mut out = Bounds::default();
    for c in checks {
        let tokens = crate::sql::tokens(&c.expression);
        // A quote in a text is written as two: the texts on both sides of it
        // are one.
        let mut spans: Vec<std::ops::Range<usize>> = Vec::new();
        for t in &tokens {
            match spans.last_mut() {
                Some(l)
                    if l.end == t.span.start
                        && c.expression[l.clone()].starts_with('\'')
                        && c.expression[t.span.clone()].starts_with('\'') =>
                {
                    l.end = t.span.end;
                }
                _ => spans.push(t.span.clone()),
            }
        }
        let words: Vec<&str> = spans
            .into_iter()
            .map(|s| &c.expression[s])
            .filter(|w| !w.trim().is_empty() && !matches!(*w, "(" | ")"))
            .collect();
        let name = |w: &str| w.trim_matches(['"', '`', '[', ']']).eq_ignore_ascii_case(column);
        // SQL Server keeps `kind IN ('a', 'b')` as `[kind]='b' OR [kind]='a'`.
        let one_of: Option<Vec<String>> = words
            .split(|w| w.eq_ignore_ascii_case("or"))
            .map(|part| part.iter().copied().filter(|w| !matches!(*w, "[" | "]")).collect::<Vec<_>>())
            .map(|part| match &part[..] {
                [n, "=", t] | [n, "=", "N" | "n", t] if name(n) => {
                    Some(t.strip_prefix('\'')?.strip_suffix('\'')?.replace("''", "'"))
                }
                _ => None,
            })
            .collect();
        if let Some(texts) = one_of {
            out.among = texts;
            continue;
        }
        // Either may hold: neither can be counted on.
        if words.iter().any(|w| w.eq_ignore_ascii_case("or") || w.eq_ignore_ascii_case("not")) {
            continue;
        }
        let number = |at: usize| -> Option<f64> {
            let (sign, at) = if words.get(at) == Some(&"-") { (-1.0, at + 1) } else { (1.0, at) };
            words.get(at)?.trim_matches('\'').parse::<f64>().ok().map(|n| n * sign)
        };
        for i in 0..words.len() {
            if !name(words[i]) {
                continue;
            }
            // Between it and what is said of it: the end of its quotes, or a
            // cast, `kind::character varying`.
            let mut at = i + 1;
            let says = |w: &str| {
                matches!(w, ">" | "<" | "=" | ">=" | "<=")
                    || ["between", "in", "and"].iter().any(|k| w.eq_ignore_ascii_case(k))
            };
            while at < i + 9 && words.get(at).is_some_and(|w| !says(w)) {
                at += 1;
            }
            let (sign, next) = match (words.get(at), words.get(at + 1)) {
                (Some(&">"), Some(&"=")) => (">=", at + 2),
                (Some(&"<"), Some(&"=")) => ("<=", at + 2),
                (Some(w), _) => (*w, at + 1),
                _ => continue,
            };
            let texts = || -> Vec<String> {
                words[next..]
                    .iter()
                    .take_while(|w| !w.eq_ignore_ascii_case("and"))
                    .filter_map(|w| Some(w.strip_prefix('\'')?.strip_suffix('\'')?.replace("''", "'")))
                    .collect()
            };
            match &*sign.to_ascii_lowercase() {
                ">" | ">=" => (out.low, out.above) = (number(next), sign == ">"),
                "<" | "<=" => (out.high, out.below) = (number(next), sign == "<"),
                "between" => {
                    out.low = number(next);
                    let and = words[next..].iter().position(|w| w.eq_ignore_ascii_case("and"));
                    out.high = and.and_then(|a| number(next + a + 1));
                }
                "in" => out.among = texts(),
                "=" if words.get(next).is_some_and(|w| w.eq_ignore_ascii_case("any")) => out.among = texts(),
                _ => {}
            }
        }
    }
    out
}

/// The numbers in a type's parentheses.
fn sizes(type_name: &str) -> Vec<i64> {
    let Some((_, rest)) = type_name.split_once('(') else { return vec![] };
    rest.split(')').next().unwrap_or("").split(',').filter_map(|n| n.trim().parse().ok()).collect()
}

/// The values of MySQL's `enum('a','b')`.
fn listed(type_name: &str) -> Vec<String> {
    let low = type_name.trim_start().to_ascii_lowercase();
    if !low.starts_with("enum(") {
        return vec![];
    }
    type_name.split('\'').skip(1).step_by(2).map(Into::into).collect()
}

/// Days since 1970 as a date.
pub(crate) fn day(days: i64) -> String {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (d, m) = (doy - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
    format!("{:04}-{m:02}-{d:02}", yoe + era * 400 + i64::from(m <= 2))
}

/// Letters only, for an address.
fn plain(name: &str) -> String {
    let low = name.to_lowercase();
    let of = |c| match c {
        'á' => "a",
        'é' => "e",
        'í' => "i",
        'ó' | 'ö' | 'ő' => "o",
        'ú' | 'ü' | 'ű' => "u",
        'ß' => "ss",
        _ => "",
    };
    low.chars().fold(String::new(), |mut s, c| {
        if c.is_ascii_alphanumeric() {
            s.push(c)
        } else {
            s.push_str(of(c))
        }
        s
    })
}

/// How the values of a column are made.
struct Maker<'a> {
    column: &'a Column,
    ty: String,
    bounds: Bounds,
    /// It differs in every row by itself; the last number given.
    count: Option<i64>,
    today: i64,
}

impl Maker<'_> {
    /// One value, as text; row `n` of the new ones. None: NULL.
    fn value(&mut self, r: &mut Chance, n: usize, person: &(&str, &str)) -> Option<String> {
        let c = self.column;
        if c.nullable && self.count.is_none() && r.within(1, 12) == 1 {
            return None;
        }
        if !self.bounds.among.is_empty() {
            let all: Vec<&str> = self.bounds.among.iter().map(|s| &**s).collect();
            return Some(r.one(&all).to_string());
        }
        let name = c.name.to_lowercase();
        let is = |all: &[&str]| all.iter().any(|w| name.contains(w));
        let base = self.ty.split('(').next().unwrap_or("").to_string();
        Some(match &*base {
            "smallint" | "integer" | "bigint" | "numeric" | "real" | "double precision" => {
                let size = sizes(&self.ty);
                let whole = matches!(&*base, "smallint" | "integer" | "bigint")
                    || base == "numeric" && size.get(1).is_none_or(|s| *s <= 0) && !size.is_empty();
                if let Some(last) = &mut self.count {
                    *last += 1;
                    return Some(last.to_string());
                }
                let (mut low, mut high) = match () {
                    () if is(&["year"]) => (1990, 1970 + self.today / 365),
                    () if is(&["quantity", "count", "qty", "darab", "pieces"]) => (1, 20),
                    () if is(&["age"]) && !is(&["page", "image", "average"]) => (18, 90),
                    () if is(&["percent", "rate", "ratio"]) => (0, 100),
                    () if is(&["price", "amount", "total", "cost", "value", "ár"]) => (1, 500),
                    () => (0, 1000),
                };
                let top = match (&*base, size.first()) {
                    ("smallint", _) => 32_000,
                    ("numeric", Some(p)) => {
                        10i64.pow((p - size.get(1).unwrap_or(&0)).clamp(0, 15) as u32).saturating_sub(1)
                    }
                    _ => i64::from(i32::MAX),
                };
                let scale = if whole { 0 } else { size.get(1).copied().unwrap_or(2).clamp(0, 4) as u32 };
                let step = 10i64.pow(scale);
                let b = &self.bounds;
                if let Some(l) = b.low {
                    low = l as i64;
                    high = high.max(low.saturating_add(100));
                }
                if let Some(h) = b.high {
                    high = h as i64;
                    low = if b.low.is_some() { low } else { low.min(high) };
                }
                high = high.min(top);
                let least =
                    b.low.map_or(low * step, |l| (l * step as f64).ceil() as i64) + i64::from(b.above);
                let most =
                    b.high.map_or(high * step, |h| (h * step as f64).floor() as i64) - i64::from(b.below);
                let v = r.within(least, most.max(least));
                if scale == 0 {
                    v.to_string()
                } else {
                    let (sign, v) = (if v < 0 { "-" } else { "" }, v.unsigned_abs());
                    let step = step as u64;
                    format!("{sign}{}.{:0w$}", v / step, v % step, w = scale as usize)
                }
            }
            "boolean" => if r.within(0, 1) == 1 { "true" } else { "false" }.into(),
            "date" => {
                let back =
                    if is(&["birth", "born"]) { r.within(18 * 365, 80 * 365) } else { r.within(0, 700) };
                day(self.today - back)
            }
            "time" => format!("{:02}:{:02}:00", r.within(6, 21), r.within(0, 59)),
            "timestamp" | "timestamptz" => {
                let zone = if base == "timestamptz" { "+00" } else { "" };
                let at = (r.within(0, 23), r.within(0, 59), r.within(0, 59));
                let on = day(self.today - r.within(1, 700));
                format!("{on} {:02}:{:02}:{:02}{zone}", at.0, at.1, at.2)
            }
            "uuid" => {
                let (a, b) = (r.next(), r.next());
                let h = format!("{a:016x}{b:016x}");
                let v = ["8", "9", "a", "b"][(b & 3) as usize];
                format!("{}-{}-4{}-{v}{}-{}", &h[..8], &h[8..12], &h[13..16], &h[17..20], &h[20..])
            }
            "json" | "jsonb" => format!("{{\"n\": {}, \"tag\": \"{}\"}}", r.within(1, 99), r.one(KINDS)),
            "bytea" => format!("\\x{:016x}", r.next()),
            "interval" => format!("{} hours", r.within(1, 72)),
            _ => {
                let (first, last) = person;
                let v = match () {
                    () if is(&["email", "e_mail"]) => {
                        // Sets rows apart; example.com reaches nobody.
                        format!("{}.{}{}@example.com", plain(first), plain(last), n + 1)
                    }
                    () if is(&["phone", "mobile", "telefon"]) => {
                        // Kept for films: nobody has them.
                        format!("+1 {} 555 01{:02}", r.within(201, 989), r.within(0, 99))
                    }
                    () if is(&["first", "given", "keresztnev"]) => (*first).into(),
                    () if is(&["last_n", "lastn", "surname", "family", "vezeteknev"]) => (*last).into(),
                    () if is(&["city", "town", "varos", "város"]) => r.one(CITIES).into(),
                    () if is(&["country", "orszag", "ország"]) => {
                        let c = r.one(COUNTRIES);
                        if sizes(&c_type(&self.column.type_name)).first().is_some_and(|n| *n < 4) {
                            ["AT", "CZ", "DE", "ES", "FR", "HU", "IT", "PL"][r.next() as usize % 8].into()
                        } else {
                            c.into()
                        }
                    }
                    () if is(&["zip", "postal", "postcode"]) => r.within(1000, 9999).to_string(),
                    () if is(&["address", "street"]) => format!("{} {}", r.within(1, 120), r.one(STREETS)),
                    () if is(&["url", "website", "link"]) => {
                        format!("https://example.com/{}/{}", r.one(THINGS), n + 1)
                    }
                    () if is(&["status", "state"]) => r.one(STATES).into(),
                    () if is(&["currency"]) => r.one(&["EUR", "HUF", "USD"][..]).into(),
                    () if is(&["code", "sku", "number", "serial"]) => {
                        format!("{}{:05}", (b'A' + (r.next() % 26) as u8) as char, n + 1)
                    }
                    () if is(&["product", "item", "title"]) => format!("{} {}", r.one(KINDS), r.one(THINGS)),
                    () if is(&["name", "customer", "client", "author", "nev", "név"]) => {
                        format!("{first} {last}")
                    }
                    () => {
                        let many = r.within(3, 9);
                        (0..many).map(|_| r.one(WORDS)).collect::<Vec<_>>().join(" ")
                    }
                };
                self.short(v)
            }
        })
    }

    /// No longer than the column takes.
    fn short(&self, v: String) -> String {
        match sizes(&c_type(&self.column.type_name)).first() {
            Some(n) if *n > 0 && v.chars().count() > *n as usize => {
                v.chars().take(*n as usize).collect::<String>().trim_end().into()
            }
            _ => v,
        }
    }

    /// `v`, set apart by a number at its end.
    fn apart(&self, v: &str, n: usize) -> String {
        let end = format!(" {n}");
        let room = sizes(&c_type(&self.column.type_name)).first().map_or(usize::MAX, |n| *n as usize);
        let kept: String = v.chars().take(room.saturating_sub(end.len())).collect();
        self.short(format!("{kept}{end}").trim_start().into())
    }
}

/// `character varying(20 char)` with its size where it is looked for.
fn c_type(type_name: &str) -> String {
    type_name.to_lowercase().replace(" char)", ")").replace(" byte)", ")")
}

/// Those that are referred to come first; what goes round comes as it is.
fn ordered<'a>(wants: &'a [Want], all: &'a [TableDesign]) -> Vec<(&'a TableDesign, usize)> {
    let mut left: Vec<_> =
        wants.iter().filter_map(|w| Some((all.iter().find(|t| t.name == w.table)?, w.rows))).collect();
    let mut out = Vec::new();
    while !left.is_empty() {
        let waits = |t: &TableDesign| {
            t.foreign_keys
                .iter()
                .any(|f| f.to_schema.is_empty() && f.to != t.name && left.iter().any(|(o, _)| o.name == f.to))
        };
        let at = left.iter().position(|(t, _)| !waits(t)).unwrap_or(0);
        out.push(left.remove(at));
    }
    out
}

/// What is there of some columns: each row's values.
fn there(
    s: &mut dyn Session,
    syntax: &Syntax,
    schema: &str,
    table: &str,
    columns: &[String],
) -> Result<Vec<Vec<String>>, Failure> {
    let names: Vec<String> = columns.iter().map(|c| syntax.quoted(c)).collect();
    let table = if schema.is_empty() { syntax.quoted(table) } else { syntax.path(schema, table) };
    let list = names.join(", ");
    let some: Vec<String> = names.iter().map(|n| format!("{n} IS NOT NULL")).collect();
    design::some_texts(s, &format!("SELECT {list} FROM {table} WHERE {}", some.join(" AND ")), KNOWN)
}

/// The values of a type the user made, where the database tells them.
fn values_of(s: &mut dyn Session, kind: Kind, type_name: &str) -> Vec<String> {
    let plain = type_name.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '.' | '"'));
    if !matches!(kind, Kind::Postgres | Kind::Nucleus) || !plain {
        return vec![];
    }
    let sql = format!("SELECT unnest(enum_range(NULL::{type_name}))::text");
    design::some_texts(s, &sql, 500).map(|r| r.into_iter().flatten().collect()).unwrap_or_default()
}

/// The rows of one table, made one after the other.
struct Table<'a> {
    design: &'a TableDesign,
    makers: Vec<Maker<'a>>,
    /// What each reference may refer to.
    parents: Vec<(&'a Reference, Vec<Vec<String>>)>,
    /// What must differ: the places of the columns, and what there is.
    apart: Vec<(Vec<usize>, HashSet<Vec<String>>)>,
}

impl<'a> Table<'a> {
    fn new(
        s: &mut dyn Session,
        kind: Kind,
        design: &'a TableDesign,
        enums: &HashMap<String, Vec<String>>,
        today: i64,
    ) -> Result<Self, Failure> {
        let syntax = s.caps().syntax;
        let mut makers = Vec::new();
        for c in &design.columns {
            let low = c.type_name.to_lowercase();
            let refers = design.foreign_keys.iter().any(|f| f.columns.contains(&c.name));
            // The database gives these itself.
            let given = !c.generated.is_empty()
                || c.identity
                || c.default.to_lowercase().contains("nextval")
                || c.extra.to_lowercase().contains("auto_increment")
                || matches!(low.trim(), "timestamp" | "rowversion") && kind == Kind::Sqlserver;
            if given && !refers {
                continue;
            }
            let (ty, unknown) = type_for(&c.type_name, Kind::Nucleus);
            let mut checks = design.checks.clone();
            checks.push(design::Check { expression: c.check.clone(), ..design::Check::default() });
            let mut b = bounds(&checks, &c.name);
            if b.among.is_empty() {
                b.among = listed(&c.type_name);
            }
            if let Some(all) = enums.get(&c.type_name) {
                b.among.clone_from(all);
            }
            let odd = (unknown || ty.ends_with("[]")) && b.among.is_empty() && !low.starts_with("char");
            if odd && !refers {
                if c.nullable || !c.default.is_empty() {
                    continue;
                }
                return Err(Failure::new(format!(
                    "{}.{} is of type {}: no values of it can be made up",
                    design.name, c.name, c.type_name
                )));
            }
            makers.push(Maker { column: c, ty, bounds: b, count: None, today });
        }
        let at = |n: &String| makers.iter().position(|m| m.column.name == *n);
        let keys = std::iter::once(&design.key)
            .chain(design.indexes.iter().filter(|i| i.unique).map(|i| &i.columns))
            .filter(|k| !k.is_empty())
            .filter_map(|k| Some((k.clone(), k.iter().map(at).collect::<Option<Vec<_>>>()?)));
        let mut apart = Vec::new();
        for (names, places) in keys.collect::<Vec<_>>() {
            let have = there(s, &syntax, "", &design.name, &names)?;
            // Alone and a number: it counts on.
            if let [one] = places[..]
                && matches!(&*makers[one].ty, "integer" | "bigint" | "smallint" | "numeric")
                && !design.foreign_keys.iter().any(|f| f.columns.contains(&names[0]))
            {
                let top =
                    format!("SELECT max({}) FROM {}", syntax.quoted(&names[0]), syntax.quoted(&design.name));
                let top = design::some_texts(s, &top, 1)?;
                let last = top.first().and_then(|r| r[0].split('.').next()?.parse().ok()).unwrap_or(0);
                makers[one].count = Some(last.max(0));
                continue;
            }
            apart.push((places, have.into_iter().collect()));
        }
        let mut parents = Vec::new();
        for f in &design.foreign_keys {
            parents.push((f, there(s, &syntax, &f.to_schema, &f.to, &f.to_columns)?));
        }
        Ok(Self { design, makers, parents, apart })
    }

    fn places(&self, names: &[String]) -> Vec<Option<usize>> {
        names.iter().map(|n| self.makers.iter().position(|m| m.column.name == *n)).collect()
    }

    /// A row's values; none: no more that differ from the others.
    fn row(&mut self, r: &mut Chance, n: usize) -> Result<Option<Vec<Option<String>>>, String> {
        let person = (r.one(FIRST), r.one(LAST));
        let mut row: Vec<_> = self.makers.iter_mut().map(|m| m.value(r, n, &person)).collect();
        for tries in 0..60 {
            for i in 0..self.parents.len() {
                let (f, all) = &self.parents[i];
                let places = self.places(&f.columns);
                let free = places.iter().flatten().all(|p| self.makers[*p].column.nullable);
                // A table's own rows are not there yet for the first.
                if all.is_empty() && !free {
                    let own = f.to == self.design.name && f.to_schema.is_empty();
                    if !own {
                        return Err(format!("{} refers to {}, which is empty", self.design.name, f.to));
                    }
                    continue;
                }
                let none = all.is_empty() || free && r.within(1, 12) == 1;
                let one = if none { None } else { Some(&all[r.next() as usize % all.len()]) };
                for (k, p) in places.iter().enumerate() {
                    if let Some(p) = p {
                        row[*p] = one.map(|o| o[k].clone());
                    }
                }
            }
            let mut again = None;
            for (places, have) in &self.apart {
                let key: Option<Vec<String>> = places.iter().map(|p| row[*p].clone()).collect();
                if key.is_some_and(|k| have.contains(&k)) {
                    again = Some(places.clone());
                    break;
                }
            }
            let Some(places) = again else {
                for (places, have) in &mut self.apart {
                    if let Some(k) = places.iter().map(|p| row[*p].clone()).collect() {
                        have.insert(k);
                    }
                }
                return Ok(Some(row));
            };
            for p in places {
                let refers =
                    self.design.foreign_keys.iter().any(|f| f.columns.contains(&self.makers[p].column.name));
                if refers {
                    continue;
                }
                let m = &mut self.makers[p];
                row[p] = m.value(r, n, &person);
                let text = m.ty == "text" && m.bounds.among.is_empty();
                if text
                    && tries > 0
                    && let Some(v) = &row[p]
                {
                    row[p] = Some(m.apart(v, n + 1 + tries * 7919));
                }
            }
        }
        Ok(None)
    }
}

/// The days since 1970 now.
pub fn today() -> i64 {
    std::time::SystemTime::UNIX_EPOCH.elapsed().map_or(20_000, |d| (d.as_secs() / 86_400) as i64)
}

/// Fills the tables, those referred to first; all or nothing where the
/// database can.
pub fn fill(
    s: &mut dyn Session,
    kind: Kind,
    wants: &[Want],
    seed: u64,
    today: i64,
    p: &Progress,
) -> Result<Seeded, Failure> {
    let all = design::read(s, kind)?;
    let order = ordered(wants, &all);
    p.of.store(wants.iter().map(|w| w.rows as u64).sum(), Relaxed);
    // Asked before anything begins: what is refused ends a transaction.
    let mut enums = HashMap::new();
    for c in order.iter().flat_map(|(t, _)| &t.columns) {
        if type_for(&c.type_name, Kind::Nucleus).1 && !enums.contains_key(&c.type_name) {
            let v = values_of(s, kind, &c.type_name);
            if !v.is_empty() {
                enums.insert(c.type_name.clone(), v);
            }
        }
    }
    let begin = if kind == Kind::Sqlserver { "BEGIN TRANSACTION" } else { "BEGIN" };
    let together = !matches!(kind, Kind::Oracle);
    if together {
        design::texts(s, begin)?;
    }
    let done = (|| {
        let (mut out, mut r) = (Seeded::default(), Chance::new(seed));
        for (t, rows) in order {
            *p.note.lock().unwrap() = t.name.clone();
            let n = into(s, kind, t, rows, &enums, today, &mut r, p)?;
            if n < rows {
                out.notes.push(format!("{} got {n} rows of {rows}: there are no more that differ", t.name));
            }
            out.tables.push((t.name.clone(), n));
        }
        Ok(out)
    })();
    if together {
        match &done {
            Ok(_) => {
                design::texts(s, "COMMIT")?;
            }
            Err(_) => {
                let _ = design::texts(s, "ROLLBACK");
            }
        }
    }
    done
}

#[allow(clippy::too_many_arguments)]
fn into(
    s: &mut dyn Session,
    kind: Kind,
    t: &TableDesign,
    rows: usize,
    enums: &HashMap<String, Vec<String>>,
    today: i64,
    r: &mut Chance,
    p: &Progress,
) -> Result<usize, Failure> {
    let syntax = s.caps().syntax;
    let mut made = Table::new(s, kind, t, enums, today)?;
    // Rows of a table that refers to itself come in two turns, so that the
    // second has the first to refer to; of any other all in the first.
    let own = t.foreign_keys.iter().any(|f| f.to == t.name && f.to_schema.is_empty());
    let first = if own { rows.div_ceil(3) } else { rows };
    let names: Vec<String> = made.makers.iter().map(|m| syntax.quoted(&m.column.name)).collect();
    if names.is_empty() {
        return Err(Failure::new(format!("{} has no column to fill", t.name)));
    }
    let head = format!("INSERT INTO {} ({}) VALUES ", syntax.quoted(&t.name), names.join(", "));
    let mut n = 0;
    for turn in [0..first, first..rows] {
        if turn.start > 0 {
            for (f, all) in &mut made.parents {
                if f.to == t.name && f.to_schema.is_empty() {
                    *all = there(s, &syntax, "", &f.to, &f.to_columns)?;
                }
            }
        }
        let mut lines: Vec<String> = Vec::new();
        for i in turn.clone() {
            if let Some(row) = made.row(r, i).map_err(Failure::new)? {
                let cells: Result<Vec<String>, String> = made
                    .makers
                    .iter()
                    .zip(&row)
                    .map(|(m, v)| edit::literal(kind, &syntax, &m.column.type_name, v.as_deref()))
                    .collect();
                lines.push(format!("({})", cells.map_err(Failure::new)?.join(", ")));
            }
            let full = lines.len() >= if kind == Kind::Oracle { 1 } else { AT_ONCE };
            if !lines.is_empty() && (full || i + 1 == turn.end) {
                design::texts(s, &format!("{head}{}", lines.join(", ")))?;
                n += lines.len();
                p.step(lines.len()).map_err(|e| Failure::new(e.to_string()))?;
                lines.clear();
            }
        }
    }
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(e: &str) -> Vec<design::Check> {
        vec![design::Check { expression: e.into(), ..design::Check::default() }]
    }

    #[test]
    fn what_checks_say() {
        let b = bounds(&check("(price > (0)::numeric)"), "price");
        assert_eq!((b.low, b.above, b.high), (Some(0.0), true, None));
        let b = bounds(&check("n >= 1 AND n <= 5"), "n");
        assert_eq!((b.low, b.high, b.above, b.below), (Some(1.0), Some(5.0), false, false));
        let b = bounds(&check("`n` BETWEEN -3 AND 9"), "n");
        assert_eq!((b.low, b.high), (Some(-3.0), Some(9.0)));
        let b = bounds(&check("(kind = ANY (ARRAY['a'::text, 'it''s'::text]))"), "kind");
        assert_eq!(b.among, ["a", "it's"]);
        assert_eq!(bounds(&check("[kind] IN ('x', 'y') AND n > 1"), "kind").among, ["x", "y"]);
        let pg = "((kind)::text = ANY ((ARRAY['a'::character varying, 'b'::character varying])::text[]))";
        assert_eq!(bounds(&check(pg), "kind").among, ["a", "b"]);
        let ms = "([kind]='b' OR [kind]=N'it''s')";
        assert_eq!(bounds(&check(ms), "kind").among, ["b", "it's"]);
        assert_eq!(bounds(&check("kind = 'a' OR other = 'b'"), "kind"), Bounds::default());
        assert_eq!(bounds(&check("n > 1 OR m > 2"), "n"), Bounds::default());
        assert_eq!(bounds(&check("m > n AND n < 4"), "n").high, Some(4.0));
        assert_eq!(listed("enum('new','sent')"), ["new", "sent"]);
    }

    #[test]
    fn days() {
        assert_eq!(day(0), "1970-01-01");
        assert_eq!(day(19_782), "2024-02-29");
        assert_eq!(day(20_811), "2026-12-24");
        assert_eq!(plain("Szűcs Weiß"), "szucsweiss");
    }

    #[test]
    fn those_referred_to_first() {
        let t = |name: &str, to: &[&str]| TableDesign {
            name: name.into(),
            foreign_keys: to.iter().map(|t| Reference { to: (*t).into(), ..Reference::default() }).collect(),
            ..TableDesign::default()
        };
        let all = [
            t("lines", &["orders", "items"]),
            t("orders", &["people"]),
            t("items", &[]),
            t("people", &["people"]),
        ];
        let w: Vec<Want> = all.iter().map(|t| Want { table: t.name.clone(), rows: 1 }).collect();
        let names: Vec<&str> = ordered(&w, &all).iter().map(|(t, _)| &*t.name).collect();
        assert_eq!(names, ["items", "people", "orders", "lines"]);
        // Round and round: each comes once.
        let round = [t("a", &["b"]), t("b", &["a"])];
        let w: Vec<Want> = round.iter().map(|t| Want { table: t.name.clone(), rows: 1 }).collect();
        assert_eq!(ordered(&w, &round).len(), 2);
    }
}
