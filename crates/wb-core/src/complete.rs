// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! What may come next in an unfinished statement.

use serde::Serialize;

use crate::driver::{Catalog, Table};
use crate::sql::{Kind, Syntax, Token, statement_at, tokens_in};

const MOST: usize = 50;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ItemKind {
    /// A whole `table ON condition`, or a condition.
    Join,
    Column,
    Table,
    Keyword,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Item {
    pub label: String,
    pub insert: String,
    pub kind: ItemKind,
    pub detail: String,
}

#[derive(Debug, Default, Serialize)]
pub struct Completion {
    /// Where the text replaced starts (it ends at the caret).
    pub from: usize,
    pub items: Vec<Item>,
}

pub(crate) const KEYWORDS: &[&str] = &[
    "SELECT",
    "FROM",
    "WHERE",
    "GROUP BY",
    "ORDER BY",
    "HAVING",
    "LIMIT",
    "OFFSET",
    "JOIN",
    "LEFT JOIN",
    "ON",
    "AND",
    "OR",
    "NOT",
    "IN",
    "EXISTS",
    "BETWEEN",
    "LIKE",
    "ILIKE",
    "IS NULL",
    "IS NOT NULL",
    "AS",
    "DISTINCT",
    "UNION ALL",
    "CASE",
    "WHEN",
    "THEN",
    "ELSE",
    "END",
    "ASC",
    "DESC",
    "INSERT INTO",
    "VALUES",
    "UPDATE",
    "SET",
    "DELETE FROM",
    "RETURNING",
    "CREATE TABLE",
    "ALTER TABLE",
    "ALTER DATABASE",
    "DROP TABLE",
    "WITH",
    "EXPLAIN",
    "BEGIN",
    "COMMIT",
    "ROLLBACK",
    "CHECKPOINT",
    "count(*)",
    "sum(",
    "avg(",
    "min(",
    "max(",
    "coalesce(",
];

/// Words that never are a table's alias.
const NOT_ALIAS: &[&str] = &[
    "ON",
    "WHERE",
    "JOIN",
    "LEFT",
    "RIGHT",
    "INNER",
    "FULL",
    "CROSS",
    "NATURAL",
    "GROUP",
    "ORDER",
    "HAVING",
    "LIMIT",
    "OFFSET",
    "UNION",
    "SET",
    "VALUES",
    "USING",
    "RETURNING",
    "EXCEPT",
    "INTERSECT",
    "SELECT",
    "FROM",
    "AND",
    "OR",
];

/// A table the statement names, and what it calls it.
struct Named<'a> {
    table: &'a Table,
    alias: String,
}

/// A name without its quotes.
fn bare(s: &str) -> String {
    s.trim_matches(['"', '`', '[', ']']).replace("\"\"", "\"")
}

/// The table a token names: without quotes in whatever case. Of the schema
/// said before it, else one of the schema in use before another's.
fn table<'a>(sql: &str, schema: Option<&Token>, t: &Token, catalog: &'a Catalog) -> Option<&'a Table> {
    let s = &sql[t.span.clone()];
    let of = schema.map(|t| bare(&sql[t.span.clone()])).filter(|_| !catalog.schema.is_empty());
    let mut all: Vec<&Table> = catalog
        .tables
        .iter()
        .filter(|t| {
            let own = if t.schema.is_empty() { &catalog.schema } else { &t.schema };
            of.as_ref().is_none_or(|s| own.eq_ignore_ascii_case(s))
        })
        .collect();
    all.sort_by_key(|t| !t.schema.is_empty());
    if t.kind == Kind::Quoted {
        let name = bare(s);
        return all.into_iter().find(|t| t.name == name);
    }
    all.iter().find(|t| t.name == s).or_else(|| all.iter().find(|t| t.name.eq_ignore_ascii_case(s))).copied()
}

/// The tables a statement reads or writes.
pub(crate) fn tables_of<'a>(sql: &str, catalog: &'a Catalog, syntax: &Syntax) -> Vec<&'a Table> {
    let all: Vec<_> = tokens_in(sql, syntax).into_iter().filter(|t| t.kind != Kind::Comment).collect();
    named(sql, &all, catalog, syntax).into_iter().map(|n| n.table).collect()
}

/// The same, each with the name it goes by in the statement.
pub(crate) fn sources<'a>(sql: &str, catalog: &'a Catalog, syntax: &Syntax) -> Vec<(&'a Table, String)> {
    let all: Vec<_> = tokens_in(sql, syntax).into_iter().filter(|t| t.kind != Kind::Comment).collect();
    named(sql, &all, catalog, syntax).into_iter().map(|n| (n.table, n.alias)).collect()
}

fn named<'a>(sql: &str, tokens: &[Token], catalog: &'a Catalog, syntax: &Syntax) -> Vec<Named<'a>> {
    let is_name = |t: &Token| matches!(t.kind, Kind::Word | Kind::Quoted);
    let mut out = Vec::new();
    let mut expects = false;
    let mut in_from = false;
    let mut i = 0;
    while i < tokens.len() {
        let t = &tokens[i];
        let text = &sql[t.span.clone()];
        let upper = text.to_ascii_uppercase();
        i += 1;
        if t.kind == Kind::Word && matches!(&*upper, "FROM" | "JOIN" | "UPDATE" | "INTO") {
            expects = true;
            in_from = upper == "FROM";
            continue;
        }
        if t.kind == Kind::Word && matches!(&*upper, "WHERE" | "GROUP" | "ORDER" | "SELECT" | "SET") {
            in_from = false;
        }
        // `FROM (a JOIN b …)`: the first is still to come.
        if text == "(" && expects && in_from {
            continue;
        }
        if text == "," && in_from {
            expects = true;
            continue;
        }
        if !expects || !is_name(t) {
            expects = false;
            continue;
        }
        expects = false;
        let (mut name, mut schema) = (t, None);
        while i + 1 < tokens.len() && &sql[tokens[i].span.clone()] == "." && is_name(&tokens[i + 1]) {
            schema = Some(name);
            name = &tokens[i + 1];
            i += 2;
        }
        let Some(table) = table(sql, schema, name, catalog) else {
            continue;
        };
        let mut alias = syntax.name(&table.name);
        if tokens.get(i).is_some_and(|t| sql[t.span.clone()].eq_ignore_ascii_case("AS")) {
            i += 1;
        }
        if let Some(a) = tokens.get(i).filter(|t| is_name(t)) {
            let word = &sql[a.span.clone()];
            if a.kind == Kind::Quoted || !NOT_ALIAS.contains(&&*word.to_ascii_uppercase()) {
                alias = word.into();
                i += 1;
            }
        }
        out.push(Named { table, alias });
    }
    out
}

/// The foreign keys between `new` (called `alias`) and a table named already.
fn conditions(c: &Catalog, syntax: &Syntax, new: &Table, alias: &str, others: &[Named<'_>]) -> Vec<String> {
    let mut out = Vec::new();
    for k in &c.foreign_keys {
        for o in others {
            let (mine, theirs) = if k.of(new) && k.to(o.table) {
                (&k.columns, &k.referenced_columns)
            } else if k.to(new) && k.of(o.table) {
                (&k.referenced_columns, &k.columns)
            } else {
                continue;
            };
            let on: Vec<_> = mine
                .iter()
                .zip(theirs)
                .map(|(m, t)| format!("{alias}.{} = {}.{}", syntax.name(m), o.alias, syntax.name(t)))
                .collect();
            out.push(on.join(" AND "));
        }
    }
    out
}

/// What fits at `caret` (a byte offset) of the script.
pub fn complete(script: &str, caret: usize, catalog: &Catalog, syntax: &Syntax) -> Completion {
    if !script.is_char_boundary(caret) {
        return Completion::default();
    }
    // The caret's statement: other statements' tables are none of its own.
    let start = statement_at(script, caret, syntax).filter(|s| s.start <= caret).map_or(caret, |s| s.start);
    let end = statement_at(script, caret, syntax).map_or(caret, |s| s.end.max(caret));
    let sql = &script[start..end];
    let at = caret - start;
    let all: Vec<_> = tokens_in(sql, syntax).into_iter().filter(|t| t.kind != Kind::Comment).collect();
    let mut before: Vec<_> = all.iter().filter(|t| t.span.start < at).cloned().collect();
    let mut from = at;
    if let Some(last) = before.last()
        && last.span.end >= at
    {
        match last.kind {
            Kind::Word => {
                from = last.span.start;
                before.pop();
            }
            Kind::Text | Kind::Quoted | Kind::Number | Kind::Parameter => {
                return Completion::default();
            }
            _ => {}
        }
    }
    // In a comment nothing is offered.
    if tokens_in(sql, syntax).iter().any(|t| {
        t.kind == Kind::Comment
            && t.span.start < at
            && (at < t.span.end || !sql[t.span.clone()].ends_with(['/', '\n']))
    }) {
        return Completion::default();
    }
    let typed = sql[from..at].to_lowercase();
    let word = |back: usize| {
        before
            .len()
            .checked_sub(back)
            .map(|i| sql[before[i].span.clone()].to_ascii_uppercase())
            .unwrap_or_default()
    };
    let here = named(sql, &all, catalog, syntax);
    let mut items = Vec::new();
    let column = |t: &Table, c: &crate::driver::TableColumn, insert: String| Item {
        label: c.name.clone(),
        insert,
        kind: ItemKind::Column,
        detail: format!("{} · {}", c.type_name, t.name),
    };
    if word(1) == "." {
        let q = before.len().checked_sub(2).map(|i| bare(&sql[before[i].span.clone()])).unwrap_or_default();
        let table = here.iter().find(|n| bare(&n.alias).eq_ignore_ascii_case(&q)).map(|n| n.table);
        if let Some(t) = table.or_else(|| catalog.tables.iter().find(|t| t.name.eq_ignore_ascii_case(&q))) {
            items.extend(t.columns.iter().map(|c| column(t, c, syntax.name(&c.name))));
        } else {
            items.extend(
                catalog
                    .tables
                    .iter()
                    .filter(|t| t.schema.eq_ignore_ascii_case(&q))
                    .map(|t| Item { insert: syntax.name(&t.name), ..table_item(t, syntax) }),
            );
        }
    } else if matches!(&*word(1), "FROM" | "JOIN" | "UPDATE" | "INTO" | "TABLE") {
        if word(1) == "JOIN" {
            let earlier = named(sql, &before, catalog, syntax);
            for t in &catalog.tables {
                let name = syntax.name(&t.name);
                for on in conditions(catalog, syntax, t, &name, &earlier) {
                    let text = format!("{name} ON {on}");
                    items.push(Item {
                        label: text.clone(),
                        insert: text,
                        kind: ItemKind::Join,
                        detail: "foreign key".into(),
                    });
                }
            }
        }
        items.extend(catalog.tables.iter().map(|t| table_item(t, syntax)));
    } else {
        if word(1) == "ON"
            && let Some((new, others)) = named(sql, &before, catalog, syntax).split_last()
        {
            for on in conditions(catalog, syntax, new.table, &new.alias, others) {
                items.push(Item {
                    label: on.clone(),
                    insert: on,
                    kind: ItemKind::Join,
                    detail: "foreign key".into(),
                });
            }
        }
        for n in &here {
            for c in &n.table.columns {
                let twice =
                    here.iter().filter(|o| o.table.columns.iter().any(|x| x.name == c.name)).count() > 1;
                let name = syntax.name(&c.name);
                let insert = if twice { format!("{}.{name}", n.alias) } else { name };
                items.push(column(n.table, c, insert));
            }
        }
        items.extend(KEYWORDS.iter().filter(|k| !syntax.lacks.iter().any(|l| l == *k)).map(|k| Item {
            label: (*k).into(),
            insert: (*k).into(),
            kind: ItemKind::Keyword,
            detail: String::new(),
        }));
    }
    let mut ranked: Vec<_> = items
        .into_iter()
        .filter_map(|i| {
            let label = i.label.to_lowercase();
            let rank = if label.starts_with(&typed) {
                0
            } else if typed.len() > 1 && label.contains(&typed) {
                1
            } else {
                return None;
            };
            (label != typed).then_some((rank, i))
        })
        .collect();
    ranked.sort_by_key(|(rank, _)| *rank); // stable: the order above otherwise
    ranked.truncate(MOST);
    Completion { from: start + from, items: ranked.into_iter().map(|(_, i)| i).collect() }
}

fn table_item(t: &Table, syntax: &Syntax) -> Item {
    Item {
        label: t.name.clone(),
        // Another schema's table is said with it.
        insert: syntax.path(&t.schema, &t.name),
        kind: ItemKind::Table,
        detail: format!("{} columns", t.columns.len()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::driver::{ForeignKey, TableColumn};

    fn catalog() -> Catalog {
        let table = |name: &str, columns: &[&str]| Table {
            schema: String::new(),
            name: name.into(),
            kind: Default::default(),
            columns: columns
                .iter()
                .map(|c| TableColumn { name: (*c).into(), type_name: "int".into(), ..Default::default() })
                .collect(),
        };
        Catalog {
            tables: vec![
                table("customers", &["id", "name"]),
                table("orders", &["id", "customer_id", "Total"]),
            ],
            foreign_keys: vec![ForeignKey {
                table: "orders".into(),
                columns: vec!["customer_id".into()],
                references: "customers".into(),
                referenced_columns: vec!["id".into()],
                ..ForeignKey::default()
            }],
            ..Catalog::default()
        }
    }

    /// The inserts offered where `|` stands.
    fn at(text: &str) -> Vec<String> {
        let caret = text.find('|').unwrap();
        let c = complete(&text.replace('|', ""), caret, &catalog(), &Syntax::default());
        c.items.into_iter().map(|i| i.insert).collect()
    }

    #[test]
    fn tables_and_columns() {
        assert_eq!(at("SELECT * FROM |"), ["customers", "orders"]);
        assert_eq!(at("SELECT * FROM or|"), ["orders"]);
        assert_eq!(at("SELECT o.| FROM orders o"), ["id", "customer_id", "\"Total\""]);
        assert_eq!(at("SELECT na| FROM customers")[0], "name");
        assert_eq!(at("SELECT 1; SELECT * FROM cu|; SELECT 2"), ["customers"]);
        // In both tables: said whose.
        let both = at("SELECT i| FROM orders o JOIN customers c ON o.customer_id = c.id");
        assert_eq!(both[..2], ["o.id", "c.id"]);
    }

    #[test]
    fn joins_come_whole() {
        assert_eq!(at("SELECT * FROM customers c JOIN |")[0], "orders ON orders.customer_id = c.id");
        assert_eq!(at("SELECT * FROM orders JOIN cu|")[0], "customers ON customers.id = orders.customer_id");
        assert_eq!(at("SELECT * FROM customers c JOIN orders o ON |")[0], "o.customer_id = c.id");
    }

    #[test]
    fn nothing_inside_texts_and_comments() {
        assert!(at("SELECT 'fro|m'").is_empty());
        assert!(at("SELECT 1 -- fro|").is_empty());
        assert!(at("SELECT 12|").is_empty());
        assert!(!at("|").is_empty());
        assert!(!at("SELECT 1 /* é */ fro|").is_empty());
    }
}
