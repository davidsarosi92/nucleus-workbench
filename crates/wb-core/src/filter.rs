// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! The rows of a result that fit what is looked for, without asking the
//! server again: a page at a time, so memory stays bounded.

use std::io;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering::Relaxed;

use arrow_array::{Array, BooleanArray, RecordBatch};
use arrow_select::filter::filter_record_batch;
use serde::Deserialize;
use unicode_normalization::UnicodeNormalization;

use crate::format;
use crate::sort::{Progress, decimal};
use crate::store::ResultSet;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum How {
    Contains,
    Lacks,
    Is,
    IsNot,
    Starts,
    Over,
    Under,
    Null,
    NotNull,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Condition {
    /// `None`: any of them.
    pub column: Option<usize>,
    pub how: How,
    #[serde(default)]
    pub value: String,
}

/// Without case and accents.
fn fold(out: &mut String, s: &str) {
    out.clear();
    if s.is_ascii() {
        out.extend(s.bytes().map(|b| b.to_ascii_lowercase() as char));
    } else {
        let plain = s.nfd().filter(|c| !unicode_normalization::char::is_combining_mark(*c));
        out.extend(plain.flat_map(char::to_lowercase));
    }
}

fn number(s: &str) -> Option<Vec<u8>> {
    let s = s.trim();
    s.parse::<f64>().ok()?;
    let mut k = Vec::new();
    decimal(&mut k, s);
    Some(k)
}

struct Test {
    c: Condition,
    text: String,
    number: Option<Vec<u8>>,
}

impl Test {
    fn fits(
        &self,
        b: &RecordBatch,
        column: usize,
        numeric: bool,
        r: usize,
        cell: &mut (String, String),
    ) -> bool {
        let a = b.column(column);
        match self.c.how {
            How::Null => return a.is_null(r),
            How::NotNull => return !a.is_null(r),
            // What is not there is not it.
            _ if a.is_null(r) => return matches!(self.c.how, How::IsNot | How::Lacks),
            _ => {}
        }
        cell.0.clear();
        format::cell(&mut cell.0, a, r, usize::MAX);
        if numeric
            && matches!(self.c.how, How::Is | How::IsNot | How::Over | How::Under)
            && let (Some(want), Some(is)) = (&self.number, number(&cell.0))
        {
            return match self.c.how {
                How::Is => is == *want,
                How::IsNot => is != *want,
                How::Over => is > *want,
                _ => is < *want,
            };
        }
        fold(&mut cell.1, &cell.0);
        match self.c.how {
            How::Contains => cell.1.contains(&self.text),
            How::Lacks => !cell.1.contains(&self.text),
            How::Is => cell.1 == self.text,
            How::IsNot => cell.1 != self.text,
            How::Starts => cell.1.starts_with(&self.text),
            How::Over => *cell.1 > *self.text,
            How::Under => *cell.1 < *self.text,
            How::Null | How::NotNull => unreachable!("told above"),
        }
    }
}

/// The rows of `set` that meet all the conditions, in their order.
pub fn filtered(
    set: &ResultSet,
    conditions: &[Condition],
    budget: usize,
    spill: PathBuf,
    progress: &Progress,
) -> io::Result<Arc<ResultSet>> {
    let tests: Vec<Test> = conditions
        .iter()
        .map(|c| {
            let mut text = String::new();
            fold(&mut text, &c.value);
            Test { c: c.clone(), text, number: number(&c.value) }
        })
        .collect();
    if tests.iter().any(|t| t.c.column.is_some_and(|c| c >= set.columns.len())) {
        return Err(io::Error::other("no such column"));
    }
    let out = ResultSet::new(set.schema.clone(), set.columns.clone(), budget, spill);
    progress.of.store(set.usage().rows, Relaxed);
    let mut cell = (String::new(), String::new());
    let mut at = 0;
    while let Some(b) = set.batch(at)? {
        at += 1;
        let keep: BooleanArray = (0..b.num_rows())
            .map(|r| {
                Some(tests.iter().all(|t| match t.c.column {
                    Some(c) => t.fits(&b, c, set.columns[c].numeric, r, &mut cell),
                    None => (0..b.num_columns()).any(|c| t.fits(&b, c, set.columns[c].numeric, r, &mut cell)),
                }))
            })
            .collect();
        out.push(filter_record_batch(&b, &keep).map_err(io::Error::other)?)?;
        progress.step(b.num_rows())?;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::ColumnInfo;
    use arrow_array::{Int64Array, StringArray};
    use arrow_schema::{DataType, Field, Schema};

    #[test]
    fn rows_that_fit() {
        let schema = Arc::new(Schema::new(vec![
            Field::new("n", DataType::Int64, true),
            Field::new("t", DataType::Utf8, true),
        ]));
        let info = |n: &str, numeric| ColumnInfo { name: n.into(), type_name: String::new(), numeric };
        let path = |n: &str| std::env::temp_dir().join(format!("wb-filter-{}-{n}", std::process::id()));
        let set = ResultSet::new(schema.clone(), vec![info("n", true), info("t", false)], 1 << 20, path("a"));
        for part in
            [[(Some(5), Some("Árvíz")), (Some(10), None)], [(Some(-3), Some("arv")), (None, Some("5x"))]]
        {
            let n = Int64Array::from_iter(part.iter().map(|p| p.0));
            let t = StringArray::from_iter(part.iter().map(|p| p.1));
            set.push(RecordBatch::try_new(schema.clone(), vec![Arc::new(n), Arc::new(t)]).unwrap()).unwrap();
        }
        let count = |all: &[(Option<usize>, How, &str)]| {
            let all: Vec<_> =
                all.iter().map(|(c, h, v)| Condition { column: *c, how: *h, value: (*v).into() }).collect();
            filtered(&set, &all, 1 << 20, path("b"), &Progress::default()).unwrap().usage().rows
        };
        assert_eq!(count(&[(Some(1), How::Contains, "ARV")]), 2);
        assert_eq!(count(&[(None, How::Contains, "5")]), 2);
        assert_eq!(count(&[(Some(0), How::Over, "5")]), 1, "10 is over 5 as a number");
        assert_eq!(count(&[(Some(0), How::Under, "5.0")]), 1);
        assert_eq!(count(&[(Some(0), How::Is, "5.00")]), 1);
        assert_eq!(count(&[(Some(1), How::Null, "")]), 1);
        assert_eq!(count(&[(Some(1), How::IsNot, "arv")]), 3, "NULL is not it");
        assert_eq!(count(&[(Some(0), How::NotNull, ""), (Some(1), How::Starts, "ár")]), 2);
        assert!(
            filtered(
                &set,
                &[Condition { column: Some(9), how: How::Is, value: String::new() }],
                1,
                path("c"),
                &Progress::default()
            )
            .is_err()
        );
    }
}
