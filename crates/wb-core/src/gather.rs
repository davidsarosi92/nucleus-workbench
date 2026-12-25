// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! A result kept as a table of a database, most often of a scratch one:
//! results of several databases joined there by the built-in nucleus.

use std::sync::atomic::Ordering::Relaxed;

use serde::Serialize;

use crate::design::{self, Column, Kind, TableDesign};
use crate::driver::{Failure, Session};
use crate::migrate::{fold, run};
use crate::script;
use crate::sort::Progress;
use crate::store::ResultSet;

#[derive(Clone, Debug, Serialize)]
pub struct Kept {
    /// As the database has it.
    pub table: String,
    pub rows: u64,
    pub notes: Vec<String>,
}

/// The result's columns by names a table can have: each once, none empty.
fn names(given: impl Iterator<Item = String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for (i, n) in given.enumerate() {
        let base = match n.trim() {
            "" | "?column?" => format!("column{}", i + 1),
            n => n.to_string(),
        };
        let mut name = base.clone();
        let mut again = 2;
        while out.iter().any(|o| o.eq_ignore_ascii_case(&name)) {
            name = format!("{base}_{again}");
            again += 1;
        }
        out.push(name);
    }
    out
}

/// Makes `table` of all of `set`, with its rows or not at all. One that is
/// there is never touched.
pub fn keep(set: &ResultSet, to: &mut dyn Session, table: &str, p: &Progress) -> Result<Kept, Failure> {
    let kind = to
        .caps()
        .design
        .map(|d| d.kind)
        .ok_or_else(|| Failure::new("a result cannot be kept in this database"))?;
    let syntax = kind.syntax();
    let table = fold(table.trim(), &syntax);
    if table.is_empty() {
        return Err(Failure::new("the table needs a name"));
    }
    if set.columns.is_empty() {
        return Err(Failure::new("the result has no columns"));
    }
    let names: Vec<String> =
        names(set.columns.iter().map(|c| c.name.clone())).iter().map(|n| fold(n, &syntax)).collect();
    let mut notes = Vec::new();
    let columns = set.columns.iter().zip(&names).map(|(c, n)| {
        if n != &fold(&c.name, &syntax) {
            notes.push(format!(
                "{} is {n}",
                if c.name.is_empty() { "a column without a name" } else { &c.name }
            ));
        }
        Column {
            name: n.clone(),
            type_name: script::type_in(kind, &c.type_name),
            nullable: true,
            ..Column::default()
        }
    });
    let design = TableDesign { name: table.clone(), columns: columns.collect(), ..TableDesign::default() };
    // Every name in quotes: what is no word here may be one there.
    let strict = crate::sql::Syntax { plain: crate::sql::Plain::Never, ..syntax.clone() };
    let make = design::script(kind, &strict, &[], None, Some(&design)).map_err(Failure::new)?.statements;
    let sql_name = strict.quoted(&table);
    let list = names.iter().map(|n| strict.quoted(n)).collect::<Vec<_>>().join(", ");
    p.of.store(set.usage().rows, Relaxed);
    // Where a table made ends a transaction, it is made before it.
    let apart = matches!(kind, Kind::Mysql | Kind::Mariadb | Kind::Oracle);
    let begin = if kind == Kind::Sqlserver { "BEGIN TRANSACTION" } else { "BEGIN" };
    if !apart {
        run(to, begin)?;
    }
    let mut made = false;
    let mut all = |to: &mut dyn Session| -> Result<u64, Failure> {
        for sql in &make {
            run(to, sql)?;
            made = true;
        }
        if apart {
            run(to, begin)?;
        }
        let (mut at, mut rows) = (0, 0);
        while let Some(b) = set.batch(at).map_err(|e| Failure::new(e.to_string()))? {
            if b.num_rows() > 0 {
                to.load(&sql_name, &list, &set.columns, &b)?;
                rows += b.num_rows() as u64;
                p.step(b.num_rows()).map_err(|e| Failure::new(e.to_string()))?;
            }
            at += 1;
        }
        let there = run(to, &format!("SELECT count(*) FROM {sql_name}"))?.unwrap_or(0);
        if there != rows {
            return Err(Failure::new(format!("{rows} rows were read but {there} arrived")));
        }
        run(to, "COMMIT")?;
        Ok(rows)
    };
    match all(to) {
        Ok(rows) => Ok(Kept { table, rows, notes }),
        Err(e) => {
            if !e.lost {
                let _ = run(to, "ROLLBACK");
                if apart && made {
                    let _ = run(to, &format!("DROP TABLE {sql_name}"));
                }
            }
            Err(e)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_name_once() {
        let n = |v: &[&str]| names(v.iter().map(|s| s.to_string()));
        assert_eq!(n(&["id", "ID", "", "?column?", "id"]), ["id", "ID_2", "column3", "column4", "id_3"]);
        assert_eq!(n(&["a_2", "a", "a"]), ["a_2", "a", "a_3"]);
    }
}
