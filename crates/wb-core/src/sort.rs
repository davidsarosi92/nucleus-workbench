// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! A result in another order, without asking the server again: sorted in
//! pieces that go to the disk, then merged, so memory stays bounded.

use std::cmp::Ordering;
use std::collections::BinaryHeap;
use std::collections::binary_heap::PeekMut;
use std::io;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};

use arrow_array::cast::AsArray;
use arrow_array::types::*;
use arrow_array::{Array, ArrayRef, RecordBatch};
use arrow_schema::DataType;
use arrow_select::interleave::interleave_record_batch;
use unicode_normalization::UnicodeNormalization;

use crate::format;
use crate::store::ResultSet;

/// Rows of a sorted piece, and of a page made.
const PIECE: usize = 1 << 18;
const PAGE: usize = 16_384;
/// Bytes of a piece: rows may be large.
const PIECE_BYTES: usize = 48 << 20;

/// How far a long work is, and the way to stop it.
#[derive(Default)]
pub struct Progress {
    pub done: AtomicU64,
    pub of: AtomicU64,
    pub stop: AtomicBool,
    /// What it is at.
    pub note: std::sync::Mutex<String>,
}

impl Progress {
    pub(crate) fn step(&self, n: usize) -> io::Result<()> {
        self.done.fetch_add(n as u64, Relaxed);
        if self.stop.load(Relaxed) { Err(io::Error::other("stopped")) } else { Ok(()) }
    }
}

/// Appends bytes that compare as the value does.
fn key(out: &mut Vec<u8>, a: &ArrayRef, row: usize, numeric: bool, text: &mut String) {
    let float = |f: f64| {
        let b = f.to_bits();
        // NaN last, as databases have it.
        if f.is_nan() {
            u64::MAX
        } else if b >> 63 == 1 {
            !b
        } else {
            b | 1 << 63
        }
    };
    let int = |n: i64| ((n as u64) ^ (1 << 63)).to_be_bytes();
    match a.data_type() {
        DataType::Boolean => out.push(a.as_boolean().value(row).into()),
        DataType::Int16 => out.extend(int(a.as_primitive::<Int16Type>().value(row).into())),
        DataType::Int32 => out.extend(int(a.as_primitive::<Int32Type>().value(row).into())),
        DataType::Int64 => out.extend(int(a.as_primitive::<Int64Type>().value(row))),
        DataType::Float32 => {
            out.extend(float(a.as_primitive::<Float32Type>().value(row).into()).to_be_bytes())
        }
        DataType::Float64 => out.extend(float(a.as_primitive::<Float64Type>().value(row)).to_be_bytes()),
        DataType::Date32 => out.extend(int(a.as_primitive::<Date32Type>().value(row).into())),
        DataType::Time64(_) => out.extend(int(a.as_primitive::<Time64MicrosecondType>().value(row))),
        DataType::Timestamp(..) => out.extend(int(a.as_primitive::<TimestampMicrosecondType>().value(row))),
        DataType::Utf8 if numeric => decimal(out, a.as_string::<i32>().value(row)),
        DataType::Utf8 => {
            // By letters first, whatever their case and accents; then as it is.
            let s = a.as_string::<i32>().value(row);
            if s.is_ascii() {
                out.extend(s.bytes().map(|b| b.to_ascii_lowercase()));
            } else {
                let plain = s.nfd().filter(|c| !unicode_normalization::char::is_combining_mark(*c));
                for c in plain.flat_map(char::to_lowercase) {
                    out.extend(c.encode_utf8(&mut [0; 4]).bytes());
                }
            }
            out.push(0);
            out.extend(s.bytes());
        }
        DataType::Binary => out.extend(a.as_binary::<i32>().value(row)),
        DataType::FixedSizeBinary(_) => out.extend(a.as_fixed_size_binary().value(row)),
        _ => {
            text.clear();
            format::cell(text, a, row, usize::MAX);
            out.extend(text.bytes());
        }
    }
}

/// A decimal of any length: its sign, its magnitude, its digits.
pub(crate) fn decimal(out: &mut Vec<u8>, s: &str) {
    let (negative, s) = match s.trim().strip_prefix('-') {
        Some(s) => (true, s),
        None => (false, s.trim().trim_start_matches('+')),
    };
    if s.eq_ignore_ascii_case("nan") {
        return out.push(4);
    }
    if s.to_ascii_lowercase().starts_with("inf") {
        return out.push(if negative { 0 } else { 3 });
    }
    let (s, exponent) = match s.find(['e', 'E']) {
        Some(i) => (&s[..i], s[i + 1..].parse::<i64>().unwrap_or(0)),
        None => (s, 0),
    };
    let (whole, part) = s.split_once('.').unwrap_or((s, ""));
    let digits = || whole.bytes().chain(part.bytes()).filter(u8::is_ascii_digit);
    let zeros = digits().take_while(|&b| b == b'0').count();
    if digits().count() == zeros {
        return out.extend([2, 0]);
    }
    let magnitude = whole.len() as i64 - zeros as i64 + exponent;
    let from = out.len() + 1;
    out.push(if negative { 1 } else { 2 });
    // Above zero's mark, whatever the magnitude.
    out.push(1);
    out.extend(((magnitude as u64) ^ (1 << 63)).to_be_bytes());
    out.extend(digits().skip(zeros));
    while out.last() == Some(&b'0') {
        out.pop();
    }
    out.push(0);
    if negative {
        out[from..].iter_mut().for_each(|b| *b = !*b);
    }
}

/// The keys of a batch's column, one after the other.
struct Keys {
    bytes: Vec<u8>,
    ends: Vec<usize>,
    column: ArrayRef,
}

impl Keys {
    fn of(b: &RecordBatch, column: usize, numeric: bool) -> Self {
        let a = b.column(column);
        let mut k = Self { bytes: Vec::new(), ends: Vec::with_capacity(a.len()), column: Arc::clone(a) };
        let mut text = String::new();
        for r in 0..a.len() {
            if !a.is_null(r) {
                key(&mut k.bytes, a, r, numeric, &mut text);
            }
            k.ends.push(k.bytes.len());
        }
        k
    }

    /// `None`: NULL.
    fn get(&self, r: usize) -> Option<&[u8]> {
        let from = if r == 0 { 0 } else { self.ends[r - 1] };
        (!self.column.is_null(r)).then(|| &self.bytes[from..self.ends[r]])
    }
}

/// NULLs are last in both directions.
fn compare(a: Option<&[u8]>, b: Option<&[u8]>, descending: bool) -> Ordering {
    match (a, b) {
        (Some(a), Some(b)) if descending => b.cmp(a),
        (Some(a), Some(b)) => a.cmp(b),
        (a, b) => b.is_some().cmp(&a.is_some()),
    }
}

/// The next row of a sorted piece.
struct Head {
    null: bool,
    key: Vec<u8>,
    piece: usize,
    descending: bool,
}

impl Head {
    fn set(&mut self, k: Option<&[u8]>) {
        self.null = k.is_none();
        self.key.clear();
        self.key.extend(k.unwrap_or_default());
    }
}

impl Ord for Head {
    fn cmp(&self, o: &Self) -> Ordering {
        let (a, b) = ((!self.null).then_some(&self.key[..]), (!o.null).then_some(&o.key[..]));
        // The heap gives its greatest: turned around. Equals keep their order.
        compare(b, a, self.descending).then(o.piece.cmp(&self.piece))
    }
}

impl PartialOrd for Head {
    fn partial_cmp(&self, o: &Self) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}

impl PartialEq for Head {
    fn eq(&self, o: &Self) -> bool {
        self.cmp(o).is_eq()
    }
}

impl Eq for Head {}

struct Piece {
    /// Its pages in the store of pieces.
    pages: std::ops::Range<usize>,
    /// The page being read, by its place among those `page` holds.
    at: usize,
    keys: Keys,
    row: usize,
}

/// `set` ordered by a column; equal rows keep their order.
pub fn sorted(
    set: &ResultSet,
    column: usize,
    descending: bool,
    budget: usize,
    spill: PathBuf,
    progress: &Progress,
) -> io::Result<Arc<ResultSet>> {
    let numeric = set.columns.get(column).ok_or_else(|| io::Error::other("no such column"))?.numeric;
    let empty = |budget| ResultSet::new(set.schema.clone(), set.columns.clone(), budget, spill.clone());
    let pick = |from: &[RecordBatch], rows: &[(usize, usize)]| {
        interleave_record_batch(&from.iter().collect::<Vec<_>>(), rows).map_err(io::Error::other)
    };
    progress.of.store(set.usage().rows * 2, Relaxed);

    let pieces = empty(budget / 2);
    let mut ranges: Vec<std::ops::Range<usize>> = Vec::new();
    let (mut next, mut pages) = (0, 0);
    loop {
        let (mut batches, mut rows, mut bytes) = (Vec::new(), 0, 0);
        while rows < PIECE && bytes < PIECE_BYTES {
            let Some(b) = set.batch(next)? else { break };
            next += 1;
            rows += b.num_rows();
            bytes += b.get_array_memory_size();
            batches.push(b);
        }
        if batches.is_empty() {
            break;
        }
        let keys: Vec<Keys> = batches.iter().map(|b| Keys::of(b, column, numeric)).collect();
        let mut order: Vec<(usize, usize)> =
            batches.iter().enumerate().flat_map(|(i, b)| (0..b.num_rows()).map(move |r| (i, r))).collect();
        order.sort_by(|a, b| compare(keys[a.0].get(a.1), keys[b.0].get(b.1), descending));
        let from = pages;
        for rows in order.chunks(PAGE) {
            pieces.push(pick(&batches, rows)?)?;
            pages += 1;
            progress.step(rows.len())?;
        }
        ranges.push(from..pages);
    }

    let out = empty(budget);
    let page = |at: usize| pieces.batch(at)?.ok_or_else(|| io::Error::other("a page is gone"));
    // The pages rows were taken from since the last page made.
    let mut held: Vec<RecordBatch> = Vec::new();
    let mut open = Vec::new();
    let mut heads = BinaryHeap::new();
    for (i, pages) in ranges.into_iter().enumerate() {
        let b = page(pages.start)?;
        let keys = Keys::of(&b, column, numeric);
        let mut h = Head { null: false, key: Vec::new(), piece: i, descending };
        h.set(keys.get(0));
        heads.push(h);
        open.push(Piece { pages: pages.start + 1..pages.end, at: held.len(), keys, row: 0 });
        held.push(b);
    }
    let mut rows = Vec::with_capacity(PAGE);
    loop {
        let Some(mut h) = heads.peek_mut() else { break };
        let p = &mut open[h.piece];
        rows.push((p.at, p.row));
        p.row += 1;
        let mut over = false;
        if p.row == p.keys.ends.len() {
            match p.pages.next() {
                Some(at) => {
                    let b = page(at)?;
                    p.keys = Keys::of(&b, column, numeric);
                    (p.at, p.row) = (held.len(), 0);
                    held.push(b);
                }
                None => over = true,
            }
        }
        if over {
            PeekMut::pop(h);
        } else {
            h.set(p.keys.get(p.row));
            drop(h);
        }
        if rows.len() == PAGE {
            out.push(pick(&held, &rows)?)?;
            progress.step(rows.len())?;
            rows.clear();
            // Those read to their end are let go.
            let old = std::mem::take(&mut held);
            for h in heads.iter() {
                let p = &mut open[h.piece];
                held.push(old[p.at].clone());
                p.at = held.len() - 1;
            }
        }
    }
    if !rows.is_empty() {
        out.push(pick(&held, &rows)?)?;
        progress.step(rows.len())?;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use arrow_array::{Int64Array, StringArray};
    use arrow_schema::{Field, Schema};

    use crate::store::ColumnInfo;

    fn spill(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("wb-sort-{name}-{}", std::process::id()))
    }

    fn column(set: &ResultSet, c: usize) -> Vec<Option<String>> {
        (0..set.usage().rows).map(|r| set.value(r, c).unwrap()).collect()
    }

    fn texts(values: &[Option<&str>], numeric: bool) -> Arc<ResultSet> {
        let schema = Arc::new(Schema::new(vec![Field::new("v", DataType::Utf8, true)]));
        let info = ColumnInfo { name: "v".into(), type_name: String::new(), numeric };
        let s = ResultSet::new(schema.clone(), vec![info], 1 << 20, spill("texts"));
        for v in values.chunks(3) {
            s.push(
                RecordBatch::try_new(schema.clone(), vec![Arc::new(StringArray::from(v.to_vec()))]).unwrap(),
            )
            .unwrap();
        }
        s
    }

    fn check(values: &[Option<&str>], numeric: bool) {
        let mut mixed = values.to_vec();
        mixed.reverse();
        mixed.rotate_left(2);
        let s = texts(&mixed, numeric);
        let of = |d| column(&sorted(&s, 0, d, 1 << 20, spill("out"), &Progress::default()).unwrap(), 0);
        let mut want: Vec<_> = values.iter().map(|v| v.map(str::to_string)).collect();
        assert_eq!(of(false), want);
        let nulls = values.iter().filter(|v| v.is_none()).count();
        let n = want.len() - nulls;
        want[..n].reverse();
        assert_eq!(of(true), want, "NULLs stay last");
    }

    #[test]
    fn numbers_by_value() {
        check(
            &[
                Some("-Infinity"),
                Some("-1e3"),
                Some("-120.5"),
                Some("-120.05"),
                Some("-0.5"),
                Some("-0.05"),
                Some("0"),
                Some("0.0009"),
                Some("0.01"),
                Some("9"),
                Some("10.0000000000000000"),
                Some("10.00000000000000000001"),
                Some("99999999999999999999999"),
                Some("Infinity"),
                Some("NaN"),
                None,
            ],
            true,
        );
    }

    #[test]
    fn texts_by_letters() {
        check(
            &[Some("Állat"), Some("alma"), Some("ananász"), Some("Eper"), Some("őz"), Some("zab"), None],
            false,
        );
    }

    #[test]
    fn a_large_result_within_its_budget() {
        let schema = Arc::new(Schema::new(vec![
            Field::new("k", DataType::Int64, true),
            Field::new("n", DataType::Int64, true),
        ]));
        let info = |n: &str| ColumnInfo { name: n.into(), type_name: String::new(), numeric: true };
        let budget = 2 << 20;
        let s = ResultSet::new(schema.clone(), vec![info("k"), info("n")], budget, spill("large"));
        let total: i64 = 700_000;
        for from in (0..total).step_by(10_000) {
            let n = from..(from + 10_000).min(total);
            let k = Int64Array::from_iter(n.clone().map(|i| (i % 101 != 0).then_some(i * 7919 % 1000 - 500)));
            s.push(
                RecordBatch::try_new(
                    schema.clone(),
                    vec![Arc::new(k), Arc::new(Int64Array::from_iter_values(n))],
                )
                .unwrap(),
            )
            .unwrap();
        }
        let p = Progress::default();
        let o = sorted(&s, 0, false, budget, spill("large-out"), &p).unwrap();
        assert_eq!(p.done.load(Relaxed), 2 * total as u64);
        assert!(o.usage().memory <= budget + (1 << 20));
        let (mut last, mut rows) = ((false, i64::MIN, -1), 0);
        let mut at = 0;
        while let Some(b) = o.batch(at).unwrap() {
            at += 1;
            let (k, n) = (b.column(0).as_primitive::<Int64Type>(), b.column(1).as_primitive::<Int64Type>());
            for r in 0..b.num_rows() {
                let this = (k.is_null(r), if k.is_null(r) { 0 } else { k.value(r) }, n.value(r));
                assert!(last < this, "{last:?} {this:?}");
                last = this;
                rows += 1;
            }
        }
        assert_eq!(rows, total);
        let p = Progress::default();
        p.stop.store(true, Relaxed);
        assert!(sorted(&s, 0, false, budget, spill("stopped"), &p).is_err());
    }
}
