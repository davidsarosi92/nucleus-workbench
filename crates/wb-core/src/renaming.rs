// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! A table or a column renamed wherever it is spoken of: in views, functions
//! and triggers the database does not change by itself, and in the queries
//! kept. Only what surely means it is changed; the rest is pointed at.

use std::ops::Range;

use serde::{Deserialize, Serialize};

use crate::complete;
use crate::design::{self, Kind};
use crate::driver::{Catalog, Failure, Session, Table};
use crate::objects;
use crate::params::Query;
use crate::sort::Progress;
use crate::sql::{self, Kind as Word, Plain, Syntax, Token, tokens_in};
use crate::store::lock;

#[derive(Clone, Debug, Default, Deserialize)]
pub struct Ask {
    pub table: String,
    /// Empty: the table itself.
    #[serde(default)]
    pub column: String,
    pub to: String,
}

/// Something that speaks of it.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Place {
    /// `VIEW`, `FUNCTION`…, or `QUERY` for one that is kept here.
    pub word: String,
    pub name: String,
    /// Of a kept query.
    pub id: String,
    /// The database changes it with the table.
    pub follows: bool,
    pub before: String,
    pub after: String,
    /// Where it was changed, and where it may be meant but is left as it is.
    pub sure: usize,
    pub unsure: usize,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Found {
    /// The renaming itself.
    pub statements: Vec<String>,
    pub places: Vec<Place>,
    pub notes: Vec<String>,
}

struct Seen<'a> {
    text: &'a str,
    tokens: Vec<Token>,
    catalog: &'a Catalog,
    syntax: &'a Syntax,
    table: &'a Table,
    ask: &'a Ask,
    /// It is a trigger's text, and the trigger the table's.
    trigger: bool,
}

/// What a name in a text turned out to be.
enum Means {
    It,
    Perhaps,
    Other,
}

impl Seen<'_> {
    fn word(&self, i: usize) -> &str {
        self.tokens.get(i).map_or("", |t| &self.text[t.span.clone()])
    }

    fn upper(&self, i: usize) -> String {
        self.word(i).to_ascii_uppercase()
    }

    fn is_name(&self, i: usize) -> bool {
        self.tokens.get(i).is_some_and(|t| matches!(t.kind, Word::Word | Word::Quoted))
    }

    /// Whether the token is this name, as the database reads names.
    fn named(&self, i: usize, name: &str) -> bool {
        let Some(t) = self.tokens.get(i) else { return false };
        let s = &self.text[t.span.clone()];
        match t.kind {
            Word::Quoted => {
                let inner = &s[1..s.len().max(2) - 1];
                let close = self.syntax.quotes.chars().last().unwrap_or('"');
                let plain = inner.replace(&format!("{close}{close}"), &close.to_string());
                // Where names have no case, they have none in quotes either.
                plain == name || self.syntax.plain == Plain::Any && plain.eq_ignore_ascii_case(name)
            }
            Word::Word => {
                let folded = match self.syntax.plain {
                    Plain::Lower => s.to_lowercase(),
                    Plain::Upper => s.to_uppercase(),
                    _ => s.to_string(),
                };
                folded == name || self.syntax.plain == Plain::Any && s.eq_ignore_ascii_case(name)
            }
            _ => false,
        }
    }

    fn quoted(&self, i: usize, to: &str) -> String {
        if self.tokens[i].kind == Word::Quoted { self.syntax.quoted(to) } else { self.syntax.name(to) }
    }

    /// Whether what is before the dot is the table's schema.
    fn own_schema(&self, i: usize) -> bool {
        let own = if self.table.schema.is_empty() { &self.catalog.schema } else { &self.table.schema };
        // Where databases are schemas, there may be none to speak of.
        own.is_empty() || self.named(i, own)
    }

    fn as_table(&self, i: usize) -> Means {
        if i > 0 && self.word(i - 1) == "." {
            // `schema.table`, or a column of the same name.
            return match i > 1 && self.own_schema(i - 2) {
                false => Means::Other,
                true if self.catalog.schema.is_empty() => self.placed(i - 2),
                true => Means::It,
            };
        }
        self.placed(i)
    }

    /// By what stands before and after; `i`: where the whole name begins.
    fn placed(&self, i: usize) -> Means {
        let before = if i == 0 { String::new() } else { self.upper(i - 1) };
        let mut end = i;
        while self.word(end + 1) == "." && self.is_name(end + 2) {
            end += 2;
        }
        let words = [
            "FROM",
            "JOIN",
            "UPDATE",
            "INTO",
            "TABLE",
            "ONLY",
            "REFERENCES",
            "TRUNCATE",
            "SETOF",
            "ON",
            "USING",
            "LOCK",
        ];
        if self.word(end + 1) == "%" && self.upper(end + 2).ends_with("TYPE") {
            return Means::It;
        }
        // `ON t` is a trigger's, `ON t.a = u.a` a join's.
        if words.contains(&&*before) && !(matches!(&*before, "ON" | "USING") && self.word(i + 1) == ".") {
            return Means::It;
        }
        if before == "," && self.sources(0..self.tokens.len()).iter().any(|(t, _)| same(t, self.table)) {
            let mut k = i;
            // Back to the word that began the list.
            let mut deep = 0i32;
            while k > 0 {
                k -= 1;
                match &*self.upper(k) {
                    ")" => deep += 1,
                    "(" if deep == 0 => break,
                    "(" => deep -= 1,
                    "FROM" if deep == 0 => return Means::It,
                    "SELECT" | "WHERE" | "BY" | "SET" | "VALUES" if deep == 0 => break,
                    _ => {}
                }
            }
        }
        // `t.a`, where the table goes by its own name.
        if self.word(i + 1) == "." {
            let own = self.sources(self.statement(i));
            return match own.iter().find(|(_, alias)| self.named(i, &bare(alias))) {
                Some((t, _)) if same(t, self.table) => Means::It,
                Some(_) => Means::Other,
                None => Means::Perhaps,
            };
        }
        Means::Perhaps
    }

    /// The tokens between the semicolons around one.
    fn statement(&self, i: usize) -> Range<usize> {
        let from = (0..i).rev().find(|&k| self.word(k) == ";").map_or(0, |k| k + 1);
        let to = (i..self.tokens.len()).find(|&k| self.word(k) == ";").unwrap_or(self.tokens.len());
        from..to
    }

    fn sources(&self, of: Range<usize>) -> Vec<(&Table, String)> {
        if of.is_empty() {
            return Vec::new();
        }
        let part = &self.text[self.tokens[of.start].span.start..self.tokens[of.end - 1].span.end];
        let mut out = complete::sources(part, self.catalog, self.syntax);
        // SQL Server's names for the rows a trigger is about.
        for i in of.filter(|&i| self.trigger && i > 0) {
            if matches!(&*self.upper(i), "INSERTED" | "DELETED")
                && matches!(&*self.upper(i - 1), "FROM" | "JOIN" | ",")
            {
                let next = if self.upper(i + 1) == "AS" { i + 2 } else { i + 1 };
                let words =
                    ["", "ON", "WHERE", "JOIN", "INNER", "LEFT", "RIGHT", "FULL", "CROSS", "GROUP", "ORDER"];
                let alias = self.is_name(next) && !words.contains(&&*self.upper(next));
                out.push((self.table, self.word(if alias { next } else { i }).to_string()));
            }
        }
        out
    }

    /// The table an `INSERT` before `i` fills, if it is one of those known, and
    /// whether `i` is in the list of its columns.
    fn filled(&self, i: usize) -> Option<(Option<&Table>, bool)> {
        let from = self.statement(i).start;
        let into = (from + 1..i).rev().find(|&k| self.upper(k) == "INTO" && self.upper(k - 1) == "INSERT")?;
        let mut end = into + 1;
        while self.word(end + 1) == "." {
            end += 2;
        }
        let table = self.sources(into..end + 1).into_iter().next().map(|(t, _)| t);
        let listed = self.word(end + 1) == "(" && !(end + 1..i).any(|k| self.word(k) == ")");
        // `ON CONFLICT … SET` is of the table again.
        let again = (end..i).any(|k| self.upper(k) == "SET");
        (!again).then_some((table, listed))
    }

    fn as_column(&self, i: usize) -> Means {
        let has = |t: &Table| t.columns.iter().any(|c| c.name == self.ask.column);
        if i > 1 && self.word(i - 1) == "." {
            let q = i - 2;
            // `schema.table.column`
            if q > 1 && self.word(q - 1) == "." && self.named(q, &self.table.name) {
                return if self.own_schema(q - 2) { Means::It } else { Means::Other };
            }
            let around = self.sources(self.statement(i));
            if let Some((t, _)) = around.iter().find(|(_, a)| self.named(q, &bare(a))) {
                return if same(t, self.table) { Means::It } else { Means::Other };
            }
            if self.named(q, &self.table.name) {
                return Means::It;
            }
            // The row a trigger is about.
            if self.trigger && matches!(&*self.upper(q), "NEW" | "OLD" | "INSERTED" | "DELETED") {
                return Means::It;
            }
            return Means::Perhaps;
        }
        // A name given, a function called, a parameter or a variable.
        if i > 0 && self.upper(i - 1) == "AS" || self.word(i + 1) == "(" {
            return Means::Other;
        }
        let mut around = self.sources(self.statement(i));
        // What an INSERT puts its rows into has the columns listed after it,
        // and no part in the query they come from.
        match self.filled(i) {
            Some((Some(t), true)) if same(t, self.table) => return Means::It,
            Some((_, true)) => return Means::Other,
            Some((Some(t), false)) => {
                if let Some(k) = around.iter().position(|(a, _)| same(a, t)) {
                    around.remove(k);
                }
            }
            _ => {}
        }
        let ours = around.iter().filter(|(t, _)| same(t, self.table)).count();
        if ours == 0 {
            return if self.trigger { Means::Perhaps } else { Means::Other };
        }
        if around.iter().any(|(t, _)| !same(t, self.table) && has(t)) { Means::Perhaps } else { Means::It }
    }

    /// Whether a column stands alone in what a `SELECT` shows: then its name
    /// is the result's too, and has to stay.
    fn shown_alone(&self, i: usize) -> bool {
        let mut first = i;
        while first > 1 && self.word(first - 1) == "." {
            first -= 2;
        }
        let next = self.upper(i + 1);
        let ends = next.is_empty() || matches!(&*next, "," | "FROM" | "INTO" | ")" | ";" | "UNION" | "BULK");
        let before = if first == 0 { String::new() } else { self.upper(first - 1) };
        if !ends || !matches!(&*before, "SELECT" | "DISTINCT" | "ALL" | ",") {
            return false;
        }
        let mut deep = 0;
        for k in (0..first).rev() {
            match &*self.upper(k) {
                ")" => deep += 1,
                "(" if deep == 0 => return false,
                "(" => deep -= 1,
                "SELECT" if deep == 0 => return true,
                "FROM" | "WHERE" | "BY" | "SET" | "INTO" | "VALUES" | "HAVING" | ";" if deep == 0 => {
                    return false;
                }
                _ => {}
            }
        }
        false
    }
}

fn same(a: &Table, b: &Table) -> bool {
    a.name == b.name && a.schema == b.schema
}

fn bare(alias: &str) -> String {
    alias.trim_matches(['"', '`', '[', ']']).to_string()
}

/// `text` with the new name, how many times it was put there, and how many
/// more there are that may mean it.
pub fn renamed(
    text: &str,
    ask: &Ask,
    table: &Table,
    catalog: &Catalog,
    syntax: &Syntax,
    trigger: bool,
) -> (String, usize, usize) {
    let tokens = tokens_in(text, syntax).into_iter().filter(|t| t.kind != Word::Comment).collect();
    let seen = Seen { text, tokens, catalog, syntax, table, ask, trigger };
    let (mut out, mut at, mut sure, mut unsure) = (String::new(), 0, 0, 0);
    let old = if ask.column.is_empty() { &ask.table } else { &ask.column };
    for (i, t) in seen.tokens.iter().enumerate() {
        let own = &text[t.span.clone()];
        if t.kind == Word::Text {
            // A body between dollars is a text of its own.
            let mark = own.strip_prefix('$').and_then(|r| r.find('$')).map(|n| n + 2);
            if let Some(n) = mark.filter(|n| own.len() >= 2 * n && own.ends_with(&own[..*n])) {
                let body = &own[n..own.len() - n];
                let (new, a, b) = renamed(body, ask, table, catalog, syntax, trigger);
                out += &text[at..t.span.start + n];
                out += &new;
                at = t.span.end - n;
                sure += a;
                unsure += b;
            } else {
                // SQL put together as a text is not followed into.
                let words = tokens_in(own.trim_matches('\''), syntax);
                let inner = own.trim_matches('\'');
                unsure += usize::from(words.iter().any(|w| inner[w.span.clone()].eq_ignore_ascii_case(old)));
            }
            continue;
        }
        if !seen.named(i, old) {
            continue;
        }
        let means = if ask.column.is_empty() { seen.as_table(i) } else { seen.as_column(i) };
        match means {
            Means::It => {
                out += &text[at..t.span.start];
                out += &seen.quoted(i, &ask.to);
                if !ask.column.is_empty() && seen.shown_alone(i) {
                    out += &format!(" AS {own}");
                }
                at = t.span.end;
                sure += 1;
            }
            Means::Perhaps => unsure += 1,
            Means::Other => {}
        }
    }
    out += &text[at..];
    (out, sure, unsure)
}

/// What the database changes by itself with a table.
fn follows(kind: Kind, word: &str) -> bool {
    match kind {
        Kind::Nucleus | Kind::Postgres => word.ends_with("VIEW") || word == "TRIGGER",
        _ => false,
    }
}

/// Everything that speaks of it, of the schema in use; `kept`: the queries.
pub fn look(s: &mut dyn Session, ask: &Ask, kept: &[Query], p: &Progress) -> Result<Found, Failure> {
    let caps = s.caps();
    let kind = caps
        .design
        .as_ref()
        .map(|d| d.kind)
        .ok_or_else(|| Failure::new("tables of this database cannot be renamed from here"))?;
    let catalog = s.catalog()?;
    let table = catalog
        .tables
        .iter()
        .find(|t| t.schema.is_empty() && t.name == ask.table)
        .ok_or_else(|| Failure::new(format!("{} is not among the tables", ask.table)))?;
    let to = ask.to.trim();
    if to.is_empty() {
        return Err(Failure::new("give the new name"));
    }
    let taken = if ask.column.is_empty() {
        catalog.tables.iter().any(|t| t.schema.is_empty() && t.name == to)
    } else {
        table.columns.iter().any(|c| c.name == to)
    };
    if taken {
        return Err(Failure::new(format!("there is a {to} already")));
    }
    let ask = Ask { to: to.into(), ..ask.clone() };
    let mut out = Found {
        statements: design::rename(kind, &caps.syntax, &ask.table, &ask.column, &ask.to),
        ..Found::default()
    };
    let all: Vec<_> = objects::list(s)?
        .into_iter()
        .filter(|o| {
            ["VIEW", "FUNCTION", "PROCEDURE", "TRIGGER", "PACKAGE", "EVENT"]
                .iter()
                .any(|w| o.word.contains(w))
        })
        .collect();
    p.of.store(all.len() as u64, std::sync::atomic::Ordering::Relaxed);
    for o in all {
        lock(&p.note).clone_from(&o.name);
        p.step(1)?;
        let before = match objects::definition(s, &o) {
            Ok(t) => t,
            Err(e) if e.lost => return Err(e),
            Err(e) => {
                out.notes.push(format!("{} could not be read: {}", o.name, e.message));
                continue;
            }
        };
        let own = o.word == "TRIGGER" && o.table == ask.table;
        let (after, sure, unsure) = renamed(&before, &ask, table, &catalog, &caps.syntax, own);
        if sure + unsure > 0 {
            let follows = follows(kind, &o.word);
            out.places.push(Place {
                word: o.word,
                name: o.name,
                follows,
                before,
                after,
                sure,
                unsure: if follows { 0 } else { unsure },
                ..Place::default()
            });
        }
    }
    for q in kept {
        let (after, sure, unsure) = renamed(&q.sql, &ask, table, &catalog, &caps.syntax, false);
        if sure + unsure > 0 {
            out.places.push(Place {
                word: "QUERY".into(),
                name: q.name.clone(),
                id: q.id.clone(),
                before: q.sql.clone(),
                after,
                sure,
                unsure,
                ..Place::default()
            });
        }
    }
    if catalog.schemas.len() > 1 {
        out.notes.push(format!(
            "Only views, functions and triggers of {} were looked at, not those of other schemas.",
            catalog.schema
        ));
    }
    Ok(out)
}

/// The renaming, and then the scripts chosen, each as its statements.
pub fn statements(found: &[String], scripts: &[String], syntax: &Syntax) -> Vec<String> {
    let mut out = found.to_vec();
    for s in scripts {
        out.extend(sql::statements_in(s, syntax).into_iter().map(|r| s[r].trim().to_string()));
    }
    out.retain(|s| !s.is_empty() && !matches!(s.as_str(), "/" | "GO"));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::driver::TableColumn;

    fn catalog() -> Catalog {
        let table = |name: &str, columns: &[&str]| Table {
            name: name.into(),
            columns: columns
                .iter()
                .map(|n| TableColumn {
                    name: (*n).into(),
                    type_name: "text".into(),
                    ..TableColumn::default()
                })
                .collect(),
            ..Table::default()
        };
        Catalog {
            schema: "public".into(),
            tables: vec![table("orders", &["id", "name", "total"]), table("clients", &["id", "name"])],
            ..Catalog::default()
        }
    }

    fn of(text: &str, column: &str, to: &str, trigger: bool) -> (String, usize, usize) {
        let c = catalog();
        let ask = Ask { table: "orders".into(), column: column.into(), to: to.into() };
        renamed(text, &ask, &c.tables[0], &c, &Syntax::default(), trigger)
    }

    #[test]
    fn a_table_by_its_places() {
        for (was, is) in [
            ("SELECT * FROM orders WHERE orders.id = 1", "SELECT * FROM sales WHERE sales.id = 1"),
            (
                "SELECT * FROM public.orders o JOIN clients c ON o.id = c.id",
                "SELECT * FROM public.sales o JOIN clients c ON o.id = c.id",
            ),
            ("INSERT INTO \"orders\" (id) VALUES (1)", "INSERT INTO \"sales\" (id) VALUES (1)"),
            ("SELECT 1 FROM clients c, orders", "SELECT 1 FROM clients c, sales"),
            (
                "CREATE FUNCTION f() RETURNS SETOF orders AS $$ DECLARE r orders%ROWTYPE; BEGIN DELETE FROM orders; END $$",
                "CREATE FUNCTION f() RETURNS SETOF sales AS $$ DECLARE r sales%ROWTYPE; BEGIN DELETE FROM sales; END $$",
            ),
            (
                "CREATE TRIGGER t AFTER INSERT ON orders FOR EACH ROW EXECUTE FUNCTION f()",
                "CREATE TRIGGER t AFTER INSERT ON sales FOR EACH ROW EXECUTE FUNCTION f()",
            ),
        ] {
            let (new, _, unsure) = of(was, "", "sales", false);
            assert_eq!((&*new, unsure), (is, 0));
        }
        // Another schema's, a comment, another name; a text and an alias.
        for (t, unsure) in [
            ("SELECT * FROM other.orders2 -- orders", 0),
            ("EXECUTE 'SELECT * FROM orders'", 1),
            ("SELECT count(*) AS orders FROM clients", 1),
        ] {
            assert_eq!(of(t, "", "sales", false), (t.into(), 0, unsure));
        }
    }

    #[test]
    fn a_column_by_whose_it_is() {
        for (was, is) in [
            (
                "SELECT name, id FROM orders WHERE name > 'a' ORDER BY total",
                "SELECT title AS name, id FROM orders WHERE title > 'a' ORDER BY total",
            ),
            (
                "SELECT o.name FROM orders o JOIN clients c ON c.name = o.name",
                "SELECT o.title AS name FROM orders o JOIN clients c ON c.name = o.title",
            ),
            ("SELECT upper(name) FROM orders", "SELECT upper(title) FROM orders"),
            (
                "SELECT name AS n, count(*) FROM orders GROUP BY name",
                "SELECT title AS n, count(*) FROM orders GROUP BY title",
            ),
            (
                "UPDATE orders SET name = 'x'; SELECT name FROM clients",
                "UPDATE orders SET title = 'x'; SELECT name FROM clients",
            ),
            (
                "INSERT INTO orders (id, name) VALUES (1, 'a')",
                "INSERT INTO orders (id, title) VALUES (1, 'a')",
            ),
            (
                "INSERT INTO orders (name) SELECT name FROM clients",
                "INSERT INTO orders (title) SELECT name FROM clients",
            ),
            (
                "INSERT INTO clients (name) SELECT name FROM orders",
                "INSERT INTO clients (name) SELECT title AS name FROM orders",
            ),
        ] {
            let (new, _, unsure) = of(was, "name", "title", false);
            assert_eq!((&*new, unsure), (is, 0));
        }
        let both = "SELECT name FROM orders, clients";
        assert_eq!(of(both, "name", "title", false), (both.into(), 0, 1));
        assert_eq!(of("BEGIN NEW.name := 'a'; END", "name", "title", true).0, "BEGIN NEW.title := 'a'; END");
        assert_eq!(of("BEGIN NEW.name := 'a'; END", "name", "title", false).2, 1);
        assert_eq!(
            of(
                "SELECT i.name, d.name FROM inserted i JOIN deleted AS d ON i.id = d.id",
                "name",
                "title",
                true
            )
            .0,
            "SELECT i.title AS name, d.title AS name FROM inserted i JOIN deleted AS d ON i.id = d.id"
        );
        assert_eq!(
            of("SELECT name FROM orders", "name", "order", false).0,
            "SELECT \"order\" AS name FROM orders"
        );
    }
}
