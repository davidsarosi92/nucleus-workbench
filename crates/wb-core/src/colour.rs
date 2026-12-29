// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! What each token of a script is, for the editor to colour: a table that is
//! there looks other than a name nobody knows.

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use crate::driver::{Catalog, Table};
use crate::sql::{Kind, Syntax, Token, tokens_in};

/// The app knows these by their number: new ones at the end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    /// Nothing known about it.
    Plain,
    Keyword,
    /// A keyword that changes or removes something.
    Change,
    /// `AND`, `NOT`, `IN`: between conditions.
    Logic,
    /// `NULL`, `TRUE`.
    Constant,
    Type,
    Function,
    /// One that is there, its alias, or a `WITH`'s name.
    Table,
    Column,
    Text,
    Number,
    Comment,
    Parameter,
    Symbol,
    /// A bracket with no other.
    Unpaired,
}

const KEYWORDS: &str = " ADD AFTER ALWAYS ANALYZE AS ASC AUTHORIZATION AUTO_INCREMENT BEFORE BEGIN BY CALL CASCADE \
    CASE CHECK CHECKPOINT CLUSTERED COLLATE COLUMN COMMENT COMMIT CONCURRENTLY CONFLICT CONNECT CONSTRAINT CONTINUE CREATE CROSS \
    CURRENT DATABASE DECLARE DEFAULT DEFERRABLE DESC DESCRIBE DISTINCT DO EACH ELSE ELSEIF ELSIF END ENGINE EXCEPT EXCEPTION \
    EXEC EXECUTE EXIT EXPLAIN EXTENSION FETCH FIRST FOLLOWING FOR FOREACH FOREIGN FROM FULL FUNCTION GENERATED GO GRANT \
    GROUP HAVING IDENTITY IF INCREMENT INDEX INNER INTERSECT INTO ISOLATION JOIN KEY LANGUAGE LAST LATERAL \
    LEFT LIMIT LOCK LOCKED LOOP MATCHED MATERIALIZED MINUS MODIFY NATURAL NEXT NO NOTHING NOWAIT NULLS OF OFFSET ON ONLY \
    ORDER OUTER OVER OWNER PARTITION PERFORM PIVOT POLICY PRECEDING PREPARE PRIMARY PRIOR PRIVILEGES PROCEDURE QUALIFY \
    RAISE RECURSIVE REFERENCES RENAME REPEATABLE REPLACE RESTART RESTRICT RETURN RETURNING RETURNS RIGHT ROLE \
    ROLLBACK ROW ROWS SAVEPOINT SCHEMA SELECT SEQUENCE SHARE SHOW SKIP SOME START TABLE TABLESAMPLE TEMP TEMPORARY THEN \
    TIES TO TOP TRANSACTION TRIGGER UNBOUNDED UNION UNIQUE USE USING VACUUM VALUES VIEW WHEN WHERE WHILE \
    WINDOW WITH WITHIN ";
const CHANGES: &str = " ALTER DELETE DROP INSERT MERGE REVOKE SET TRUNCATE UPDATE UPSERT ";
const LOGIC: &str = " ALL AND ANY BETWEEN EXISTS ILIKE IN IS LIKE NOT OR OVERLAPS REGEXP RLIKE SIMILAR XOR ";
const CONSTANTS: &str = " CURRENT_DATE CURRENT_TIME CURRENT_TIMESTAMP CURRENT_USER FALSE LOCALTIME \
    LOCALTIMESTAMP NULL SESSION_USER SYSDATE SYSTIMESTAMP TRUE UNKNOWN ";
const TYPES: &str = " ARRAY BIGINT BIGSERIAL BINARY BIT BLOB BOOL BOOLEAN BYTEA CHAR CHARACTER CLOB DATE DATETIME \
    DATETIME2 DATETIMEOFFSET DEC DECIMAL DOUBLE ENUM FLOAT FLOAT4 FLOAT8 INT INT2 INT4 INT8 INTEGER INTERVAL \
    JSON JSONB LONGTEXT MEDIUMINT MEDIUMTEXT MONEY NCHAR NCLOB NUMBER NUMERIC NVARCHAR NVARCHAR2 PRECISION \
    REAL SERIAL SMALLINT SMALLSERIAL TEXT TIME TIMESTAMP TIMESTAMPTZ TIMETZ TINYINT TINYTEXT UNIQUEIDENTIFIER \
    UUID VARBINARY VARCHAR VARCHAR2 VARYING VECTOR XML YEAR ZONE ";
/// Keywords that are functions as well, right before a bracket.
const BOTH: &str = " IF LEFT REPLACE RIGHT DATABASE SCHEMA TRUNCATE INSERT DATE TIME TIMESTAMP YEAR CHAR ";
/// Keywords that columns are called as well, without quotes.
const SOFT: &str = " AFTER BEFORE COMMENT DATABASE ENGINE EXTENSION FIRST FUNCTION IDENTITY INCREMENT INDEX \
    KEY LANGUAGE LAST LOCK LOCKED NEXT NOWAIT OWNER PARTITION POLICY PRIOR PRIVILEGES ROLE ROW ROWS SCHEMA \
    SEQUENCE SHARE SKIP START TEMP TRANSACTION TRIGGER VIEW ";
/// What comes after one of these is a table.
const BEFORE_TABLE: &str = " FROM INTO JOIN REFERENCES TABLE UPDATE ";

fn is(list: &str, upper: &str) -> bool {
    // Between spaces: a part of a word is none.
    !upper.is_empty()
        && list.match_indices(upper).any(|(i, _)| {
            let b = list.as_bytes();
            b[i - 1] == b' ' && b.get(i + upper.len()) == Some(&b' ')
        })
}

fn bare(s: &str) -> String {
    s.trim_matches(['"', '`', '[', ']']).to_lowercase()
}

/// The tokens of `sql` with what they are.
pub fn classes(sql: &str, catalog: &Catalog, syntax: &Syntax) -> Vec<(Class, Range<usize>)> {
    let tokens = tokens_in(sql, syntax);
    // Comments stand anywhere, and mean nothing to what is around them.
    let real: Vec<&Token> = tokens.iter().filter(|t| t.kind != Kind::Comment).collect();
    let name = |t: &Token| matches!(t.kind, Kind::Word | Kind::Quoted);
    let text = |i: usize| real.get(i).map_or("", |t| &sql[t.span.clone()]);
    let upper: Vec<String> = real
        .iter()
        .map(|t| if t.kind == Kind::Word { sql[t.span.clone()].to_ascii_uppercase() } else { String::new() })
        .collect();
    let up = |i: usize| upper.get(i).map_or("", String::as_str);
    let before = |i: usize, n: usize| i.checked_sub(n);

    let known: HashMap<String, &Table> = catalog.tables.iter().map(|t| (t.name.to_lowercase(), t)).collect();
    let schemas: HashSet<String> =
        catalog.tables.iter().map(|t| &t.schema).chain(&catalog.schemas).map(|s| s.to_lowercase()).collect();

    // First what the script calls tables, and which columns those have.
    // By its name here; without a table, its columns are not known.
    let mut tables: HashMap<String, Option<&Table>> = HashMap::new();
    let mut columns: HashSet<String> = HashSet::new();
    let mut place = vec![false; real.len()];
    let mut from = Vec::new(); // of each open bracket: whether a comma leads to another table
    let mut listed = false;
    for i in 0..real.len() {
        match text(i) {
            "(" => {
                from.push(listed);
                listed = false;
            }
            ")" => listed = from.pop().unwrap_or(false),
            ";" => (listed, from) = (false, Vec::new()),
            _ => {}
        }
        match up(i) {
            "FROM" => listed = true,
            "WHERE" | "GROUP" | "ORDER" | "HAVING" | "LIMIT" | "SELECT" | "SET" | "UNION" | "WINDOW" => {
                listed = false
            }
            _ => {}
        }
        // `WITH a AS (`, and the ones after it.
        if name(real[i])
            && up(i + 1) == "AS"
            && (text(i + 2) == "(" || is(" NOT MATERIALIZED ", up(i + 2)))
            && before(i, 1).is_some_and(|b| is(" WITH RECURSIVE ", up(b)) || text(b) == ",")
        {
            tables.insert(bare(text(i)), None);
            place[i] = true;
        }
        let Some(b) = before(i, 1) else { continue };
        let after = is(BEFORE_TABLE, up(b))
            // `FOR UPDATE`, `ON DELETE … SET`, `EXTRACT(year FROM x)` name none.
            && !(up(b) == "UPDATE" && before(b, 1).is_some_and(|p| is(" FOR ON DO KEY ", up(p))))
            && !(up(b) == "FROM" && before(b, 1).is_some_and(|p| up(p) == "DISTINCT"));
        let skipped = is(" ONLY EXISTS ", up(b)) && !up(i).is_empty();
        if !(after || skipped || text(b) == "," && listed)
            || !name(real[i])
            || is(" IF ONLY NOT EXISTS LATERAL SELECT SET ", up(i))
        {
            continue;
        }
        // `schema.table`: the last one is it.
        let mut at = i;
        while text(at + 1) == "." && real.get(at + 2).is_some_and(|t| name(t)) {
            at += 2;
        }
        if text(at + 1) == "(" && up(b) == "FROM" {
            continue; // a function that gives rows
        }
        let table = bare(text(at));
        // A `WITH`'s name hides a table's.
        let there =
            if tables.get(&table).is_some_and(Option::is_none) { None } else { known.get(&table).copied() };
        if let Some(t) = there {
            columns.extend(t.columns.iter().map(|c| c.name.to_lowercase()));
        }
        // One being made is as good as there.
        let made = up(b) == "TABLE" || skipped;
        if there.is_none() && !made && !tables.contains_key(&table) {
            continue;
        }
        tables.insert(table, there);
        for p in (i..=at).step_by(2) {
            place[p] = true;
        }
        let alias = if up(at + 1) == "AS" { at + 2 } else { at + 1 };
        if real.get(alias).is_some_and(|t| name(t))
            && [KEYWORDS, CHANGES, LOGIC].iter().all(|l| !is(l, up(alias)))
        {
            tables.insert(bare(text(alias)), there);
            place[alias] = true;
        }
    }

    let mut unpaired = HashSet::new();
    let mut open = Vec::new();
    for i in 0..real.len() {
        match text(i) {
            "(" => open.push(i),
            ")" => {
                if open.pop().is_none() {
                    unpaired.insert(i);
                }
            }
            // One left open does not spoil the statements after it.
            ";" => unpaired.extend(open.drain(..)),
            _ => {}
        }
    }
    unpaired.extend(open);

    let class = |i: usize| -> Class {
        let t = real[i];
        match t.kind {
            Kind::Text => return Class::Text,
            Kind::Number => return Class::Number,
            Kind::Comment => return Class::Comment,
            Kind::Parameter => return Class::Parameter,
            Kind::Symbol if unpaired.contains(&i) => return Class::Unpaired,
            Kind::Symbol => return Class::Symbol,
            Kind::Word | Kind::Quoted => {}
        }
        if place[i] {
            return Class::Table;
        }
        let (word, own) = (up(i), bare(text(i)));
        let call = text(i + 1) == "(";
        if before(i, 1).is_some_and(|b| text(b) == ".") {
            let of = before(i, 2).map(|b| bare(text(b))).unwrap_or_default();
            return if call {
                Class::Function
            } else if text(i + 1) == "." || schemas.contains(&of) && known.contains_key(&own) {
                Class::Table
            } else if match tables.get(&of).copied().unwrap_or_else(|| known.get(&of).copied()) {
                Some(t) => t.columns.iter().any(|c| c.name.eq_ignore_ascii_case(&own)),
                None => tables.contains_key(&of) || columns.contains(&own),
            } {
                Class::Column
            } else {
                Class::Plain
            };
        }
        if text(i + 1) == "."
            && (tables.contains_key(&own) || known.contains_key(&own) || schemas.contains(&own))
        {
            return Class::Table;
        }
        if call && is(BOTH, word) && !before(i, 1).is_some_and(|b| is(TYPES, up(b)) || up(b) == "OR") {
            return Class::Function;
        }
        // A column may be called as a type, or as a word that is not reserved:
        // `date`, but not in `DATE '2024-12-24'`, `x::date` or `PRIMARY KEY`.
        let mine = columns.contains(&own);
        let called = mine
            && !call
            && (is(TYPES, word) || is(SOFT, word))
            && real.get(i + 1).is_none_or(|n| n.kind != Kind::Text)
            && before(i, 1)
                .is_none_or(|b| text(b) != ":" && !is(" AS PRIMARY FOREIGN CREATE DROP ALTER ", up(b)));
        if t.kind == Kind::Word && !called {
            for (list, class) in [
                (CHANGES, Class::Change),
                (LOGIC, Class::Logic),
                (CONSTANTS, Class::Constant),
                (KEYWORDS, Class::Keyword),
            ] {
                if is(list, word) {
                    return class;
                }
            }
            if is(TYPES, word) {
                return Class::Type;
            }
        }
        if mine {
            return Class::Column;
        }
        if call {
            return Class::Function;
        }
        if tables.contains_key(&own) {
            return Class::Table;
        }
        // `id int`, as a table is made, and `… AS total`.
        let named = before(i, 1).is_some_and(|b| up(b) == "AS")
            || is(TYPES, up(i + 1))
                && before(i, 1).is_some_and(|b| matches!(text(b), "(" | ",") || up(b) == "COLUMN");
        if named || t.kind == Kind::Quoted { Class::Column } else { Class::Plain }
    };

    let mut i = 0;
    tokens
        .iter()
        .map(|t| {
            if t.kind == Kind::Comment {
                return (Class::Comment, t.span.clone());
            }
            i += 1;
            (class(i - 1), t.span.clone())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::driver::TableColumn;

    fn catalog() -> Catalog {
        let table = |name: &str, columns: &[&str]| Table {
            schema: "shop".into(),
            name: name.into(),
            kind: Default::default(),
            columns: columns
                .iter()
                .map(|c| TableColumn { name: (*c).into(), ..Default::default() })
                .collect(),
        };
        Catalog {
            tables: vec![
                table("customers", &["id", "name", "date", "Full Name"]),
                table("orders", &["id", "customer_id", "total"]),
            ],
            ..Default::default()
        }
    }

    /// The words of `sql` that are `class`.
    fn of(sql: &str, class: Class) -> Vec<&str> {
        classes(sql, &catalog(), &Syntax::default())
            .into_iter()
            .filter(|c| c.0 == class)
            .map(|c| &sql[c.1])
            .collect()
    }

    #[test]
    fn a_query() {
        let q = "SELECT c.name, count(*) AS n, coalesce(total, 0) -- all\n\
            FROM shop.customers c JOIN orders AS o ON o.customer_id = c.id\n\
            WHERE date IS NOT NULL AND nme LIKE 'x%' AND total > :least GROUP BY name";
        assert_eq!(of(q, Class::Table), ["c", "shop", "customers", "c", "orders", "o", "o", "c"]);
        assert_eq!(
            of(q, Class::Column),
            ["name", "n", "total", "customer_id", "id", "date", "total", "name"]
        );
        assert_eq!(of(q, Class::Function), ["count", "coalesce"]);
        assert_eq!(of(q, Class::Logic), ["IS", "NOT", "AND", "LIKE", "AND"]);
        assert_eq!(of(q, Class::Constant), ["NULL"]);
        // What is not there stays as it is.
        assert_eq!(of(q, Class::Plain), ["nme"]);
        let days = "SELECT date::date, DATE '2024-12-24' FROM customers";
        assert_eq!((of(days, Class::Column).len(), of(days, Class::Type).len()), (1, 2));
        assert_eq!(of("SELECT c.nme, c.name FROM customers c", Class::Plain), ["nme"]);
        assert_eq!(of("SELECT * FROM custmers x", Class::Plain), ["custmers", "x"]);
        assert_eq!(
            of(q, Class::Keyword),
            ["SELECT", "AS", "FROM", "JOIN", "AS", "ON", "WHERE", "GROUP", "BY"]
        );
    }

    #[test]
    fn every_keyword_offered_has_a_colour() {
        let lists = [KEYWORDS, CHANGES, LOGIC, CONSTANTS, TYPES, BOTH];
        let words = crate::complete::KEYWORDS.iter().filter(|k| !k.contains('(')).flat_map(|k| k.split(' '));
        let none: Vec<_> = words.filter(|w| !lists.iter().any(|l| is(l, w))).collect();
        assert!(none.is_empty(), "{none:?}");
    }

    #[test]
    fn changes_and_definitions() {
        let q = "CREATE TABLE IF NOT EXISTS stock (item int REFERENCES orders (id), since timestamp with time zone);\n\
            INSERT INTO stock (item) SELECT left(name, 1) FROM customers;\n\
            DELETE FROM stock; DROP TABLE stock";
        assert_eq!(of(q, Class::Table), ["stock", "orders", "stock", "customers", "stock", "stock"]);
        assert_eq!(of(q, Class::Change), ["INSERT", "DELETE", "DROP"]);
        assert_eq!(of(q, Class::Type), ["int", "timestamp", "time", "zone"]);
        assert_eq!(of(q, Class::Function), ["left"]);
        assert!(of(q, Class::Column).starts_with(&["item", "id", "since"]));
        assert_eq!(of("UPDATE orders SET total = 1 WHERE id = $1", Class::Change), ["UPDATE", "SET"]);
        assert_eq!(of("SELECT x::numeric(10,2), CAST(y AS date)", Class::Type), ["numeric", "date"]);
    }

    #[test]
    fn rows_locked() {
        let sql = "SELECT id FROM orders FOR NO KEY UPDATE OF orders SKIP LOCKED";
        assert_eq!(of(sql, Class::Table), ["orders", "orders"]);
        assert_eq!(of(sql, Class::Keyword), ["SELECT", "FROM", "FOR", "NO", "KEY", "OF", "SKIP", "LOCKED"]);
        assert_eq!(of("SELECT 1 FROM orders FOR SHARE NOWAIT", Class::Keyword)[3..], ["SHARE", "NOWAIT"]);
    }

    #[test]
    fn names_of_its_own() {
        let q = "WITH big AS (SELECT id FROM orders), more AS (SELECT 1) SELECT big.id FROM big, more m";
        assert_eq!(of(q, Class::Table), ["big", "orders", "more", "big", "big", "more", "m"]);
        assert_eq!(of("SELECT \"Full Name\" FROM customers", Class::Column), ["\"Full Name\""]);
        assert_eq!(of("SELECT * FROM generate_series(1, 3) g", Class::Function), ["generate_series"]);
    }

    #[test]
    fn brackets() {
        assert_eq!(of("SELECT (1 + (2)", Class::Unpaired), ["("]);
        assert_eq!(of("SELECT 1); SELECT (2)", Class::Unpaired), [")"]);
        assert!(of("SELECT ')' FROM (SELECT 1)", Class::Unpaired).is_empty());
    }

    /// Whatever is typed: no panic, and every token once.
    #[test]
    fn unfinished() {
        let q = "WITH a AS (SELECT c.\"é\", x. FROM shop.customers AS , b) UPDATE . SET ( ;; $1 'open";
        for end in (0..=q.len()).filter(|&i| q.is_char_boundary(i)) {
            let all = classes(&q[..end], &catalog(), &Syntax::default());
            assert_eq!(all.len(), tokens_in(&q[..end], &Syntax::default()).len());
        }
    }
}
