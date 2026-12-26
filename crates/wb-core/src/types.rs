// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! The types a column can have, as its database tells them: its own, and
//! those made in it.

use serde::{Deserialize, Serialize};

use crate::design::{Kind, texts};
use crate::driver::{Failure, Session};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Type {
    /// As it is written in a statement, without a length.
    pub name: String,
    /// Other names of it.
    pub also: Vec<String>,
    /// Made by somebody: what it is, such as an enum's values.
    pub own: Option<String>,
}

fn known(name: &str) -> Type {
    Type { name: name.into(), ..Type::default() }
}

/// Built in, and in no catalog: those of MySQL, and of Oracle for columns.
const MYSQL: &str = "bigint binary bit blob bool boolean char date datetime dec decimal double enum fixed float \
    geometry geometrycollection int integer json linestring longblob longtext mediumblob mediumint mediumtext \
    multilinestring multipoint multipolygon numeric point polygon real serial set smallint text time timestamp \
    tinyblob tinyint tinytext varbinary varchar year";
/// Those that came later, and with which version.
const MYSQL_SINCE: [(&str, (u32, u32)); 1] = [("vector", (9, 0))];
const MARIADB_SINCE: [(&str, (u32, u32)); 5] =
    [("inet6", (10, 5)), ("uuid", (10, 7)), ("inet4", (10, 10)), ("vector", (11, 7)), ("xmltype", (12, 3))];
const ORACLE: &str = "BFILE BINARY_DOUBLE BINARY_FLOAT BLOB BOOLEAN CHAR CLOB DATE DEC DECIMAL FLOAT INT INTEGER JSON \
    LONG NCHAR NCLOB NUMBER NUMERIC NVARCHAR2 RAW REAL ROWID SMALLINT TIMESTAMP UROWID VARCHAR VARCHAR2 VECTOR \
    XMLTYPE";

/// Names of several words, and what stands for a type without being one.
const MORE: [(&str, &[&str]); 6] = [
    ("double", &["double precision"]),
    ("character", &["character varying"]),
    ("national", &["national character", "national char", "national varchar", "national character varying"]),
    ("char", &["char varying"]),
    ("long", &["long raw", "long varchar"]),
    ("interval", &["interval year to month", "interval day to second"]),
];

/// Whatever the session's user can use, the usual ones first.
pub fn read(s: &mut dyn Session, kind: Kind) -> Result<Vec<Type>, Failure> {
    let mut all: Vec<Type> = match kind {
        Kind::Nucleus => {
            // One of another schema by both names.
            let enums = if crate::design::several(s) {
                "SELECT type, label, CASE WHEN schema_name IN (current_schema(), 'public') THEN '' ELSE schema_name END \
                 FROM nc_catalog.enums ORDER BY schema_name, type, position"
            } else {
                "SELECT type, label, '' FROM nc_catalog.enums ORDER BY type, position"
            };
            let enums = texts(s, enums)?;
            texts(
                s,
                "SELECT t.name, a FROM nc_catalog.types t LEFT JOIN LATERAL unnest(t.aliases) AS u(a) ON true ORDER BY t.name",
            )?
            .into_iter()
            .fold(Vec::new(), |mut all: Vec<Type>, r| {
                if all.last().is_none_or(|t| t.name != r[0]) {
                    all.push(known(&r[0]));
                }
                if let (Some(a), Some(t)) = (r.get(1).filter(|a| !a.is_empty()), all.last_mut()) {
                    t.also.push(a.clone());
                }
                all
            })
            .into_iter()
            .chain(enums.chunk_by(|a, b| a[0] == b[0] && a[2] == b[2]).map(|of| Type {
                name: if of[0][2].is_empty() {
                    named(&of[0][0])
                } else {
                    format!("{}.{}", named(&of[0][2]), named(&of[0][0]))
                },
                also: Vec::new(),
                own: Some(of.iter().map(|r| r[1].as_str()).collect::<Vec<_>>().join(", ")),
            }))
            .collect()
        }
        // A table's rows are a type as well, and an array of each: left out.
        Kind::Postgres => texts(
            s,
            "SELECT format_type(t.oid, NULL), t.typname::text, \
             CASE WHEN n.nspname = 'pg_catalog' THEN '' ELSE 'own' END, \
             coalesce((SELECT string_agg(e.enumlabel, ', ' ORDER BY e.enumsortorder) FROM pg_enum e \
              WHERE e.enumtypid = t.oid), CASE WHEN t.typtype = 'd' THEN format_type(t.typbasetype, t.typtypmod) END, \
              n.nspname::text) \
             FROM pg_type t JOIN pg_namespace n ON n.oid = t.typnamespace \
             LEFT JOIN pg_class c ON c.oid = t.typrelid \
             WHERE t.typtype <> 'p' AND (c.oid IS NULL OR c.relkind = 'c') AND n.nspname <> 'information_schema' \
             AND NOT EXISTS (SELECT 1 FROM pg_type e WHERE e.typarray = t.oid) \
             AND NOT (n.nspname = 'pg_catalog' AND (t.typname LIKE 'pg\\_%' OR t.typname LIKE 'reg%')) \
             ORDER BY 1",
        )?
        .into_iter()
        .map(|r| Type {
            also: if r[1] == r[0] { Vec::new() } else { vec![r[1].clone()] },
            own: (r[2] == "own").then(|| r[3].clone()),
            name: r[0].clone(),
        })
        .chain(
            // The grammar's, not the catalog's.
            ["int", "decimal", "dec", "float", "serial", "bigserial", "smallserial", "bit varying"].map(known),
        )
        .collect(),
        Kind::Mysql | Kind::Mariadb => {
            let version = texts(s, "SELECT version()")?.concat().concat();
            let mut n = version.split(|c: char| !c.is_ascii_digit()).map(|n| n.parse().unwrap_or(0));
            let now = (n.next().unwrap_or(0), n.next().unwrap_or(0));
            let since: &[_] = if kind == Kind::Mysql { &MYSQL_SINCE } else { &MARIADB_SINCE };
            let later = since.iter().filter(|(_, v)| now >= *v).map(|(t, _)| *t);
            MYSQL.split_whitespace().chain(later).map(known).collect()
        }
        Kind::Sqlserver => texts(
            s,
            "SELECT t.name, CASE WHEN t.is_user_defined = 1 THEN SCHEMA_NAME(t.schema_id) ELSE '' END, \
             coalesce(TYPE_NAME(t.system_type_id), '') FROM sys.types t WHERE t.is_table_type = 0 ORDER BY t.name",
        )?
        .into_iter()
        .map(|r| match r[1].as_str() {
            "" => known(&r[0]),
            schema => Type {
                name: r[0].clone(),
                also: vec![format!("{schema}.{}", r[0])],
                own: Some(r[2].clone()),
            },
        })
        .chain(["int", "integer", "dec", "character", "rowversion"].map(known))
        .collect(),
        Kind::Oracle => ORACLE
            .split_whitespace()
            .map(known)
            .chain(texts(s, "SELECT type_name, typecode FROM user_types ORDER BY type_name")?.into_iter().map(
                |r| Type { name: r[0].clone(), also: Vec::new(), own: Some(r[1].to_lowercase()) },
            ))
            .collect(),
    };
    for (first, more) in MORE {
        if let Some(t) =
            all.iter_mut().find(|t| t.name.eq_ignore_ascii_case(first) || t.also.iter().any(|a| a == first))
        {
            t.also.extend(more.iter().map(|m| m.to_string()));
        }
    }
    all.sort_by_key(|t| t.own.is_none());
    Ok(all)
}

/// Quoted where it has to be.
fn named(name: &str) -> String {
    let plain = name.chars().all(|c| c == '_' || c.is_ascii_lowercase() || c.is_ascii_digit());
    if plain && !name.starts_with(|c: char| c.is_ascii_digit()) {
        name.into()
    } else {
        format!("\"{}\"", name.replace('"', "\"\""))
    }
}

/// A type's name without what may be said about it: its length, that it is
/// an array, unsigned, with a time zone. In small letters, unquoted.
pub fn bare(typed: &str) -> String {
    let mut out = String::new();
    let (mut depth, mut quoted) = (0, false);
    for c in typed.trim().chars() {
        match c {
            '\'' | '"' => quoted = !quoted,
            '(' | '[' if !quoted => depth += 1,
            ')' | ']' if !quoted => depth -= 1,
            _ if depth > 0 => {}
            c if c.is_whitespace() => out.push(' '),
            c => out.extend(c.to_lowercase()),
        }
    }
    let words: Vec<&str> = out.split(' ').filter(|w| !w.is_empty()).collect();
    let mut n = words.len();
    for (i, w) in words.iter().enumerate().skip(1) {
        if matches!(
            *w,
            "unsigned"
                | "signed"
                | "zerofill"
                | "with"
                | "without"
                | "character"
                | "charset"
                | "collate"
                | "array"
        ) && !(words[0] == "national" && *w == "character")
        {
            n = i;
            break;
        }
    }
    words[..n].join(" ")
}

/// Whether the database has the type `typed` names, of `all` it has; what is
/// not a plain name is left to it.
pub fn is_one(all: &[Type], typed: &str) -> bool {
    let name = bare(typed);
    if name.is_empty() {
        return false;
    }
    let last = name.rsplit('.').next().unwrap_or(&name);
    all.iter().flat_map(|t| std::iter::once(&t.name).chain(&t.also)).any(|k| {
        let k = bare(k);
        k == name || k.rsplit('.').next() == Some(last)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_said_about_a_type_is_not_its_name() {
        for (typed, name) in [
            ("numeric(12, 2)", "numeric"),
            ("INTEGER[]", "integer"),
            ("int(10) unsigned zerofill", "int"),
            ("timestamp(3) with time zone", "timestamp"),
            ("Double  Precision", "double precision"),
            ("enum('a)','b')", "enum"),
            ("\"My type\"", "my type"),
            ("shop.mood", "shop.mood"),
            ("character varying(20)", "character varying"),
            ("national character varying(9)", "national character varying"),
            ("varchar(9) character set utf8mb4", "varchar"),
        ] {
            assert_eq!(bare(typed), name);
        }
        let all = [known("integer"), Type { name: "shop.mood".into(), ..Type::default() }];
        assert!(is_one(&all, "Integer[]") && is_one(&all, "mood") && is_one(&all, "shop.mood"));
        assert!(!is_one(&all, "intger") && !is_one(&all, "") && !is_one(&all, "(3)"));
    }
}
