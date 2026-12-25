// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! What the statements cost that were run from here, by the program's own
//! log: for the databases that keep no such list, and beside those that do.

use std::collections::HashMap;

use serde::Serialize;

use crate::home::Entry;
use crate::params::shape;
use crate::sql::Syntax;

/// Statements that differ in their values only, taken together.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Cost {
    /// As it was run the last time.
    pub query: String,
    pub calls: i64,
    pub errors: i64,
    pub mean_ms: f64,
    pub max_ms: i64,
    pub total_ms: i64,
    pub rows_returned: i64,
    pub last_call: String,
    /// When, and how long it took, the oldest first.
    pub runs: Vec<(String, i64)>,
}

/// Runs of one statement that are kept, the latest.
const RUNS: usize = 200;

/// Of [`crate::home::Home::entries`], the newest first; those that took the
/// most time first. Without a `connection`: of all.
pub fn costs(entries: &[Entry], connection: Option<&str>, syntax: &Syntax) -> Vec<Cost> {
    let mut all: Vec<Cost> = Vec::new();
    let mut places: HashMap<String, usize> = HashMap::new();
    for e in entries {
        if e.sql.trim().is_empty() || connection.is_some_and(|c| c != e.connection) {
            continue;
        }
        let place = *places.entry(shape(&e.sql, syntax)).or_insert_with(|| {
            all.push(Cost { query: e.sql.trim().into(), last_call: e.at.clone(), ..Cost::default() });
            all.len() - 1
        });
        let c = &mut all[place];
        c.calls += 1;
        if e.outcome == "failed" {
            c.errors += 1;
        }
        c.total_ms += e.ms;
        c.max_ms = c.max_ms.max(e.ms);
        c.rows_returned += e.rows;
        if c.runs.len() < RUNS {
            c.runs.push((e.at.clone(), e.ms));
        }
    }
    for c in &mut all {
        c.mean_ms = c.total_ms as f64 / c.calls as f64;
        c.runs.reverse();
    }
    all.sort_by_key(|c| -c.total_ms);
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn those_that_differ_in_values_are_one() {
        let e = |at: &str, connection: &str, sql: &str, ms, outcome: &str| Entry {
            at: at.into(),
            connection: connection.into(),
            outcome: outcome.into(),
            sql: sql.into(),
            message: String::new(),
            rows: 2,
            ms,
        };
        let log = [
            e("4", "shop", "SELECT * FROM t WHERE id = 7", 30, "done"),
            e("3", "shop", "SELECT  * FROM t\nWHERE id = 1", 10, "failed"),
            e("2", "other", "SELECT * FROM t WHERE id = 2", 500, "done"),
            e("1", "shop", "SELECT 'x'", 90, "done"),
            e("0", "shop", " ", 90, "done"),
        ];
        let of = costs(&log, Some("shop"), &Syntax::default());
        assert_eq!(of.len(), 2);
        assert_eq!((of[0].total_ms, of[0].calls), (90, 1));
        let two = &of[1];
        assert_eq!((two.query.as_str(), two.calls, two.errors), ("SELECT * FROM t WHERE id = 7", 2, 1));
        assert_eq!((two.mean_ms, two.max_ms, two.rows_returned), (20.0, 30, 4));
        assert_eq!(two.runs, [("3".to_string(), 10), ("4".to_string(), 30)]);
        let all = costs(&log, None, &Syntax::default());
        assert_eq!((all[0].total_ms, all[0].calls), (540, 3));
    }
}
