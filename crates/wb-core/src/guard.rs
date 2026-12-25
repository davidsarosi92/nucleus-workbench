// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! What a statement may do to the data, told from its words: for a
//! connection that only reads, and to ask before what cannot be undone.

use serde::Serialize;

use crate::design::Kind as Db;
use crate::driver::{Failure, Session};
use crate::sql::{self, Kind, Syntax};

const READS: &[&str] =
    &["SELECT", "WITH", "VALUES", "TABLE", "SHOW", "DESCRIBE", "DESC", "EXPLAIN", "USE", "("];
const ENDS: &[&str] = &["BEGIN", "START", "COMMIT", "ROLLBACK", "END", "SAVEPOINT", "RELEASE", "ABORT"];
const WRITES: &[&str] =
    &["INSERT", "UPDATE", "DELETE", "MERGE", "INTO", "CREATE", "DROP", "ALTER", "TRUNCATE"];

/// Its words outside texts, comments and quotes, in capitals, each with how
/// deep in parentheses; symbols as they are.
fn words(text: &str, syntax: &Syntax) -> Vec<(String, usize)> {
    let mut depth = 0;
    let mut out = Vec::new();
    for t in sql::tokens_in(text, syntax) {
        let s = &text[t.span];
        match t.kind {
            // MySQL runs what is in these.
            Kind::Comment if s.starts_with("/*!") || s.starts_with("/*M!") => out.push(("/*!".into(), depth)),
            Kind::Word => out.push((s.to_ascii_uppercase(), depth)),
            Kind::Symbol => {
                if s == ")" {
                    depth = usize::saturating_sub(depth, 1);
                }
                out.push((s.into(), depth));
                if s == "(" {
                    depth += 1;
                }
            }
            _ => {}
        }
    }
    out
}

/// Whether one statement only reads, as far as its words tell: a function it
/// calls may still write, which only the server can refuse. `also`: what the
/// database's own way to explain or examine begins with.
pub fn reads(text: &str, syntax: &Syntax, also: &[&str]) -> bool {
    let all = words(text, syntax);
    let Some((first, _)) = all.first() else { return true };
    if all.iter().any(|(w, _)| w == "/*!" || WRITES.contains(&&**w)) {
        return false;
    }
    if ENDS.contains(&&**first) {
        // Not a block of a procedure's language.
        return all.len() <= 8 && !all[..all.len() - 1].iter().any(|(w, _)| w == ";");
    }
    READS.contains(&&**first)
        || also.iter().any(|a| a.split_whitespace().next().is_some_and(|a| a.eq_ignore_ascii_case(first)))
}

/// What is asked about before it is run.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Danger {
    pub sql: String,
    pub why: &'static str,
}

/// Those of the statements that touch every row of a table, or lose one.
pub fn dangers(text: &str, syntax: &Syntax) -> Vec<Danger> {
    sql::statements_in(text, syntax)
        .into_iter()
        .filter_map(|s| {
            let one = &text[s];
            let all = words(one, syntax);
            let first = all.first().map_or("", |w| &*w.0);
            // Of one that begins with WITH, the word at the outside.
            let what = match first {
                "WITH" => all
                    .iter()
                    .find(|(w, d)| *d == 0 && matches!(&**w, "SELECT" | "UPDATE" | "DELETE" | "INSERT"))
                    .map_or("", |w| &*w.0),
                w => w,
            };
            let limited = all.iter().any(|(w, d)| *d == 0 && matches!(&**w, "WHERE" | "LIMIT" | "TOP"));
            let why = match what {
                "UPDATE" if !limited => "It has no WHERE: every row of the table is changed.",
                "DELETE" if !limited => "It has no WHERE: every row of the table is deleted.",
                "TRUNCATE" => "Every row of the table is deleted.",
                "DROP" => "What is dropped is gone, with what is in it.",
                _ => return None,
            };
            Some(Danger { sql: one.trim().into(), why })
        })
        .collect()
}

/// Has the server itself refuse to write in this session, where it can.
/// (nucleus minds it since 0.4.9; an older server takes it and does not.)
pub fn protect(s: &mut dyn Session) -> Result<(), Failure> {
    let sql = match s.caps().design.map(|d| d.kind) {
        Some(Db::Nucleus | Db::Postgres) => "SET default_transaction_read_only = on",
        Some(Db::Mysql | Db::Mariadb) => "SET SESSION TRANSACTION READ ONLY",
        _ => return Ok(()),
    };
    crate::design::texts(s, sql).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_only_reads() {
        let my = Db::Mysql.syntax();
        for s in [
            "SELECT 'DELETE', \"update\" FROM t -- DROP",
            "WITH a AS (SELECT 1) SELECT * FROM a",
            "(SELECT 1) UNION (SELECT 2)",
            "EXPLAIN ANALYZE SELECT 1",
            "BEGIN",
            "START TRANSACTION ISOLATION LEVEL SERIALIZABLE;",
            "ROLLBACK",
            "SHOW TABLES",
            "EXAMINE SELECT 1",
            "",
        ] {
            assert!(reads(s, &Syntax::default(), &["EXAMINE"]), "{s}");
        }
        for s in [
            "UPDATE t SET a = 1",
            "WITH a AS (DELETE FROM t RETURNING *) SELECT * FROM a",
            "EXPLAIN ANALYZE DELETE FROM t",
            "SELECT * INTO b FROM a",
            "SELECT 1 /*! INTO OUTFILE 'x' */",
            "BEGIN clean(1); END;",
            "CALL p()",
            "SET default_transaction_read_only = off",
            "DO $$ x $$",
            "SELECT * FROM t FOR UPDATE",
        ] {
            assert!(!reads(s, &my, &[]), "{s}");
        }
    }

    #[test]
    fn what_is_asked_about() {
        let d = |s: &str| dangers(s, &Syntax::default()).into_iter().map(|d| d.sql).collect::<Vec<_>>();
        assert_eq!(
            d(
                "UPDATE t SET a = (SELECT 1 WHERE true); UPDATE t SET a = 1 WHERE id = 1; DROP TABLE t; SELECT 1"
            ),
            ["UPDATE t SET a = (SELECT 1 WHERE true)", "DROP TABLE t"]
        );
        assert_eq!(
            d("WITH x AS (SELECT 1 WHERE true) DELETE FROM t"),
            ["WITH x AS (SELECT 1 WHERE true) DELETE FROM t"]
        );
        assert!(d("DELETE FROM t WHERE a; INSERT INTO t VALUES ('DROP')").is_empty());
    }
}
