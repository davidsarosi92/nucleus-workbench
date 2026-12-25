// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! A result as a file others read, page by page.

use std::fs::File;
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering::Relaxed;

use arrow_array::cast::AsArray;
use arrow_array::types::*;
use arrow_array::{Array, ArrayRef, RecordBatch, StringArray};
use arrow_schema::{DataType, Field, Schema, TimeUnit};
use encoding_rs::Encoding;
use rust_xlsxwriter::{ExcelDateTime, Format, Workbook, Worksheet, XlsxError};
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;

use crate::format;
use crate::known::Cloak;
use crate::sort::Progress;
use crate::store::{ColumnInfo, ResultSet};

/// Rows of an Excel sheet; the rest goes to further sheets.
const SHEET: u32 = 1_048_576;
/// Characters of an Excel cell.
const CELL: usize = 32_767;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Csv,
    Xlsx,
    Json,
    /// `INSERT`s.
    Sql,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Options {
    pub kind: Kind,
    /// The columns' names: a first row, JSON's keys, an `INSERT`'s list.
    pub header: bool,
    /// `utf-8`, `utf-8-bom`, `utf-16le`, or any name of the WHATWG's.
    pub encoding: String,
    /// `\r\n` instead of `\n`.
    pub crlf: bool,
    pub separator: String,
    pub quote: String,
    /// Every value quoted, not only those that need it.
    pub quote_all: bool,
    /// What NULL is written as.
    pub null: String,
    pub decimal_comma: bool,
    /// A JSON document a line instead of an array.
    pub json_lines: bool,
    /// The table of `INSERT`s, and whose SQL they are.
    pub table: String,
    pub dialect: crate::design::Kind,
    /// With `header`, the table is made first, if it is not there.
    pub create: bool,
    /// Which columns, in this order; `None`: all as they are.
    pub columns: Option<Vec<usize>>,
    /// Columns whose values are not told, by their place in the result.
    pub hide: Vec<usize>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            kind: Kind::Csv,
            header: true,
            encoding: "utf-8".into(),
            crlf: false,
            separator: ",".into(),
            quote: "\"".into(),
            quote_all: false,
            null: String::new(),
            decimal_comma: false,
            json_lines: false,
            table: "result".into(),
            dialect: crate::design::Kind::Postgres,
            create: true,
            columns: None,
            hide: Vec::new(),
        }
    }
}

#[derive(Debug, Default, Serialize)]
pub struct Written {
    pub rows: u64,
    pub bytes: u64,
    /// Characters the encoding has not, written as `?`.
    pub replaced: u64,
    pub sheets: u32,
}

/// Text in an encoding.
struct Encoded<W> {
    out: W,
    /// `None`: UTF-8; `Err`: UTF-16, which the encodings' library only reads.
    encoding: Option<Result<&'static Encoding, ()>>,
    bytes: u64,
    replaced: u64,
}

impl<W: Write> Encoded<W> {
    fn new(mut out: W, name: &str) -> Result<Self, String> {
        let mut bytes = 0;
        let mut start = |b: &[u8]| {
            bytes = b.len() as u64;
            out.write_all(b).map_err(|e| e.to_string())
        };
        let encoding = match name.to_ascii_lowercase().as_str() {
            "utf-8" => None,
            "utf-8-bom" => {
                start(b"\xef\xbb\xbf")?;
                None
            }
            "utf-16le" => {
                start(b"\xff\xfe")?;
                Some(Err(()))
            }
            n => {
                let e = Encoding::for_label(n.as_bytes()).ok_or(format!("no such encoding: {name}"))?;
                Some(Ok(e))
            }
        };
        Ok(Self { out, encoding, bytes, replaced: 0 })
    }

    fn text(&mut self, s: &str) -> io::Result<()> {
        let b: std::borrow::Cow<[u8]> = match self.encoding {
            None => s.as_bytes().into(),
            Some(_) if s.is_ascii() && self.encoding != Some(Err(())) => s.as_bytes().into(),
            Some(Err(())) => s.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<_>>().into(),
            Some(Ok(e)) => {
                let (b, _, lossy) = e.encode(s);
                if lossy {
                    // It would write HTML's `&#…;`.
                    let mut out = Vec::with_capacity(s.len());
                    for c in s.chars() {
                        let mut u = [0; 4];
                        let (b, _, lossy) = e.encode(c.encode_utf8(&mut u));
                        if lossy {
                            self.replaced += 1;
                            out.push(b'?');
                        } else {
                            out.extend_from_slice(&b);
                        }
                    }
                    out.into()
                } else {
                    b.into_owned().into()
                }
            }
        };
        self.bytes += b.len() as u64;
        self.out.write_all(&b)
    }
}

/// Rows of separated values.
struct Separated<'a> {
    o: &'a Options,
    newline: &'static str,
}

impl<'a> Separated<'a> {
    fn new(o: &'a Options) -> Result<Self, String> {
        let one = |s: &str| s.chars().count() == 1 && !s.contains(['\r', '\n']);
        if !one(&o.separator) || !(o.quote.is_empty() || one(&o.quote)) {
            return Err("the separator is one character, and so is the quote (or none)".into());
        }
        if o.separator == o.quote {
            return Err("the separator and the quote cannot be the same".into());
        }
        Ok(Self { o, newline: if o.crlf { "\r\n" } else { "\n" } })
    }

    fn value(&self, line: &mut String, v: Option<&str>) {
        let (o, null) = (self.o, v.is_none());
        let v = v.unwrap_or(&o.null);
        let special = v.contains(&o.separator[..])
            || v.contains(['\r', '\n'])
            || (!o.quote.is_empty() && v.contains(&o.quote[..]))
            // Else it would read as NULL.
            || (!null && v == o.null);
        if !o.quote.is_empty() && (special || (o.quote_all && !null)) {
            line.push_str(&o.quote);
            line.push_str(&v.replace(&o.quote[..], &o.quote.repeat(2)));
            line.push_str(&o.quote);
        } else if special {
            // With no quotes, what would break the row becomes a space.
            line.extend(v.chars().map(|c| {
                let breaks = c == '\r' || c == '\n' || self.o.separator.starts_with(c);
                if breaks { ' ' } else { c }
            }));
        } else {
            line.push_str(v);
        }
    }

    fn header(&self, line: &mut String, columns: &[ColumnInfo]) {
        for (i, c) in columns.iter().enumerate() {
            if i > 0 {
                line.push_str(&self.o.separator);
            }
            self.value(line, Some(&c.name));
        }
        line.push_str(self.newline);
    }

    fn row(&self, line: &mut String, b: &RecordBatch, r: usize, columns: &[ColumnInfo], cell: &mut String) {
        for (i, c) in columns.iter().enumerate() {
            if i > 0 {
                line.push_str(&self.o.separator);
            }
            let a = b.column(i);
            if a.is_null(r) {
                self.value(line, None);
                continue;
            }
            cell.clear();
            format::cell(cell, a, r, usize::MAX);
            if self.o.decimal_comma && c.numeric {
                *cell = cell.replace('.', ",");
            }
            self.value(line, Some(cell));
        }
        line.push_str(self.newline);
    }
}

fn separated(set: &View, o: &Options, out: impl Write, p: &Progress) -> Result<Written, String> {
    let s = Separated::new(o)?;
    let mut out = Encoded::new(out, &o.encoding)?;
    let (mut line, mut cell, mut w) = (String::new(), String::new(), Written::default());
    if o.header {
        s.header(&mut line, &set.columns);
    }
    let mut at = 0;
    while let Some(b) = set.batch(at)? {
        at += 1;
        for r in 0..b.num_rows() {
            s.row(&mut line, &b, r, &set.columns, &mut cell);
            if line.len() > 1 << 16 {
                out.text(&line).map_err(|e| e.to_string())?;
                line.clear();
            }
        }
        w.rows += b.num_rows() as u64;
        p.step(b.num_rows()).map_err(|e| e.to_string())?;
    }
    out.text(&line).and_then(|()| out.out.flush()).map_err(|e| e.to_string())?;
    (w.bytes, w.replaced) = (out.bytes, out.replaced);
    Ok(w)
}

fn is_json(c: &ColumnInfo) -> bool {
    matches!(c.type_name.to_ascii_lowercase().as_str(), "json" | "jsonb")
}

/// A result with the columns asked for, in their order.
struct View<'a> {
    set: &'a ResultSet,
    columns: Vec<ColumnInfo>,
    only: Option<&'a [usize]>,
    hide: Vec<bool>,
    cloak: Cloak,
}

impl<'a> View<'a> {
    fn new(set: &'a ResultSet, only: Option<&'a [usize]>, hide: &[usize]) -> Result<Self, String> {
        let mut columns = match only {
            None => set.columns.clone(),
            Some([]) => return Err("no column is chosen".into()),
            Some(o) => o
                .iter()
                .map(|&i| set.columns.get(i).cloned().ok_or("the result has other columns now"))
                .collect::<Result<_, _>>()?,
        };
        let hide: Vec<bool> = (0..columns.len()).map(|i| hide.contains(&only.map_or(i, |o| o[i]))).collect();
        for (c, _) in columns.iter_mut().zip(&hide).filter(|(_, h)| **h) {
            (c.type_name, c.numeric) = ("text".into(), false);
        }
        Ok(Self { set, columns, only, hide, cloak: Cloak::default() })
    }

    fn batch(&self, at: usize) -> Result<Option<RecordBatch>, String> {
        let b = match (self.set.batch(at).map_err(|e| e.to_string())?, self.only) {
            (Some(b), Some(o)) => b.project(o).map_err(|e| e.to_string())?,
            (Some(b), None) => b,
            (None, _) => return Ok(None),
        };
        if !self.hide.contains(&true) {
            return Ok(Some(b));
        }
        let mut cell = String::new();
        let mut fields = Vec::new();
        let mut arrays: Vec<ArrayRef> = Vec::new();
        for (i, hidden) in self.hide.iter().enumerate() {
            let a = b.column(i);
            if !hidden {
                fields.push(b.schema().field(i).clone());
                arrays.push(Arc::clone(a));
                continue;
            }
            let told = (0..a.len()).map(|r| {
                (!a.is_null(r)).then(|| {
                    cell.clear();
                    format::cell(&mut cell, a, r, usize::MAX);
                    self.cloak.cell(&cell)
                })
            });
            arrays.push(Arc::new(told.collect::<StringArray>()));
            fields.push(Field::new(b.schema().field(i).name(), DataType::Utf8, true));
        }
        RecordBatch::try_new(Arc::new(Schema::new(fields)), arrays).map(Some).map_err(|e| e.to_string())
    }
}

/// The columns' names, each once: of one name they would hide each other.
fn once(columns: &[ColumnInfo]) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for c in columns {
        let (mut name, mut n) = (c.name.clone(), 2);
        while names.contains(&name) {
            name = format!("{}_{n}", c.name);
            n += 1;
        }
        names.push(name);
    }
    names
}

fn inserts(set: &View, o: &Options, out: impl Write, p: &Progress) -> Result<Written, String> {
    use crate::script::{Inserts, column_name, table_name, type_in};
    if o.table.trim().is_empty() {
        return Err("the table needs a name".into());
    }
    let (kind, newline) = (o.dialect, if o.crlf { "\r\n" } else { "\n" });
    let (table, syntax) = (table_name(kind, &o.table), kind.syntax());
    let names: Vec<String> = once(&set.columns).iter().map(|n| column_name(&syntax, n)).collect();
    let mut out = Encoded::new(out, &o.encoding)?;
    let mut w = Written::default();
    if o.header && o.create {
        let guard = if kind.if_not_exists() { "IF NOT EXISTS " } else { "" };
        let columns: Vec<String> = names
            .iter()
            .zip(&set.columns)
            .map(|(n, c)| format!("  {n} {}", type_in(kind, &c.type_name)))
            .collect();
        let sep = format!(",{newline}");
        let sql = format!(
            "CREATE TABLE {guard}{table} ({newline}{}{newline});{newline}{newline}",
            columns.join(&sep)
        );
        out.text(&sql).map_err(|e| e.to_string())?;
    }
    let list = names.join(", ");
    let mut rows = Inserts::new(kind, &table, o.header.then_some(&*list), newline);
    let mut at = 0;
    while let Some(b) = set.batch(at)? {
        at += 1;
        for r in 0..b.num_rows() {
            rows.row(&set.columns, &b, r)?;
            if rows.sql.len() > 1 << 19 {
                out.text(&rows.take()).map_err(|e| e.to_string())?;
            }
        }
        w.rows += b.num_rows() as u64;
        p.step(b.num_rows()).map_err(|e| e.to_string())?;
    }
    rows.end();
    out.text(&rows.take()).and_then(|()| out.out.flush()).map_err(|e| e.to_string())?;
    (w.bytes, w.replaced) = (out.bytes, out.replaced);
    Ok(w)
}

fn json(set: &View, o: &Options, mut out: impl Write, p: &Progress) -> Result<Written, String> {
    let names: Vec<String> =
        once(&set.columns).iter().map(|n| serde_json::to_string(n).expect("a text")).collect();
    let (mut text, mut cell, mut w) = (String::new(), String::new(), Written::default());
    if !o.json_lines {
        text.push('[');
    }
    let mut at = 0;
    while let Some(b) = set.batch(at)? {
        at += 1;
        for r in 0..b.num_rows() {
            if !o.json_lines {
                text.push_str(if w.rows == 0 { "\n" } else { ",\n" });
            }
            w.rows += 1;
            for (i, c) in set.columns.iter().enumerate() {
                text.push(match i {
                    0 if o.header => '{',
                    0 => '[',
                    _ => ',',
                });
                if o.header {
                    text.push_str(&names[i]);
                    text.push(':');
                }
                let a = b.column(i);
                if a.is_null(r) {
                    text.push_str("null");
                    continue;
                }
                cell.clear();
                format::cell(&mut cell, a, r, usize::MAX);
                // As they are, digits and all; NaN and the like as texts.
                let raw = *a.data_type() == DataType::Boolean
                    || ((c.numeric || is_json(c)) && serde_json::from_str::<&RawValue>(&cell).is_ok());
                if raw {
                    text.extend(cell.chars().map(|c| if c == '\n' || c == '\r' { ' ' } else { c }));
                } else {
                    text.push_str(&serde_json::to_string(&cell).expect("a text"));
                }
            }
            text.push(if o.header { '}' } else { ']' });
            if o.json_lines {
                text.push('\n');
            }
            if text.len() > 1 << 16 {
                w.bytes += text.len() as u64;
                out.write_all(text.as_bytes()).map_err(|e| e.to_string())?;
                text.clear();
            }
        }
        p.step(b.num_rows()).map_err(|e| e.to_string())?;
    }
    if !o.json_lines {
        text.push_str("\n]\n");
    }
    w.bytes += text.len() as u64;
    out.write_all(text.as_bytes()).and_then(|()| out.flush()).map_err(|e| e.to_string())?;
    Ok(w)
}

struct Formats {
    head: Format,
    date: Format,
    time: Format,
    stamp: Format,
}

fn excel(
    s: &mut Worksheet,
    f: &Formats,
    at: (u32, u16),
    c: &ColumnInfo,
    a: &dyn Array,
    r: usize,
    text: &str,
) -> Result<(), XlsxError> {
    let (row, col) = at;
    let day = |us: i64| us.div_euclid(86_400_000_000);
    // Excel's days are from 1900 to 9999.
    let dated = |d: i64| (-25_567..=2_932_896).contains(&d);
    match a.data_type() {
        DataType::Boolean => s.write_boolean(row, col, a.as_boolean().value(r))?,
        DataType::Date32 if dated(a.as_primitive::<Date32Type>().value(r).into()) => {
            s.write_datetime_with_format(row, col, &ExcelDateTime::parse_from_str(text)?, &f.date)?
        }
        DataType::Timestamp(TimeUnit::Microsecond, _)
            if dated(day(a.as_primitive::<TimestampMicrosecondType>().value(r))) =>
        {
            let t = text.trim_end_matches("+00");
            // Excel keeps milliseconds.
            let t = t.find('.').map_or(t, |i| &t[..t.len().min(i + 4)]);
            s.write_datetime_with_format(row, col, &ExcelDateTime::parse_from_str(t)?, &f.stamp)?
        }
        DataType::Time64(_) => {
            let t = text.find('.').map_or(text, |i| &text[..text.len().min(i + 4)]);
            s.write_datetime_with_format(row, col, &ExcelDateTime::parse_from_str(t)?, &f.time)?
        }
        _ => {
            if c.numeric {
                // Excel counts to 15 digits: a longer number stays whole as a text.
                let plain = text.trim_start_matches('-');
                let plain = if plain.contains('.') {
                    plain.trim_end_matches('0').trim_end_matches('.')
                } else {
                    plain
                };
                let digits = plain.bytes().filter(u8::is_ascii_digit).skip_while(|&b| b == b'0').count();
                let float = matches!(a.data_type(), DataType::Float32 | DataType::Float64);
                if let Ok(n) = text.parse::<f64>()
                    && n.is_finite()
                    && (digits <= 15 || float)
                {
                    s.write_number(row, col, n)?;
                    return Ok(());
                }
            }
            if text.chars().count() > CELL {
                let cut: String = text.chars().take(CELL - 1).chain(['…']).collect();
                s.write_string(row, col, cut)?
            } else {
                s.write_string(row, col, text)?
            }
        }
    };
    Ok(())
}

fn xlsx(set: &View, o: &Options, path: &Path, p: &Progress) -> Result<Written, String> {
    let why = |e: XlsxError| e.to_string();
    if set.columns.len() > 16_384 {
        return Err("an Excel sheet has at most 16 384 columns".into());
    }
    let f = Formats {
        head: Format::new().set_bold(),
        date: Format::new().set_num_format("yyyy-mm-dd"),
        time: Format::new().set_num_format("hh:mm:ss"),
        stamp: Format::new().set_num_format("yyyy-mm-dd hh:mm:ss"),
    };
    let mut book = Workbook::new();
    let mut w = Written::default();
    if let Some(d) = path.parent() {
        // Beside the file itself, where its rows may be anyway.
        book.set_tempdir(d).map_err(why)?;
    }
    let (mut row, mut at, mut cell) = (SHEET, 0, String::new());
    let open = |book: &mut Workbook, w: &mut Written| -> Result<u32, XlsxError> {
        let s = book.add_worksheet_with_constant_memory()?;
        s.set_name(if w.sheets == 0 { "Result".into() } else { format!("Result {}", w.sheets + 1) })?;
        for (i, c) in set.columns.iter().enumerate() {
            let i = i as u16;
            let wide = c.type_name.to_ascii_lowercase().starts_with("timestamp");
            s.set_column_width(
                i,
                if wide { 19.0 } else { (c.name.chars().count() as f64 + 3.0).clamp(11.0, 40.0) },
            )?;
            if o.header {
                s.write_string_with_format(0, i, &c.name, &f.head)?;
            }
        }
        if o.header {
            s.set_freeze_panes(1, 0)?;
        }
        w.sheets += 1;
        Ok(o.header.into())
    };
    while let Some(b) = set.batch(at)? {
        at += 1;
        for r in 0..b.num_rows() {
            if row == SHEET {
                row = open(&mut book, &mut w).map_err(why)?;
            }
            let s = book.worksheet_from_index(w.sheets as usize - 1).map_err(why)?;
            for (i, c) in set.columns.iter().enumerate() {
                let a = b.column(i);
                if a.is_null(r) {
                    if !o.null.is_empty() {
                        s.write_string(row, i as u16, &o.null).map_err(why)?;
                    }
                    continue;
                }
                cell.clear();
                format::cell(&mut cell, a, r, usize::MAX);
                excel(s, &f, (row, i as u16), c, a, r, &cell).map_err(why)?;
            }
            row += 1;
        }
        w.rows += b.num_rows() as u64;
        p.step(b.num_rows()).map_err(|e| e.to_string())?;
    }
    if w.sheets == 0 {
        open(&mut book, &mut w).map_err(why)?;
    }
    book.save(path).map_err(why)?;
    w.bytes = std::fs::metadata(path).map_err(|e| e.to_string())?.len();
    Ok(w)
}

/// Writes `set` to `path`: first beside it, so a file is there whole or as
/// it was before.
pub fn export(set: &ResultSet, o: &Options, path: &Path, p: &Progress) -> Result<Written, String> {
    let set = &View::new(set, o.columns.as_deref(), &o.hide)?;
    p.of.store(set.set.usage().rows, Relaxed);
    let mut part = path.as_os_str().to_owned();
    part.push(format!(".{}.part", std::process::id()));
    let part = PathBuf::from(part);
    let file = || {
        File::create(&part)
            .map(|f| BufWriter::with_capacity(1 << 18, f))
            .map_err(|e| format!("{}: {e}", path.display()))
    };
    let r = match o.kind {
        Kind::Csv => file().and_then(|f| separated(set, o, f, p)),
        Kind::Json => file().and_then(|f| json(set, o, f, p)),
        Kind::Xlsx => xlsx(set, o, &part, p),
        Kind::Sql => file().and_then(|f| inserts(set, o, f, p)),
    };
    let r = r.and_then(|w| match std::fs::rename(&part, path) {
        Ok(()) => Ok(w),
        Err(e) => Err(format!("{}: {e}", path.display())),
    });
    if r.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    r
}

/// The result for the clipboard, as spreadsheets take it: tabs between
/// values. Refused, not cut, when over `most` bytes.
pub fn text(set: &ResultSet, header: bool, hide: &[usize], most: usize) -> Result<String, String> {
    let set = &View::new(set, None, hide)?;
    let o = Options { header, separator: "\t".into(), ..Options::default() };
    let s = Separated::new(&o)?;
    let (mut out, mut cell, mut at) = (String::new(), String::new(), 0);
    if header {
        s.header(&mut out, &set.columns);
    }
    while let Some(b) = set.batch(at)? {
        at += 1;
        for r in 0..b.num_rows() {
            s.row(&mut out, &b, r, &set.columns, &mut cell);
            if out.len() > most {
                return Err(format!(
                    "The result is over {} MB, too large for the clipboard. Export it to a file instead.",
                    most >> 20
                ));
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use arrow_array::{Date32Array, Int64Array, StringArray, TimestampMicrosecondArray};
    use arrow_schema::{Field, Schema};
    use std::sync::Arc;

    fn dir() -> PathBuf {
        let d = std::env::temp_dir().join(format!("wb-export-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn set() -> Arc<ResultSet> {
        let types = [
            ("id", DataType::Int64, "bigint", true),
            ("név", DataType::Utf8, "text", false),
            ("ár", DataType::Utf8, "numeric", true),
            ("nap", DataType::Date32, "date", false),
            ("mikor", DataType::Timestamp(TimeUnit::Microsecond, None), "timestamp", false),
            ("id", DataType::Utf8, "json", false),
        ];
        let schema = Arc::new(Schema::new(
            types.iter().map(|t| Field::new(t.0, t.1.clone(), true)).collect::<Vec<_>>(),
        ));
        let info = types
            .iter()
            .map(|t| ColumnInfo { name: t.0.into(), type_name: t.2.into(), numeric: t.3 })
            .collect();
        let s = ResultSet::new(schema.clone(), info, 1 << 20, dir().join("spill"));
        s.push(
            RecordBatch::try_new(
                schema,
                vec![
                    Arc::new(Int64Array::from(vec![1, 9_007_199_254_740_993])),
                    Arc::new(StringArray::from(vec![Some("Őz; \"kicsi\"\nés €"), None])),
                    Arc::new(StringArray::from(vec!["1234.50", "NaN"])),
                    Arc::new(Date32Array::from(vec![20_000, i32::MAX])),
                    Arc::new(TimestampMicrosecondArray::from(vec![1_700_000_000_123_456, 0])),
                    Arc::new(StringArray::from(vec!["{\"a\": 1}", "2"])),
                ],
            )
            .unwrap(),
        )
        .unwrap();
        s
    }

    fn file(name: &str, o: &Options) -> (Written, Vec<u8>) {
        let p = dir().join(name);
        let w = export(&set(), o, &p, &Progress::default()).unwrap();
        (w, std::fs::read(p).unwrap())
    }

    #[test]
    fn separated_values() {
        let (_, b) = file("a.csv", &Options::default());
        assert_eq!(
            String::from_utf8(b).unwrap(),
            "id,név,ár,nap,mikor,id\n\
             1,\"Őz; \"\"kicsi\"\"\nés €\",1234.50,2024-10-04,2023-11-14 22:13:20.123456,\"{\"\"a\"\": 1}\"\n\
             9007199254740993,,NaN,infinity,1970-01-01 00:00:00,2\n"
        );
        let o = Options {
            encoding: "iso-8859-2".into(),
            crlf: true,
            separator: ";".into(),
            quote: "'".into(),
            null: "NULL".into(),
            decimal_comma: true,
            header: false,
            ..Options::default()
        };
        let (w, b) = file("b.csv", &o);
        // ISO 8859-2 has Ő but no €.
        assert_eq!(w.replaced, 1);
        assert!(b.starts_with(b"1;'\xd5z; \"kicsi\"\n\xe9s ?';1234,50;"), "{}", String::from_utf8_lossy(&b));
        assert!(b.ends_with(b";2\r\n") && String::from_utf8_lossy(&b).contains(";NULL;NaN;"));
        let (_, b) = file("c.csv", &Options { encoding: "utf-16le".into(), ..Options::default() });
        assert!(b.starts_with(b"\xff\xfei\0d\0,\0n\0\xe9\0"));
        let bad = Options { separator: "\"".into(), ..Options::default() };
        assert!(export(&set(), &bad, &dir().join("bad.csv"), &Progress::default()).is_err());
        assert!(!dir().join("bad.csv").exists());
    }

    #[test]
    fn json_keeps_digits_and_every_column() {
        let (w, b) = file("a.json", &Options { kind: Kind::Json, ..Options::default() });
        assert_eq!(w.bytes, b.len() as u64);
        let text = String::from_utf8(b).unwrap();
        assert!(text.contains("\"id\":9007199254740993") && text.contains("\"ár\":1234.50"));
        let v: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(v[0]["id_2"]["a"], 1);
        assert_eq!((&v[1]["ár"], &v[1]["név"]), (&"NaN".into(), &serde_json::Value::Null));
        let (_, b) = file("b.json", &Options { kind: Kind::Json, json_lines: true, ..Options::default() });
        assert_eq!(String::from_utf8(b).unwrap().lines().count(), 2);
    }

    #[test]
    fn hidden_values() {
        // The id and the name, whatever place they are given.
        let o = Options { hide: vec![0, 1], columns: Some(vec![2, 1, 0]), ..Options::default() };
        for kind in [Kind::Csv, Kind::Json, Kind::Xlsx, Kind::Sql] {
            let (_, b) = file("hidden", &Options { kind, table: "t".into(), ..o.clone() });
            let t = String::from_utf8_lossy(&b);
            assert!(kind == Kind::Xlsx || t.contains("‹hidden ") && t.contains("1234.50"), "{t}");
            assert!(!t.contains("kicsi") && !t.contains("9007199254740993"), "{t}");
        }
        let t = text(&set(), false, &[1], 1 << 20).unwrap();
        assert!(t.starts_with("1\t‹hidden ") && !t.contains("kicsi"), "{t}");
    }

    #[test]
    fn some_columns_in_another_order() {
        let of = |kind, columns: &[usize]| Options {
            kind,
            columns: Some(columns.to_vec()),
            table: "t".into(),
            create: false,
            ..Options::default()
        };
        let text = |name: &str, o: &Options| String::from_utf8(file(name, o).1).unwrap();
        assert!(text("d.csv", &of(Kind::Csv, &[2, 0])).starts_with("ár,id\n1234.50,1\n"));
        assert!(text("d.json", &of(Kind::Json, &[2, 0])).contains(r#"{"ár":1234.50,"id":1}"#));
        assert!(
            text("d.sql", &of(Kind::Sql, &[2, 0]))
                .starts_with("INSERT INTO t (\"ár\", id) VALUES\n(1234.50, 1),")
        );
        file("d.xlsx", &of(Kind::Xlsx, &[2, 0]));
        for bad in [&[][..], &[99]] {
            assert!(
                export(&set(), &of(Kind::Csv, bad), &dir().join("bad.csv"), &Progress::default()).is_err()
            );
        }
    }

    #[test]
    fn rows_without_names() {
        let o = Options { kind: Kind::Json, header: false, ..Options::default() };
        let v: serde_json::Value = serde_json::from_slice(&file("c.json", &o).1).unwrap();
        assert_eq!((&v[0][0], &v[1][1]), (&1.into(), &serde_json::Value::Null));
    }

    #[test]
    fn statements() {
        use crate::design::Kind as Db;
        let sql = |dialect, header, create| {
            let o =
                Options { kind: Kind::Sql, header, create, dialect, table: "t".into(), ..Options::default() };
            String::from_utf8(file("a.sql", &o).1).unwrap()
        };
        let s = sql(Db::Postgres, true, true);
        assert!(
            s.starts_with("CREATE TABLE IF NOT EXISTS t (\n  id bigint,\n  \"név\" text,\n  \"ár\" numeric,"),
            "{s}"
        );
        assert!(s.contains("INSERT INTO t (id, \"név\", \"ár\", nap, mikor, id_2) VALUES\n(1, 'Őz; \"kicsi\"\nés €', 1234.50, '2024-10-04',"));
        assert!(
            s.ends_with("(9007199254740993, NULL, 'NaN', 'infinity', '1970-01-01 00:00:00', '2');\n"),
            "{s}"
        );
        let s = sql(Db::Mysql, false, true);
        assert!(s.starts_with("INSERT INTO t VALUES\n(1,"), "{s}");
        let s = sql(Db::Sqlserver, true, true);
        assert!(
            s.starts_with("CREATE TABLE t (")
                && s.contains("N'Őz")
                && s.contains("'2023-11-14T22:13:20.123456'"),
            "{s}"
        );
        let s = sql(Db::Oracle, true, false);
        assert_eq!(s.matches("INSERT INTO T (ID, ").count(), 2, "{s}");
        assert!(s.contains("DATE '2024-10-04', TIMESTAMP '2023"), "{s}");
    }

    #[test]
    fn a_workbook() {
        let (w, b) = file("a.xlsx", &Options { kind: Kind::Xlsx, ..Options::default() });
        assert_eq!((w.rows, w.sheets), (2, 1));
        assert!(b.starts_with(b"PK"));
    }

    #[test]
    fn the_clipboard() {
        let t = text(&set(), false, &[], 1 << 20).unwrap();
        assert!(t.starts_with("1\t\"Őz; \"\"kicsi\"\"\nés €\"\t1234.50\t"));
        assert!(text(&set(), true, &[], 1 << 20).unwrap().starts_with("id\tnév\t"));
        assert!(text(&set(), true, &[], 10).unwrap_err().contains("clipboard"));
    }
}
