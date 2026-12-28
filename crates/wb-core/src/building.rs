// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! A query put together by hand: tables, how they are joined, what is shown,
//! summed up, sorted and asked for, as the SQL of the database at hand.

use serde::{Deserialize, Serialize};

use crate::design::Kind;
use crate::driver::{Catalog, Table};
use crate::edit;
use crate::find;
use crate::migrate::type_for;
use crate::sql::{Plain, Syntax};

/// A table of the query; the same one can be there twice.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct Of {
    #[serde(default)]
    pub schema: String,
    pub table: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Keep {
    /// Only what has a pair.
    #[default]
    Inner,
    /// Every row of `from`, with a pair or without.
    Left,
    /// Every row of `to`.
    Right,
    Full,
}

/// Between two of the tables, by their places in the query.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Join {
    pub from: usize,
    pub to: usize,
    #[serde(default)]
    pub keep: Keep,
    /// Columns that must be the same.
    pub on: Vec<(String, String)>,
}

/// What is made of a column's values; of no column, `Count` is of rows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Made {
    #[default]
    Itself,
    Count,
    CountDistinct,
    Sum,
    Avg,
    Min,
    Max,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Sort {
    Up,
    Down,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct Field {
    pub table: usize,
    /// Empty: the rows themselves.
    #[serde(default)]
    pub column: String,
    #[serde(default)]
    pub made: Made,
    /// What it is called in the result; empty: made up where it must be.
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub hidden: bool,
    #[serde(default)]
    pub sort: Option<Sort>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Is {
    Same,
    Not,
    Less,
    AtMost,
    More,
    AtLeast,
    Between,
    /// Values with commas between them.
    OneOf,
    Has,
    Starts,
    Ends,
    Empty,
    Given,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Condition {
    pub table: usize,
    #[serde(default)]
    pub column: String,
    #[serde(default)]
    pub made: Made,
    pub is: Is,
    /// `:name` is asked for when the query runs.
    #[serde(default)]
    pub value: String,
    /// The upper end of `Between`.
    #[serde(default)]
    pub to: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Query {
    pub tables: Vec<Of>,
    pub joins: Vec<Join>,
    pub fields: Vec<Field>,
    pub conditions: Vec<Condition>,
    /// One of the conditions is enough.
    pub any: bool,
    pub distinct: bool,
    pub most: Option<u64>,
}

/// Short names, each another: `o`, `c`, `c2`.
pub(crate) fn shorts<'a>(names: impl Iterator<Item = &'a str>) -> Vec<String> {
    let mut short: Vec<String> = Vec::new();
    for n in names {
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
    short
}

struct Writer<'a> {
    kind: Option<Kind>,
    syntax: &'a Syntax,
    /// Of the query's tables; none: it is not among those known.
    known: Vec<Option<&'a Table>>,
    short: Vec<String>,
}

impl Writer<'_> {
    fn column(&self, table: usize, column: &str) -> Result<String, String> {
        let a = self.short.get(table).ok_or("a column of a table that is not in the query")?;
        let c = self.syntax.name(column);
        Ok(if self.short.len() == 1 { c } else { format!("{a}.{c}") })
    }

    fn made(&self, table: usize, column: &str, made: Made) -> Result<String, String> {
        if column.is_empty() {
            return if made == Made::Count {
                Ok("count(*)".into())
            } else {
                Err("a column is to be chosen".into())
            };
        }
        let c = self.column(table, column)?;
        Ok(match made {
            Made::Itself => c,
            Made::Count => format!("count({c})"),
            Made::CountDistinct => format!("count(DISTINCT {c})"),
            Made::Sum => format!("sum({c})"),
            Made::Avg => format!("avg({c})"),
            Made::Min => format!("min({c})"),
            Made::Max => format!("max({c})"),
        })
    }

    /// The type values are written for.
    fn type_of(&self, c: &Condition) -> &str {
        if matches!(c.made, Made::Count | Made::CountDistinct | Made::Sum | Made::Avg) {
            return "numeric";
        }
        let of = self.known.get(c.table).copied().flatten();
        of.and_then(|t| t.columns.iter().find(|k| k.name == c.column)).map_or("text", |k| &k.type_name)
    }

    fn condition(&self, c: &Condition) -> Result<String, String> {
        let left = self.made(c.table, &c.column, c.made)?;
        let ty = self.type_of(c);
        let kind = self.kind.unwrap_or(Kind::Postgres);
        let asked = |v: &str| {
            v.strip_prefix(':').is_some_and(|n| {
                n.starts_with(|c: char| c.is_alphabetic() || c == '_')
                    && n.chars().all(|c| c.is_alphanumeric() || c == '_')
            })
        };
        let value = |v: &str| {
            if asked(v) {
                return Ok(v.to_string());
            }
            edit::literal(kind, self.syntax, ty, Some(v))
                .map_err(|e| format!("{}: {e}", if c.column.is_empty() { "count" } else { &c.column }))
        };
        let than = |op: &str| Ok(format!("{left} {op} {}", value(&c.value)?));
        let like = |before: &str, after: &str| {
            if asked(&c.value) {
                return Err(
                    "a part of a text is not asked for: write it, or ask for the whole value".to_string()
                );
            }
            let text = type_for(ty, Kind::Postgres).0 == "text";
            let left =
                if text { left.clone() } else { find::as_text(self.kind, &left).unwrap_or(left.clone()) };
            let (pattern, escaped) = find::pattern(self.kind, &c.value, before, after);
            let op = if self.kind.is_some_and(|k| matches!(k, Kind::Nucleus | Kind::Postgres)) {
                "ILIKE"
            } else {
                "LIKE"
            };
            Ok(format!("{left} {op} {pattern}{}", if escaped { " ESCAPE '!'" } else { "" }))
        };
        match c.is {
            Is::Same => than("="),
            Is::Not => than("<>"),
            Is::Less => than("<"),
            Is::AtMost => than("<="),
            Is::More => than(">"),
            Is::AtLeast => than(">="),
            Is::Between => Ok(format!("{left} BETWEEN {} AND {}", value(&c.value)?, value(&c.to)?)),
            Is::OneOf => {
                let all: Vec<_> = c.value.split(',').map(str::trim).filter(|v| !v.is_empty()).collect();
                if all.is_empty() {
                    return Err("write the values, with commas between them".into());
                }
                let all = all.into_iter().map(value).collect::<Result<Vec<_>, _>>()?;
                Ok(format!("{left} IN ({})", all.join(", ")))
            }
            Is::Has => like("%", "%"),
            Is::Starts => like("", "%"),
            Is::Ends => like("%", ""),
            Is::Empty => Ok(format!("{left} IS NULL")),
            Is::Given => Ok(format!("{left} IS NOT NULL")),
        }
    }

    /// A name for what has none of its own, as the database writes names.
    fn called(&self, name: &str) -> String {
        self.syntax.name(&if self.syntax.plain == Plain::Upper {
            name.to_uppercase()
        } else {
            name.to_string()
        })
    }

    fn from(&self, q: &Query) -> Result<String, String> {
        let path = |i: usize| self.syntax.path(&q.tables[i].schema, &q.tables[i].table);
        if q.tables.len() == 1 {
            return Ok(path(0));
        }
        let mut out = format!("{} {}", path(0), self.short[0]);
        let mut there = vec![0];
        let mut left: Vec<&Join> = q.joins.iter().filter(|j| !j.on.is_empty()).collect();
        if left.iter().any(|j| j.from.max(j.to) >= q.tables.len()) {
            return Err("a relation of a table that is not in the query".into());
        }
        while there.len() < q.tables.len() {
            let next = left.iter().find_map(|j| match (there.contains(&j.from), there.contains(&j.to)) {
                (true, false) => Some((j.to, j.keep)),
                (false, true) => Some((
                    j.from,
                    match j.keep {
                        Keep::Left => Keep::Right,
                        Keep::Right => Keep::Left,
                        k => k,
                    },
                )),
                _ => None,
            });
            let Some((i, keep)) = next else {
                let i = (0..q.tables.len()).find(|i| !there.contains(i)).expect("one is left");
                out += &format!("\nCROSS JOIN {} {}", path(i), self.short[i]);
                there.push(i);
                continue;
            };
            there.push(i);
            let mut on = Vec::new();
            let mut rest = Vec::new();
            for j in left {
                if there.contains(&j.from) && there.contains(&j.to) {
                    for (a, b) in &j.on {
                        on.push(format!("{} = {}", self.column(j.from, a)?, self.column(j.to, b)?));
                    }
                } else {
                    rest.push(j);
                }
            }
            left = rest;
            let word = match keep {
                Keep::Inner => "JOIN",
                Keep::Left => "LEFT JOIN",
                Keep::Right => "RIGHT JOIN",
                Keep::Full => "FULL JOIN",
            };
            out += &format!("\n{word} {} {} ON {}", path(i), self.short[i], on.join(" AND "));
        }
        Ok(out)
    }
}

/// Its SQL.
pub fn text(q: &Query, kind: Option<Kind>, syntax: &Syntax, catalog: &Catalog) -> Result<String, String> {
    if q.tables.is_empty() {
        return Err("choose a table first".into());
    }
    let w = Writer {
        kind,
        syntax,
        known: q
            .tables
            .iter()
            .map(|o| catalog.tables.iter().find(|t| t.schema == o.schema && t.name == o.table))
            .collect(),
        short: shorts(q.tables.iter().map(|t| &*t.table)),
    };
    let summed = q.fields.iter().any(|f| f.made != Made::Itself)
        || q.conditions.iter().any(|c| c.made != Made::Itself);
    let (mut items, mut group, mut order) = (Vec::new(), Vec::new(), Vec::new());
    let mut seen: Vec<String> = Vec::new();
    for f in &q.fields {
        let of = w.made(f.table, &f.column, f.made)?;
        if summed && f.made == Made::Itself && !group.contains(&of) {
            group.push(of.clone());
        }
        if let Some(s) = f.sort {
            if q.distinct && f.hidden {
                return Err("rows shown once can be sorted only by what is shown".into());
            }
            order.push(if s == Sort::Down { format!("{of} DESC") } else { of.clone() });
        }
        if f.hidden {
            continue;
        }
        let table = &q.tables[f.table].table;
        let made = match f.made {
            Made::Itself => "",
            Made::Count | Made::CountDistinct => "count",
            Made::Sum => "sum",
            Made::Avg => "avg",
            Made::Min => "min",
            Made::Max => "max",
        };
        // Two columns of one name could not be told apart in the result.
        let mut name = match (&*f.name, made) {
            ("", "") => f.column.clone(),
            ("", _) if f.column.is_empty() => "row_count".into(),
            ("", m) => format!("{m}_{}", f.column.to_lowercase()),
            (n, _) => n.to_string(),
        };
        let plain = f.name.is_empty() && made.is_empty();
        let mut own = plain;
        for i in 1.. {
            if !seen.contains(&name.to_lowercase()) {
                break;
            }
            own = false;
            name = match i {
                1 => format!("{}_{}", table.to_lowercase(), name.to_lowercase()),
                _ => format!("{name}_{i}"),
            };
        }
        seen.push(name.to_lowercase());
        items.push(match () {
            () if own => of,
            () if !f.name.is_empty() && name == f.name => format!("{of} AS {}", syntax.name(&name)),
            () => format!("{of} AS {}", w.called(&name)),
        });
    }
    if items.is_empty() {
        if summed {
            return Err("choose what is shown: rows that are summed up have no columns of their own".into());
        }
        items.push("*".into());
    }
    let most = q.most.filter(|n| *n > 0);
    let top = most.filter(|_| kind == Some(Kind::Sqlserver));
    let mut out = String::from("SELECT ");
    if q.distinct {
        out += "DISTINCT ";
    }
    if let Some(n) = top {
        out += &format!("TOP ({n}) ");
    }
    out += &items.join(", ");
    out += &format!("\nFROM {}", w.from(q)?);
    let (rows, sums): (Vec<_>, Vec<_>) = q.conditions.iter().partition(|c| c.made == Made::Itself);
    if q.any && !rows.is_empty() && !sums.is_empty() {
        return Err(
            "conditions on rows and on what is summed up must all hold: one cannot stand for another".into(),
        );
    }
    let word = if q.any { " OR " } else { "\n  AND " };
    let all = |of: Vec<&Condition>| {
        of.into_iter().map(|c| w.condition(c)).collect::<Result<Vec<_>, _>>().map(|v| v.join(word))
    };
    if !rows.is_empty() {
        out += &format!("\nWHERE {}", all(rows)?);
    }
    if !group.is_empty() {
        out += &format!("\nGROUP BY {}", group.join(", "));
    }
    if !sums.is_empty() {
        out += &format!("\nHAVING {}", all(sums)?);
    }
    if !order.is_empty() {
        out += &format!("\nORDER BY {}", order.join(", "));
    }
    if let (Some(n), None) = (most, top) {
        let lacks = syntax.lacks.iter().any(|l| l == "LIMIT");
        out += &if lacks { format!("\nFETCH FIRST {n} ROWS ONLY") } else { format!("\nLIMIT {n}") };
    }
    Ok(out)
}

/// How the table at `at` can be joined with those before it, by the keys that
/// refer from one to another: with each of them once.
pub fn joins(tables: &[Of], at: usize, catalog: &Catalog) -> Vec<Join> {
    let is = |schema: &str, table: &str, o: &Of| o.schema == schema && o.table == table;
    let mut out = Vec::new();
    let Some(new) = tables.get(at) else { return out };
    for (i, old) in tables.iter().enumerate().take(at) {
        let on = catalog.foreign_keys.iter().find_map(|k| {
            let pairs = || k.columns.iter().cloned().zip(k.referenced_columns.iter().cloned()).collect();
            if is(&k.schema, &k.table, new) && is(&k.references_schema, &k.references, old) {
                Some(Join { from: at, to: i, keep: Keep::Inner, on: pairs() })
            } else if is(&k.schema, &k.table, old) && is(&k.references_schema, &k.references, new) {
                Some(Join { from: i, to: at, keep: Keep::Inner, on: pairs() })
            } else {
                None
            }
        });
        out.extend(on.filter(|j| !j.on.is_empty()));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::driver::{ForeignKey, TableColumn};

    fn catalog() -> Catalog {
        let table = |name: &str, columns: &[(&str, &str)]| Table {
            name: name.into(),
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
                table("orders", &[("id", "int"), ("customer", "int"), ("price", "numeric"), ("at", "date")]),
                table("customers", &[("id", "int"), ("name", "text"), ("boss", "int")]),
            ],
            foreign_keys: vec![ForeignKey {
                table: "orders".into(),
                columns: vec!["customer".into()],
                references: "customers".into(),
                referenced_columns: vec!["id".into()],
                ..ForeignKey::default()
            }],
            ..Catalog::default()
        }
    }

    fn of(kind: Kind, q: serde_json::Value) -> Result<String, String> {
        text(&serde_json::from_value(q).unwrap(), Some(kind), &kind.syntax(), &catalog())
    }

    #[test]
    fn put_together() {
        let two = serde_json::json!([{"table": "orders"}, {"table": "customers"}]);
        let j = joins(&serde_json::from_value::<Vec<Of>>(two.clone()).unwrap(), 1, &catalog());
        assert_eq!(j.len(), 1);
        assert_eq!((j[0].from, j[0].to), (0, 1));
        let mut q = serde_json::json!({
            "tables": two, "joins": j,
            "fields": [
                {"table": 1, "column": "name"},
                {"table": 0, "made": "count"},
                {"table": 0, "column": "price", "made": "sum", "sort": "down"},
            ],
            "conditions": [
                {"table": 1, "column": "name", "is": "has", "value": "O'_"},
                {"table": 0, "column": "at", "is": "at_least", "value": ":since"},
                {"table": 0, "made": "count", "is": "more", "value": "2"},
            ],
            "most": 10,
        });
        assert_eq!(
            of(Kind::Postgres, q.clone()).unwrap(),
            "SELECT c.name, count(*) AS row_count, sum(o.price) AS sum_price\n\
             FROM orders o\nJOIN customers c ON o.customer = c.id\n\
             WHERE c.name ILIKE '%O''!_%' ESCAPE '!'\n  AND o.at >= :since\n\
             GROUP BY c.name\nHAVING count(*) > 2\nORDER BY sum(o.price) DESC\nLIMIT 10"
        );
        assert!(of(Kind::Sqlserver, q.clone()).unwrap().starts_with("SELECT TOP (10) c.name"));
        q["any"] = true.into();
        assert!(of(Kind::Postgres, q).is_err());
    }

    #[test]
    fn one_alone_and_one_twice() {
        let q = serde_json::json!({"tables": [{"table": "orders"}]});
        assert_eq!(of(Kind::Postgres, q).unwrap(), "SELECT *\nFROM orders");
        let q = serde_json::json!({
            "tables": [{"table": "customers"}, {"table": "customers"}],
            "joins": [{"from": 1, "to": 0, "keep": "left", "on": [["id", "boss"]]}],
            "fields": [{"table": 0, "column": "name"}, {"table": 1, "column": "name"},
                       {"table": 1, "column": "id", "hidden": true, "sort": "up"}],
        });
        assert_eq!(
            of(Kind::Postgres, q).unwrap(),
            "SELECT c.name, c2.name AS customers_name\nFROM customers c\n\
             RIGHT JOIN customers c2 ON c2.id = c.boss\nORDER BY c2.id"
        );
        let q = serde_json::json!({"tables": [{"table": "orders"}, {"table": "customers"}]});
        assert_eq!(of(Kind::Postgres, q).unwrap(), "SELECT *\nFROM orders o\nCROSS JOIN customers c");
    }
}
