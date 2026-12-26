// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! What the user knows of a database: what its tables and columns mean, and
//! which of them are about people. Agents are told the first, and do not get
//! to see the second. It keeps them from being shown by accident, not from
//! someone who sets out to get at them: against those the database's own
//! rights help.

use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasher, RandomState};
use std::ops::Range;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::driver::{Catalog, Table};
use crate::sql::{Kind, Syntax, Token, tokens_in};

/// What is noted of a table, or of a column of it.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(default)]
pub struct Note {
    pub schema: String,
    pub table: String,
    /// Empty: of the table itself.
    pub column: String,
    pub text: String,
    /// Whether it is about people; `None`: as its name says.
    pub private: Option<bool>,
}

/// One database, however it is reached and by whom: no user in it, and no
/// password.
pub fn place(target: &Value) -> String {
    let t = |k: &str| target[k].as_str().unwrap_or("").to_string();
    match target["driver"].as_str() {
        Some("jdbc") => {
            let url = t("url");
            let end = url.find(['?', ';']).unwrap_or(url.len());
            // user:password@ of some.
            match (url[..end].find("//"), url[..end].rfind('@')) {
                (Some(a), Some(b)) if a + 2 < b => format!("{}{}", &url[..a + 2], &url[b + 1..end]),
                _ => url[..end].into(),
            }
        }
        Some("local") => format!("file:{}", t("path")),
        _ => {
            let port = target["port"].as_u64().unwrap_or(0);
            format!("nucleus://{}:{port}", t("host").to_lowercase())
        }
    }
}

/// `firstName`, `first_name`, `FIRST NAME`: first, name.
fn parts(name: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    let mut low = false;
    for c in name.chars() {
        if !c.is_alphanumeric() {
            out.push(String::new());
        } else {
            if c.is_uppercase() && low {
                out.push(String::new());
            }
            out.last_mut().unwrap().extend(c.to_lowercase());
        }
        low = c.is_lowercase() || c.is_numeric();
    }
    out.retain(|p| !p.is_empty());
    out
}

/// Words that are about a person wherever they stand.
const PRIVATE: &[&str] = &[
    "email",
    "mail",
    "phone",
    "telephone",
    "mobile",
    "cellphone",
    "fax",
    "surname",
    "lastname",
    "firstname",
    "fullname",
    "username",
    "login",
    "birthday",
    "birthdate",
    "dob",
    "born",
    "ssn",
    "passport",
    "iban",
    "password",
    "passwd",
    "pwd",
    "secret",
    "token",
    "salary",
    "wage",
    "address",
    "street",
    "zip",
    "zipcode",
    "postcode",
    "ip",
    "gender",
    "religion",
    "diagnosis",
    // and in Hungarian, German, Spanish, French and Italian
    "telefon",
    "telefonszam",
    "mobil",
    "vezeteknev",
    "keresztnev",
    "szuletes",
    "lakcim",
    "cim",
    "utca",
    "iranyitoszam",
    "taj",
    "adoszam",
    "adoazonosito",
    "jelszo",
    "fizetes",
    "vorname",
    "nachname",
    "geburtsdatum",
    "strasse",
    "gehalt",
    "correo",
    "telefono",
    "apellido",
    "apellidos",
    "nacimiento",
    "direccion",
    "prenom",
    "naissance",
    "adresse",
    "cognome",
    "nascita",
    "indirizzo",
];
/// Those that are only together with another.
const PAIRS: &[(&str, &str)] = &[
    ("first", "name"),
    ("last", "name"),
    ("full", "name"),
    ("middle", "name"),
    ("given", "name"),
    ("family", "name"),
    ("maiden", "name"),
    ("user", "name"),
    ("birth", "date"),
    ("date", "birth"),
    ("tax", "id"),
    ("tax", "number"),
    ("card", "number"),
    ("account", "number"),
    ("national", "id"),
    ("szuletesi", "datum"),
    ("szemelyi", "szam"),
];
/// Tables of people: a name in them is a person's.
const PEOPLE: &[&str] = &[
    "customer",
    "client",
    "user",
    "person",
    "people",
    "employee",
    "member",
    "contact",
    "patient",
    "student",
    "teacher",
    "author",
    "subscriber",
    "guest",
    "driver",
    "lead",
    "staff",
    "vevo",
    "vevok",
    "ugyfel",
    "ugyfelek",
    "felhasznalo",
    "felhasznalok",
    "szemely",
    "szemelyek",
    "dolgozo",
    "dolgozok",
    "beteg",
    "betegek",
    "tanulo",
    "tanulok",
    "kunde",
    "kunden",
    "mitarbeiter",
    "cliente",
    "clientes",
    "clienti",
    "utilisateur",
    "utilisateurs",
];

/// Whether a column's name says that it is about a person.
pub fn looks_private(table: &str, column: &str) -> bool {
    let p = parts(column);
    let has = |w: &str| p.iter().any(|x| x == w);
    // Whether it was sent, how many there are: not the thing itself.
    if ["is", "has", "count", "verified", "sent", "enabled", "id"].iter().any(|w| has(w))
        && !has("tax")
        && !has("national")
    {
        return false;
    }
    if PRIVATE.iter().any(|w| has(w)) || PAIRS.iter().any(|(a, b)| has(a) && has(b)) {
        return true;
    }
    let people = parts(table)
        .iter()
        .any(|t| PEOPLE.contains(&t.as_str()) || t.strip_suffix('s').is_some_and(|t| PEOPLE.contains(&t)));
    people && matches!(p.as_slice(), [n] if ["name", "nev", "nombre", "nom", "nome"].contains(&n.as_str()))
}

fn is(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

/// What the user said of it, or else what its name says.
pub fn is_private(notes: &[Note], catalog: &Catalog, t: &Table, column: &str) -> bool {
    said(notes, catalog, t, column).unwrap_or_else(|| looks_private(&t.name, column))
}

fn of_table(n: &Note, catalog: &Catalog, t: &Table) -> bool {
    let own = if t.schema.is_empty() { &catalog.schema } else { &t.schema };
    is(&n.table, &t.name) && (n.schema.is_empty() || is(&n.schema, own))
}

fn said(notes: &[Note], catalog: &Catalog, t: &Table, column: &str) -> Option<bool> {
    notes.iter().find(|n| of_table(n, catalog, t) && is(&n.column, column)).and_then(|n| n.private)
}

/// What was written about it.
pub fn text<'a>(notes: &'a [Note], catalog: &Catalog, t: &Table, column: &str) -> Option<&'a str> {
    let n = notes.iter().find(|n| of_table(n, catalog, t) && is(&n.column, column))?;
    Some(n.text.trim()).filter(|t| !t.is_empty())
}

/// The tables, for someone who is to write queries: their columns, types and
/// keys, and what is noted of them; never a row. Those that `near` names come
/// first; what does not fit in `most` bytes is only named, or counted.
pub fn told(notes: &[Note], catalog: &Catalog, near: &str, most: usize) -> String {
    let near: HashSet<String> =
        near.split(|c: char| !c.is_alphanumeric() && c != '_').map(str::to_lowercase).collect();
    let own = |t: &Table| t.schema.is_empty() || is(&t.schema, &catalog.schema);
    let mut all: Vec<&Table> = catalog.tables.iter().collect();
    all.sort_by_key(|t| (!near.contains(&t.name.to_lowercase()), !own(t)));
    let (mut out, mut names, mut left) = (String::new(), vec![], 0);
    for t in all {
        let name = if own(t) { t.name.clone() } else { format!("{}.{}", t.schema, t.name) };
        let note = |c: &str| text(notes, catalog, t, c).map(|n| format!(" -- {n}")).unwrap_or_default();
        let mut one = format!("{name}{}\n", note(""));
        for x in &t.columns {
            let key = if x.primary_key { " primary key" } else { "" };
            let null = if x.nullable || x.primary_key { "" } else { " not null" };
            // A colon, or a model reads a column `ordered` of type `date`
            // as one called ordered_date.
            one += &format!("  {}: {}{key}{null}{}\n", x.name, x.type_name, note(&x.name));
        }
        for f in catalog.foreign_keys.iter().filter(|f| f.of(t)) {
            let (from, to) = (f.columns.join(", "), f.referenced_columns.join(", "));
            one += &format!("  ({from}) refers to {} ({to})\n", f.references);
        }
        if out.len() + one.len() <= most {
            out += &one;
        } else if names.len() < 500 {
            names.push(name);
        } else {
            left += 1;
        }
    }
    if !names.is_empty() {
        out += &format!("There are also, by name only: {}", names.join(", "));
        if left > 0 {
            out += &format!(" and {left} more");
        }
        out.push('\n');
    }
    out
}

/// What of a statement's answer is hidden.
#[derive(Debug, Default)]
pub struct Veil {
    /// Something private can be in the answer: only what is known not to be
    /// is shown.
    near: bool,
    private: HashSet<String>,
    public: HashSet<String>,
    /// Numbers may be private ones.
    numbers: bool,
}

impl Veil {
    pub fn new(sql: &str, syntax: &Syntax, catalog: &Catalog, notes: &[Note]) -> Self {
        let all: Vec<Token> =
            tokens_in(sql, syntax).into_iter().filter(|t| t.kind != Kind::Comment).collect();
        // A name without its quotes, in small letters; empty for anything else.
        let names: Vec<String> = all
            .iter()
            .map(|t| {
                let s = &sql[t.span.clone()];
                match t.kind {
                    Kind::Text | Kind::Number | Kind::Parameter => String::new(),
                    _ => s.trim_matches(['"', '`', '[', ']']).to_lowercase(),
                }
            })
            .collect();
        let mark = |i: usize| all.get(i).map_or("", |t| &sql[t.span.clone()]);
        let mentioned: HashSet<&str> = names.iter().map(String::as_str).collect();
        let mut v = Self::default();
        let mut whole = false;
        let mut kinds = HashMap::new();
        for t in &catalog.tables {
            let table = t.name.to_lowercase();
            if !mentioned.contains(table.as_str()) {
                continue;
            }
            let mut some = false;
            for c in &t.columns {
                let name = c.name.to_lowercase();
                if is_private(notes, catalog, t, &c.name) {
                    some = true;
                    kinds.insert(name.clone(), number(&c.type_name));
                    v.private.insert(name);
                } else {
                    v.public.insert(name);
                }
            }
            whole |= some && is_whole(&names, &table, mark);
        }
        // Of a table that is not known, as one of another schema.
        for (n, t) in names.iter().zip(&all) {
            let known = v.public.contains(n) || catalog.tables.iter().any(|t| is(&t.name, n));
            if matches!(t.kind, Kind::Word | Kind::Quoted) && !known && looks_private("", n) {
                kinds.entry(n.clone()).or_insert(true);
                v.private.insert(n.clone());
            }
        }
        // What is private in one of the tables is not public in another.
        v.public.retain(|c| !v.private.contains(c));
        let star = (0..all.len()).any(|i| {
            mark(i) == "*"
                && (i == 0
                    || [",", ".", "*"].contains(&mark(i - 1))
                    || ["select", "distinct", "all"].contains(&&*names[i - 1]))
        }) || names.first().is_some_and(|n| n == "table");
        let named: Vec<_> = v.private.iter().filter(|p| mentioned.contains(p.as_str())).collect();
        v.numbers = whole || named.iter().any(|n| kinds[*n]);
        v.near = !v.private.is_empty() && (star || whole || !named.is_empty());
        if v.near {
            // One that is given to something else is not what it says.
            let given: HashSet<String> = (0..names.len())
                .filter(|&i| i > 0 && v.public.contains(&names[i]))
                .filter(|&i| {
                    let before = mark(i - 1);
                    names[i - 1] == "as"
                        || before == ")"
                        || is_name(before) && !BEFORE.contains(&&*names[i - 1])
                })
                .map(|i| names[i].clone())
                .collect();
            v.public.retain(|c| (star || mentioned.contains(c.as_str())) && !given.contains(c));
        }
        v
    }

    /// Whether a column of the answer is not to be seen.
    pub fn hides(&self, column: &str, numeric: bool) -> bool {
        let name = column.to_lowercase();
        if self.private.contains(&name) {
            return true;
        }
        if !self.near {
            // From a function, or a table that is not known.
            return !self.public.contains(&name) && looks_private("", column);
        }
        !(self.public.contains(&name) || numeric && !self.numbers)
    }
}

fn is_name(s: &str) -> bool {
    s.starts_with(|c: char| c.is_alphanumeric() || "_\"`[".contains(c))
}

/// Words a column may follow; after any other name it is what that is called.
const BEFORE: &[&str] = &[
    "select", "distinct", "all", "by", "where", "and", "or", "on", "then", "else", "case", "when", "between",
    "like", "ilike", "in", "not", "having", "set", "is", "from", "any",
];
/// Words after a table that are not what it is called.
const AFTER: &[&str] = &[
    "where",
    "join",
    "on",
    "group",
    "order",
    "limit",
    "left",
    "right",
    "inner",
    "outer",
    "cross",
    "full",
    "natural",
    "using",
    "having",
    "union",
    "intersect",
    "except",
    "minus",
    "set",
    "values",
    "select",
    "fetch",
    "offset",
    "window",
    "for",
    "returning",
    "tablesample",
    "default",
    "partition",
    "with",
];

/// Whether a table, or what it is called here, stands for a whole row.
fn is_whole<'a>(names: &[String], table: &str, mark: impl Fn(usize) -> &'a str) -> bool {
    let mut called = vec![table.to_string()];
    let mut places = HashSet::new();
    for i in 0..names.len() {
        if names[i] != table || i == 0 {
            continue;
        }
        let before = names[i - 1].as_str();
        // After FROM, a comma of its list, or the schema.
        if ["from", "join", "update", "into", "only", "table", "using"].contains(&before)
            || [",", "."].contains(&mark(i - 1))
        {
            places.insert(i);
            let mut a = i + 1;
            if names.get(a).is_some_and(|n| n == "as") {
                a += 1;
            }
            if let Some(n) = names.get(a)
                && is_name(mark(a))
                && !AFTER.contains(&n.as_str())
            {
                called.push(n.clone());
                places.insert(a);
            }
        }
    }
    (0..names.len()).any(|i| {
        called.contains(&names[i])
            && !places.contains(&i)
            && mark(i + 1) != "."
            && !(i > 0 && mark(i - 1) == ".")
    }) || names.iter().enumerate().any(|(i, n)| {
        // `SELECT a, customers FROM customers`: the comma's is no list of tables.
        n == table && places.contains(&i) && mark(i - 1) == "," && !names[..i].iter().any(|x| x == "from")
    })
}

fn number(type_name: &str) -> bool {
    let t = type_name.to_lowercase();
    ["int", "num", "dec", "float", "double", "real", "money", "serial"].iter().any(|w| t.contains(w))
}

/// Hides values so that equal ones stay equal: they can be counted and
/// joined, not read.
#[derive(Default)]
pub struct Cloak(RandomState);

impl Cloak {
    pub fn cell(&self, v: &str) -> String {
        format!("‹hidden {:06x}›", self.0.hash_one(v) & 0xff_ffff)
    }

    /// E-mail addresses and telephone numbers in a text, wherever they are.
    pub fn scrub(&self, text: &str) -> String {
        let mut out = String::new();
        let mut at = 0;
        for r in contacts(text) {
            out += &text[at..r.start];
            out += &self.cell(&text[r.clone()]);
            at = r.end;
        }
        out + &text[at..]
    }
}

fn contacts(text: &str) -> Vec<Range<usize>> {
    let b = text.as_bytes();
    let mut out: Vec<Range<usize>> = Vec::new();
    let mail = |c: u8| c.is_ascii_alphanumeric() || b"._%+-".contains(&c) || c >= 0x80;
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'@' {
            let floor = out.last().map_or(0, |r| r.end);
            let mut from = i;
            while from > floor && mail(b[from - 1]) {
                from -= 1;
            }
            let mut to = i + 1;
            while to < b.len() && (b[to].is_ascii_alphanumeric() || b"-.".contains(&b[to]) || b[to] >= 0x80) {
                to += 1;
            }
            while to > i + 1 && b"-.".contains(&b[to - 1]) {
                to -= 1;
            }
            if from < i && b[i + 1..to].contains(&b'.') {
                out.push(from..to);
                i = to;
                continue;
            }
        }
        // +36 30 123-4567, 06 (30) 123 4567
        let begins = b[i] == b'+'
            || b[i..].starts_with(b"06")
                && (i == 0 || !b[i - 1].is_ascii_alphanumeric() && !b".:-".contains(&b[i - 1]));
        if begins {
            let (mut to, mut digits, mut end) = (i + usize::from(b[i] == b'+'), 0, i);
            while to < b.len() && (b[to].is_ascii_digit() || b" -()/".contains(&b[to])) {
                if b[to].is_ascii_digit() {
                    digits += 1;
                    end = to + 1;
                }
                to += 1;
            }
            if (9..=15).contains(&digits) && !b.get(end).is_some_and(|c| c.is_ascii_alphanumeric()) {
                out.push(i..end);
                i = end;
                continue;
            }
        }
        i += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::driver::TableColumn;

    fn catalog() -> Catalog {
        let table = |name: &str, columns: &[(&str, &str)]| Table {
            name: name.into(),
            kind: Default::default(),
            columns: columns
                .iter()
                .map(|(n, t)| TableColumn {
                    name: (*n).into(),
                    type_name: (*t).into(),
                    ..TableColumn::default()
                })
                .collect(),
            ..Table::default()
        };
        Catalog {
            tables: vec![
                table(
                    "customers",
                    &[
                        ("id", "integer"),
                        ("name", "text"),
                        ("email", "text"),
                        ("city", "text"),
                        ("joined", "date"),
                    ],
                ),
                table(
                    "orders",
                    &[
                        ("id", "integer"),
                        ("customer_id", "integer"),
                        ("status", "text"),
                        ("total", "numeric"),
                    ],
                ),
                table("products", &[("id", "integer"), ("name", "text"), ("price", "numeric")]),
                table("staff", &[("id", "integer"), ("salary", "numeric"), ("team", "text")]),
            ],
            ..Catalog::default()
        }
    }

    #[test]
    fn names_that_say_so() {
        for (t, c) in [
            ("x", "email"),
            ("x", "e_mail"),
            ("x", "EmailAddress"),
            ("x", "firstName"),
            ("x", "last_name"),
            ("customers", "name"),
            ("Users", "NAME"),
            ("x", "home_phone"),
            ("x", "date_of_birth"),
            ("vevok", "nev"),
            ("x", "tax_id"),
            ("x", "adoszam"),
        ] {
            assert!(looks_private(t, c), "{t}.{c}");
        }
        for (t, c) in [
            ("products", "name"),
            ("customers", "city"),
            ("x", "email_sent"),
            ("x", "is_mobile"),
            ("x", "description"),
            ("x", "address_id"),
            ("orders", "status"),
            ("x", "shipped"),
            ("x", "recipient_count"),
        ] {
            assert!(!looks_private(t, c), "{t}.{c}");
        }
    }

    #[test]
    fn what_may_be_seen() {
        let all = catalog();
        let seen = |sql: &str, columns: &[(&str, bool)]| -> String {
            let v = Veil::new(sql, &Syntax::default(), &all, &[]);
            columns.iter().map(|(c, n)| if v.hides(c, *n) { 'x' } else { '.' }).collect()
        };
        let every: &[(&str, bool)] =
            &[("id", true), ("name", false), ("email", false), ("city", false), ("joined", false)];
        assert_eq!(seen("SELECT * FROM customers", every), ".xx..");
        assert_eq!(seen("SELECT c.* FROM customers AS c", every), ".xx..");
        assert_eq!(seen("SELECT * FROM products", &[("id", true), ("name", false)]), "..");
        assert_eq!(seen("SELECT p.name FROM products p", &[("name", false)]), ".");
        assert_eq!(
            seen("SELECT count(*), city FROM customers GROUP BY city", &[("count", true), ("city", false)]),
            ".."
        );
        // Nothing private is near: any name may be given.
        assert_eq!(
            seen("SELECT city AS place, max(joined) FROM customers", &[("place", false), ("max", false)]),
            ".."
        );
        // Under another name, or within something.
        assert_eq!(
            seen("SELECT email AS x, upper(name) FROM customers", &[("x", false), ("upper", false)]),
            "xx"
        );
        assert_eq!(seen("SELECT email AS city FROM customers", &[("city", false)]), "x");
        assert_eq!(seen("SELECT email city FROM customers", &[("city", false)]), "x");
        assert_eq!(seen("SELECT upper(email) city FROM customers", &[("city", false)]), "x");
        assert_eq!(seen("WITH a AS (SELECT email e FROM customers) SELECT e FROM a", &[("e", false)]), "x");
        assert_eq!(seen("SELECT c FROM customers c", &[("c", false)]), "x");
        assert_eq!(seen("SELECT to_json(customers) FROM customers", &[("to_json", false)]), "x");
        assert_eq!(seen("SELECT \"email\" AS y FROM customers", &[("y", false)]), "x");
        // Where it only chooses, the rest is seen.
        let sql = "SELECT city, count(*) FROM customers WHERE email LIKE '%.hu' GROUP BY city";
        assert_eq!(seen(sql, &[("city", false), ("count", true)]), "..");
        // A private number is not shown as a figure either.
        assert_eq!(seen("SELECT team, salary * 2 AS d FROM staff", &[("team", false), ("d", true)]), ".x");
        let sql = "SELECT o.status, o.total, c.name FROM orders o JOIN customers c ON c.id = o.customer_id";
        assert_eq!(seen(sql, &[("status", false), ("total", true), ("name", false)]), "..x");
        // Of a table that is not known.
        assert_eq!(seen("SELECT * FROM elsewhere", &[("email", false), ("a", false)]), "x.");
        assert_eq!(seen("SELECT email AS a FROM other.customers_2", &[("a", false)]), "x");
    }

    #[test]
    fn the_user_has_the_last_word() {
        let all = catalog();
        let note = |column: &str, private| Note {
            table: "customers".into(),
            column: column.into(),
            private: Some(private),
            ..Note::default()
        };
        let notes = [note("name", false), note("city", true)];
        let v = Veil::new("SELECT * FROM customers", &Syntax::default(), &all, &notes);
        let hidden: Vec<_> =
            ["id", "name", "email", "city"].into_iter().filter(|c| v.hides(c, false)).collect();
        assert_eq!(hidden, ["email", "city"]);
    }

    #[test]
    fn contacts_in_texts() {
        let c = Cloak::default();
        let s =
            c.scrub("write to anna.kiss+x@example.co.uk, or call +36 30 123-4567; order 2026-12-25 of 1200");
        assert!(!s.contains("anna") && !s.contains("example") && !s.contains("4567"), "{s}");
        assert!(s.starts_with("write to ‹hidden ") && s.ends_with("; order 2026-12-25 of 1200"), "{s}");
        for same in ["2026-06-12 10:06:15.123456", "a @ b", "@here", "x@y", "1 + 2", "06", "é@"] {
            assert_eq!(c.scrub(same), same);
        }
        assert_eq!(c.cell("a"), c.cell("a"));
        assert_ne!(c.cell("a"), c.cell("b"));
    }

    #[test]
    fn one_database_whoever_asks() {
        let p = |v: serde_json::Value| place(&v);
        let j = serde_json::json!({"driver": "jdbc", "url": "jdbc:postgresql://u:pw@h:5432/db?password=x"});
        assert_eq!(p(j), "jdbc:postgresql://h:5432/db");
        let j =
            serde_json::json!({"driver": "nucleus", "host": "Db.Example.com", "port": 20035, "user": "u"});
        assert_eq!(p(j), "nucleus://db.example.com:20035");
    }

    #[test]
    fn what_an_ai_is_told() {
        let mut c = catalog();
        let notes = [Note { table: "customers".into(), text: "who buys".into(), ..Note::default() }];
        let all = told(&notes, &c, "", 10_000);
        assert!(all.contains("customers -- who buys\n  id: integer"), "{all}");
        // What is asked about comes first, whatever the order they are in.
        c.tables.extend((0..700).map(|i| Table { name: format!("t{i}"), ..Table::default() }));
        let some = told(&notes, &c, "SELECT * FROM t650", 40);
        assert!(some.starts_with("t650\n"), "{some}");
        assert!(some.contains("by name only: ") && some.ends_with(" more\n"), "{some}");
    }
}
