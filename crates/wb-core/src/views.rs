// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! What each view reads from: told by the database where it keeps that,
//! else read from the view's own text; nothing where neither can be had.

use serde::Serialize;

use crate::complete;
use crate::design::{self, Kind, texts};
use crate::driver::{Catalog, Failure, Session, Txn};
use crate::sql::Syntax;

/// A view and one table (or view) it reads from. A schema is empty for the
/// one names are looked up in, as in the catalog.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct Reads {
    pub schema: String,
    pub view: String,
    pub of_schema: String,
    pub of: String,
}

enum Ask {
    /// View's schema, view, schema, table.
    Pairs(&'static str),
    /// View's schema, view, its text.
    Texts(&'static str),
}

fn question(kind: Kind, several: bool) -> Ask {
    match kind {
        Kind::Nucleus if several => Ask::Texts(
            "SELECT schema_name, name, definition FROM nc_catalog.definitions \
             WHERE kind IN ('view', 'materialized view')",
        ),
        Kind::Nucleus => Ask::Texts(
            "SELECT '', name, definition FROM nc_catalog.definitions WHERE kind IN ('view', 'materialized view')",
        ),
        Kind::Postgres => Ask::Pairs(
            "SELECT DISTINCT vn.nspname::text, v.relname::text, tn.nspname::text, t.relname::text \
             FROM pg_depend d JOIN pg_rewrite r ON r.oid = d.objid \
               JOIN pg_class v ON v.oid = r.ev_class JOIN pg_namespace vn ON vn.oid = v.relnamespace \
               JOIN pg_class t ON t.oid = d.refobjid JOIN pg_namespace tn ON tn.oid = t.relnamespace \
             WHERE d.classid = 'pg_rewrite'::regclass AND d.refclassid = 'pg_class'::regclass \
               AND v.relkind IN ('v', 'm') AND t.oid <> v.oid \
               AND vn.nspname NOT IN ('pg_catalog', 'information_schema')",
        ),
        Kind::Mysql => Ask::Pairs(
            "SELECT VIEW_SCHEMA, VIEW_NAME, TABLE_SCHEMA, TABLE_NAME FROM information_schema.VIEW_TABLE_USAGE \
             WHERE VIEW_SCHEMA = DATABASE()",
        ),
        Kind::Mariadb => Ask::Texts(
            "SELECT TABLE_SCHEMA, TABLE_NAME, VIEW_DEFINITION FROM information_schema.VIEWS \
             WHERE TABLE_SCHEMA = DATABASE()",
        ),
        Kind::Sqlserver => Ask::Pairs(
            "SELECT DISTINCT SCHEMA_NAME(v.schema_id), v.name, \
               COALESCE(NULLIF(d.referenced_schema_name, ''), SCHEMA_NAME(v.schema_id)), d.referenced_entity_name \
             FROM sys.sql_expression_dependencies d JOIN sys.views v ON v.object_id = d.referencing_id \
             WHERE d.referenced_database_name IS NULL",
        ),
        Kind::Oracle => Ask::Pairs(
            "SELECT owner, name, referenced_owner, referenced_name FROM all_dependencies \
             WHERE owner = SYS_CONTEXT('USERENV', 'CURRENT_SCHEMA') AND type IN ('VIEW', 'MATERIALIZED VIEW') \
               AND referenced_type IN ('TABLE', 'VIEW', 'MATERIALIZED VIEW') \
               AND NOT (referenced_owner = owner AND referenced_name = name)",
        ),
    }
}

/// Where a database that is not known here may keep its views' texts: as the
/// standard has it, and as SQLite does.
const ANYWHERE: [&str; 2] = [
    "SELECT table_schema, table_name, view_definition FROM information_schema.views",
    "SELECT '', name, sql FROM sqlite_master WHERE type = 'view'",
];

fn from_texts(rows: Vec<Vec<String>>, catalog: &Catalog, syntax: &Syntax) -> Vec<Vec<String>> {
    let mut out = Vec::new();
    for r in rows {
        let [schema, view, text] = &r[..] else { continue };
        for t in complete::tables_of(text, catalog, syntax) {
            // `CREATE VIEW v AS …` names itself.
            if t.name != *view {
                out.push(vec![schema.clone(), view.clone(), t.schema.clone(), t.name.clone()]);
            }
        }
    }
    out
}

/// Of every view of `catalog`; only between those that are in it.
pub fn reads(s: &mut dyn Session, catalog: &Catalog) -> Result<Vec<Reads>, Failure> {
    let caps = s.caps();
    let rows = match caps.design.map(|d| d.kind) {
        Some(kind) => match question(kind, design::several(s)) {
            Ask::Pairs(sql) => design::steady(s, kind, |s| texts(s, sql))?,
            Ask::Texts(sql) => from_texts(design::steady(s, kind, |s| texts(s, sql))?, catalog, &caps.syntax),
        },
        // A question it does not know could end the user's transaction.
        None if s.txn() != Txn::Idle => Vec::new(),
        None => {
            let mut rows = Vec::new();
            for sql in ANYWHERE {
                match texts(s, sql) {
                    Ok(r) => {
                        rows = r;
                        break;
                    }
                    Err(e) if e.lost => return Err(e),
                    Err(_) => {}
                }
            }
            from_texts(rows, catalog, &caps.syntax)
        }
    };
    let there = |schema: &str, name: &str| {
        let own = schema.is_empty() || schema == catalog.schema;
        catalog
            .tables
            .iter()
            .find(|t| t.name == name && if own { t.schema.is_empty() } else { t.schema == schema })
            .map(|t| (t.schema.clone(), t.name.clone()))
    };
    let mut out: Vec<Reads> = rows
        .iter()
        .filter_map(|r| {
            let [schema, view, of_schema, of] = &r[..] else { return None };
            let ((schema, view), (of_schema, of)) = (there(schema, view)?, there(of_schema, of)?);
            Some(Reads { schema, view, of_schema, of })
        })
        .collect();
    out.sort();
    out.dedup();
    Ok(out)
}
