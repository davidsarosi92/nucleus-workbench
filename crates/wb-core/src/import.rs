// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! Rows of a CSV, Excel or JSON file into a table: looked at first, then
//! read row by row, so the file may be of any size; all of it or none.

use std::fs::File;
use std::io::{BufRead, BufReader, Read};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::Ordering::Relaxed;

use arrow_array::{ArrayRef, RecordBatch, StringArray};
use arrow_schema::{DataType, Field, Schema};
use calamine::{Data, DataRef, Reader, Xlsx};
use encoding_rs::Encoding;
use serde::de::{DeserializeSeed, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;

use crate::design::{self, Column, Kind as Db, TableDesign};
use crate::driver::{Failure, Session, Txn};
use crate::edit;
use crate::migrate::{fold, run};
use crate::script;
use crate::sort::Progress;
use crate::store::ColumnInfo;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Csv,
    Xlsx,
    Json,
}

/// How the file is read; what is `None` is found out.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Options {
    pub kind: Option<Kind>,
    pub encoding: Option<String>,
    pub separator: Option<char>,
    /// What texts are in; a space: nothing.
    pub quote: Option<char>,
    /// The first row has the columns' names.
    pub header: Option<bool>,
    /// What stands for NULL beside nothing at all.
    pub null: String,
    /// `1.234,5` is a number.
    pub decimal_comma: Option<bool>,
    pub sheet: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Found {
    pub name: String,
    /// The type its values fit, as nucleus calls it.
    pub type_name: String,
    /// Some row has none.
    pub nulls: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct Look {
    /// As they were given or found out.
    pub options: Options,
    pub sheets: Vec<String>,
    pub columns: Vec<Found>,
    pub sample: Vec<Vec<Option<String>>>,
    /// Those looked at, and whether they are all.
    pub rows: u64,
    pub whole: bool,
}

/// A row's values; `None`: NULL.
type Row = Vec<Option<String>>;

/// Rows looked at to tell the columns and their types.
const LOOK: u64 = 100_000;

/// Hands on each row with its line; false: enough.
type Take<'a> = dyn FnMut(Row, u64) -> Result<bool, String> + 'a;

fn kind_of(path: &Path) -> Result<Kind, String> {
    let e = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    Ok(match &*e {
        "csv" | "tsv" | "txt" | "tab" => Kind::Csv,
        "xlsx" | "xlsm" => Kind::Xlsx,
        "json" | "jsonl" | "ndjson" => Kind::Json,
        "xls" | "ods" | "xlsb" => return Err("Save it as .xlsx or .csv first.".into()),
        _ => return Err("A .csv, .tsv, .xlsx, .json or .jsonl file can be imported.".into()),
    })
}

/// Reads a file's bytes as text, whatever it is encoded in.
struct Texts<R> {
    from: R,
    decoder: encoding_rs::Decoder,
    bytes: Vec<u8>,
    end: bool,
}

impl<R: Read> Texts<R> {
    fn next(&mut self, out: &mut String) -> Result<bool, String> {
        out.clear();
        if self.end {
            return Ok(false);
        }
        self.bytes.resize(1 << 16, 0);
        let n = self.from.read(&mut self.bytes).map_err(|e| e.to_string())?;
        self.end = n == 0;
        out.reserve(self.decoder.max_utf8_buffer_length(n).unwrap_or(n * 3 + 16));
        let (_, _, wrong) = self.decoder.decode_to_string(&self.bytes[..n], out, self.end);
        if wrong {
            let e = self.decoder.encoding().name();
            return Err(format!("The file is not {e}: choose another encoding."));
        }
        Ok(true)
    }
}

/// Reads CSV: a quote means something only where a value begins with it.
fn csv(path: &Path, o: &Options, p: &Progress, take: &mut Take) -> Result<bool, String> {
    let name = o.encoding.as_deref().unwrap_or("utf-8");
    let encoding = Encoding::for_label(name.as_bytes()).ok_or_else(|| format!("{name}: no such encoding"))?;
    let (separator, quote) = (o.separator.unwrap_or(','), o.quote.unwrap_or('"'));
    let from = Counted { from: File::open(path).map_err(|e| e.to_string())?, p };
    let mut texts = Texts { from, decoder: encoding.new_decoder(), bytes: Vec::new(), end: false };
    #[derive(PartialEq)]
    enum At {
        Begin,
        Plain,
        Quoted,
        /// After a quote inside quotes: the end, or one of two.
        Closing,
    }
    let (mut at, mut row, mut cell) = (At::Begin, Row::new(), String::new());
    let (mut line, mut began, mut opened, mut after_cr) = (1, 1, 0, false);
    let mut quoted = false;
    let mut chunk = String::new();
    let end = |cell: &mut String, quoted: &mut bool, row: &mut Row| {
        let v = std::mem::take(cell);
        let null = !std::mem::take(quoted) && (v.is_empty() || !o.null.is_empty() && v == o.null);
        row.push((!null).then_some(v));
    };
    while texts.next(&mut chunk)? {
        for c in chunk.chars() {
            let newline = c == '\n' || c == '\r';
            if c == '\r' || c == '\n' && !after_cr {
                line += 1;
            }
            let second = c == '\n' && std::mem::replace(&mut after_cr, c == '\r');
            match at {
                At::Quoted if c == quote => at = At::Closing,
                At::Quoted => cell.push(c),
                At::Closing if c == quote => {
                    cell.push(c);
                    at = At::Quoted;
                }
                At::Begin if c == quote && quote != ' ' => {
                    quoted = true;
                    opened = line;
                    at = At::Quoted;
                }
                _ if c == separator => {
                    end(&mut cell, &mut quoted, &mut row);
                    at = At::Begin;
                }
                // The second of `\r\n`.
                At::Begin if second && row.is_empty() => {}
                _ if newline => {
                    if !(row.is_empty() && cell.is_empty() && !quoted) {
                        end(&mut cell, &mut quoted, &mut row);
                        if !take(std::mem::take(&mut row), began)? {
                            return Ok(false);
                        }
                    }
                    began = line;
                    at = At::Begin;
                }
                _ => {
                    cell.push(c);
                    at = At::Plain;
                }
            }
        }
    }
    if at == At::Quoted {
        return Err(format!("The quote opened in line {opened} is never closed."));
    }
    if !(row.is_empty() && cell.is_empty() && !quoted) {
        end(&mut cell, &mut quoted, &mut row);
        return take(row, began);
    }
    Ok(true)
}

/// Tells the progress by the bytes read.
struct Counted<'a, R> {
    from: R,
    p: &'a Progress,
}

impl<R: Read> Read for Counted<'_, R> {
    fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
        let n = self.from.read(b)?;
        self.p.step(n)?;
        Ok(n)
    }
}

type Book = Xlsx<BufReader<File>>;

fn book(path: &Path) -> Result<Book, String> {
    calamine::open_workbook(path).map_err(|e: calamine::XlsxError| format!("Not a workbook: {e}"))
}

/// A cell as text: dates as SQL has them, whole numbers without a point.
fn excel(d: &DataRef) -> Option<String> {
    Some(match d {
        DataRef::Empty => return None,
        DataRef::String(s) => s.clone(),
        DataRef::SharedString(s) => (*s).into(),
        DataRef::Int(i) => i.to_string(),
        DataRef::Float(f) => format!("{f}"),
        DataRef::Bool(b) => b.to_string(),
        DataRef::DateTime(d) if d.is_duration() => {
            let s = (d.as_f64() * 86_400.0).round() as i64;
            format!("{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
        }
        DataRef::DateTime(d) => {
            let (y, mo, day, h, mi, s, ms) = d.to_ymd_hms_milli();
            let date = format!("{y:04}-{mo:02}-{day:02}");
            match (d.as_f64() < 1.0, h, mi, s, ms) {
                (true, ..) => format!("{h:02}:{mi:02}:{s:02}"),
                (_, 0, 0, 0, 0) => date,
                (_, _, _, _, 0) => format!("{date} {h:02}:{mi:02}:{s:02}"),
                _ => format!("{date} {h:02}:{mi:02}:{s:02}.{ms:03}"),
            }
        }
        DataRef::DateTimeIso(s) | DataRef::DurationIso(s) => s.replace('T', " "),
        // An error such as #N/A is no value.
        DataRef::Error(_) => return None,
        #[allow(unreachable_patterns)]
        other => Data::from(other.clone()).to_string(),
    })
}

fn xlsx(path: &Path, o: &Options, p: &Progress, take: &mut Take) -> Result<bool, String> {
    let mut b = book(path)?;
    let sheet = o.sheet.clone().or_else(|| b.sheet_names().first().cloned()).ok_or("It has no sheet.")?;
    let mut cells = b.worksheet_cells_reader(&sheet).map_err(|e| e.to_string())?;
    let size = cells.dimensions();
    let left = size.start.1;
    let (mut row, mut at) = (Row::new(), None::<u32>);
    let hand = |row: &mut Row, at: u32, take: &mut Take| -> Result<bool, String> {
        p.step(1).map_err(|e| e.to_string())?;
        let row = std::mem::take(row);
        if row.iter().all(Option::is_none) { Ok(true) } else { take(row, u64::from(at) + 1) }
    };
    while let Some(c) = cells.next_cell().map_err(|e| e.to_string())? {
        let (r, column) = c.get_position();
        if at.is_some_and(|a| a != r) && !hand(&mut row, at.unwrap_or(0), take)? {
            return Ok(false);
        }
        at = Some(r);
        let i = column.saturating_sub(left) as usize;
        let v = excel(c.get_value()).filter(|v| o.null.is_empty() || *v != o.null);
        if v.is_some() {
            if row.len() <= i {
                row.resize(i + 1, None);
            }
            row[i] = v;
        }
    }
    match at {
        Some(a) => hand(&mut row, a, take),
        None => Ok(true),
    }
}

/// One of JSON's rows: an object, or an array of values.
#[derive(Default)]
struct Thing(Vec<(Option<String>, Option<String>)>);

fn raw(v: &RawValue) -> Option<String> {
    match v.get().trim() {
        "null" => None,
        s if s.starts_with('"') => serde_json::from_str(s).ok(),
        s => Some(s.into()),
    }
}

impl<'de> Deserialize<'de> for Thing {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = Thing;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("an object or an array for each row")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut m: A) -> Result<Thing, A::Error> {
                let mut t = Thing::default();
                while let Some((k, v)) = m.next_entry::<String, Box<RawValue>>()? {
                    t.0.push((Some(k), raw(&v)));
                }
                Ok(t)
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut s: A) -> Result<Thing, A::Error> {
                let mut t = Thing::default();
                while let Some(v) = s.next_element::<Box<RawValue>>()? {
                    t.0.push((None, raw(&v)));
                }
                Ok(t)
            }
        }
        d.deserialize_any(V)
    }
}

/// `names` are the columns: with `grow` each new key is one more, else what
/// has no column is counted into `left`.
fn json(
    path: &Path,
    names: &mut Vec<String>,
    grow: bool,
    left: &mut u64,
    p: &Progress,
    take: &mut Take,
) -> Result<bool, String> {
    let from = Counted { from: File::open(path).map_err(|e| e.to_string())?, p };
    let mut from = BufReader::with_capacity(1 << 16, from);
    if from.fill_buf().map_err(|e| e.to_string())?.starts_with(b"\xEF\xBB\xBF") {
        from.consume(3);
    }
    let first = loop {
        match from.fill_buf().map_err(|e| e.to_string())?.first() {
            Some(b) if b.is_ascii_whitespace() => from.consume(1),
            b => break b.copied(),
        }
    };
    let mut n = 0;
    let mut one = |t: Thing| -> Result<bool, String> {
        n += 1;
        let mut row: Row = vec![None; names.len()];
        for (i, (k, v)) in t.0.into_iter().enumerate() {
            let k = k.unwrap_or_else(|| (i + 1).to_string());
            let at = match names.get(i) {
                Some(n) if *n == k => Some(i),
                _ => names.iter().position(|n| *n == k),
            };
            match at {
                Some(i) => row[i] = v,
                None if grow => {
                    names.push(k);
                    row.push(v);
                }
                None => *left += 1,
            }
        }
        take(row, n)
    };
    struct All<'a>(&'a mut dyn FnMut(Thing) -> Result<bool, String>, &'a mut Option<Result<bool, String>>);
    impl<'de> DeserializeSeed<'de> for All<'_> {
        type Value = ();
        fn deserialize<D: serde::Deserializer<'de>>(self, d: D) -> Result<(), D::Error> {
            d.deserialize_seq(self)
        }
    }
    impl<'de> Visitor<'de> for All<'_> {
        type Value = ();
        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("an array of rows")
        }
        fn visit_seq<A: SeqAccess<'de>>(self, mut s: A) -> Result<(), A::Error> {
            while let Some(t) = s.next_element::<Thing>()? {
                match (self.0)(t) {
                    Ok(true) => {}
                    r => {
                        *self.1 = Some(r);
                        return Err(serde::de::Error::custom("enough"));
                    }
                }
            }
            Ok(())
        }
    }
    let wrong = |e: serde_json::Error| format!("Not JSON that can be read as rows: {e}");
    if first == Some(b'[') {
        // An array of rows, or lines that are arrays: the second begins so too.
        let mut head = [0; 2];
        let b = from.fill_buf().map_err(|e| e.to_string())?;
        let mut inner = b.iter().filter(|b| !b.is_ascii_whitespace()).take(2);
        for h in &mut head {
            *h = inner.next().copied().unwrap_or(0);
        }
        let lines = head[1] != b'['
            && head[1] != b'{'
            && head[1] != b']'
            && path.extension().is_some_and(|e| e != "json");
        if !lines {
            let mut end = None;
            let r = All(&mut one, &mut end).deserialize(&mut serde_json::Deserializer::from_reader(from));
            return match (end, r) {
                (Some(r), _) => r,
                (None, r) => r.map(|()| true).map_err(wrong),
            };
        }
    }
    for t in serde_json::Deserializer::from_reader(from).into_iter::<Thing>() {
        if !one(t.map_err(wrong)?)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// What a column's values all are.
#[derive(Clone)]
struct Guess {
    seen: bool,
    nulls: bool,
    integer: bool,
    big: bool,
    number: bool,
    exponent: bool,
    boolean: bool,
    date: bool,
    moment: bool,
    zone: bool,
    uuid: bool,
}

/// `2026-01-31`, or with `/` or `.` between, and one at the end; as SQL.
fn date(s: &str) -> Option<String> {
    let s = s.trim().trim_end_matches('.');
    let mut parts = s.split(['-', '.', '/']);
    let (y, m, d) = (parts.next()?, parts.next()?.trim(), parts.next()?.trim());
    let digits = |s: &str, n: std::ops::RangeInclusive<usize>| {
        n.contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit())
    };
    if parts.next().is_some() || !digits(y, 4..=4) || !digits(m, 1..=2) || !digits(d, 1..=2) {
        return None;
    }
    let (mo, da): (u32, u32) = (m.parse().ok()?, d.parse().ok()?);
    ((1..=12).contains(&mo) && (1..=31).contains(&da)).then(|| format!("{y}-{mo:02}-{da:02}"))
}

/// A date and a time, as SQL has them, and whether it has a zone.
fn moment(s: &str) -> Option<(String, bool)> {
    let s = s.trim();
    let at = s.find('T').or_else(|| s.rfind(". ").map(|i| i + 1)).or_else(|| s.find(' '))?;
    let (day, time) = (date(&s[..at])?, s[at + 1..].trim());
    let cut = time.find(['Z', 'z', '+', '-']).unwrap_or(time.len());
    let (clock, zone) = (time[..cut].trim(), time[cut..].trim());
    let plain = !clock.is_empty()
        && clock.bytes().all(|b| b.is_ascii_digit() || b == b':' || b == b'.')
        && clock.split(':').count() >= 2
        && clock.split(':').take(2).all(|p| (1..=2).contains(&p.len()));
    let zone = match zone {
        "" => String::new(),
        "Z" | "z" => "+00".into(),
        z if z[1..].bytes().all(|b| b.is_ascii_digit() || b == b':') && z.len() > 2 => z.into(),
        _ => return None,
    };
    let clock = if clock.split(':').count() == 2 { format!("{clock}:00") } else { clock.into() };
    plain.then(|| (format!("{day} {clock}{zone}"), !zone.is_empty()))
}

/// A number as SQL has it: without spaces between thousands, with a point.
fn number(s: &str, comma: bool) -> Option<String> {
    let mut v: String = s.trim().chars().filter(|c| !matches!(c, '\u{a0}' | '\u{202f}' | ' ')).collect();
    if comma && v.contains(',') {
        v = v.replace('.', "").replacen(',', ".", 1);
    }
    let digits = v.trim_start_matches(['-', '+']);
    let fine = v.len() - digits.len() <= 1
        && digits.starts_with(|c: char| c.is_ascii_digit() || c == '.')
        && digits.bytes().any(|b| b.is_ascii_digit())
        && v.parse::<f64>().is_ok_and(f64::is_finite);
    fine.then_some(v)
}

impl Guess {
    const ANY: Self = Self {
        seen: false,
        nulls: false,
        integer: true,
        big: false,
        number: true,
        exponent: false,
        boolean: true,
        date: true,
        moment: true,
        zone: false,
        uuid: true,
    };

    fn see(&mut self, v: Option<&str>, comma: bool) {
        // An empty text is no number and no date, but does not rule them out.
        let Some(v) = v.filter(|v| !v.trim().is_empty()) else {
            self.nulls = true;
            return;
        };
        self.seen = true;
        if self.number {
            // 0123 is a code, not a number.
            let bare = v.trim().trim_start_matches('-');
            let code = bare.len() > 1 && bare.starts_with('0') && !bare[1..].starts_with(['.', ',']);
            match number(v, comma).filter(|_| !code && !v.trim().starts_with('+')) {
                Some(n) => {
                    self.integer &= n.parse::<i64>().is_ok();
                    self.big |= n.parse::<i64>().is_ok_and(|n| i32::try_from(n).is_err());
                    self.exponent |= n.contains(['e', 'E']);
                }
                None => self.number = false,
            }
        }
        self.boolean = self.boolean && matches!(&*v.trim().to_ascii_lowercase(), "true" | "false");
        self.date = self.date && date(v).is_some();
        if self.moment {
            match moment(v) {
                Some((_, z)) => self.zone |= z,
                None => self.moment = date(v).is_some(),
            }
        }
        self.uuid = self.uuid
            && v.len() == 36
            && v.bytes().enumerate().all(|(i, b)| match i {
                8 | 13 | 18 | 23 => b == b'-',
                _ => b.is_ascii_hexdigit(),
            });
    }

    fn name(&self) -> &'static str {
        match self {
            _ if !self.seen => "text",
            _ if self.boolean => "boolean",
            _ if self.number && self.integer => {
                if self.big {
                    "bigint"
                } else {
                    "integer"
                }
            }
            _ if self.number && self.exponent => "double precision",
            _ if self.number => "numeric",
            _ if self.date => "date",
            _ if self.moment && self.zone => "timestamptz",
            _ if self.moment => "timestamp",
            _ if self.uuid => "uuid",
            _ => "text",
        }
    }
}

/// How a CSV file seems to be written.
fn found_out(path: &Path, o: &mut Options) -> Result<(), String> {
    let mut b = vec![0; 1 << 18];
    let mut f = File::open(path).map_err(|e| e.to_string())?;
    let mut n = 0;
    while n < b.len() {
        match f.read(&mut b[n..]).map_err(|e| e.to_string())? {
            0 => break,
            k => n += k,
        }
    }
    b.truncate(n);
    let encoding = match o.encoding.as_deref().and_then(|e| Encoding::for_label(e.as_bytes())) {
        Some(e) => e,
        None => match Encoding::for_bom(&b) {
            Some((e, _)) => e,
            // Cut in the middle of a character, it is still UTF-8.
            None if std::str::from_utf8(&b).map_or_else(|e| e.error_len().is_none(), |_| true) => {
                encoding_rs::UTF_8
            }
            None => encoding_rs::WINDOWS_1250,
        },
    };
    o.encoding = Some(encoding.name().to_ascii_lowercase());
    let (text, ..) = encoding.decode(&b);
    if o.separator.is_none() {
        // The one of which the first lines have the same number, and the most.
        let lines: Vec<&str> = text.lines().filter(|l| !l.is_empty()).take(20).collect();
        let whole = &lines[..lines.len().saturating_sub(usize::from(lines.len() > 1 && n == b.capacity()))];
        let score = |s: char| {
            let mut quoted = false;
            let mut counts = whole.iter().map(|l| {
                l.chars()
                    .filter(|&c| {
                        quoted ^= c == '"';
                        c == s && !quoted
                    })
                    .count()
            });
            let first = counts.next().unwrap_or(0);
            let same = counts.filter(|&c| c == first).count();
            if first == 0 { (0, 0) } else { (same + 1, first) }
        };
        o.separator =
            [',', ';', '\t', '|'].into_iter().rev().max_by_key(|&s| score(s)).filter(|&s| score(s).0 > 0);
        o.separator.get_or_insert(',');
    }
    o.quote.get_or_insert('"');
    Ok(())
}

/// Each row in turn, without the names; `names`: JSON's columns.
fn rows(
    path: &Path,
    o: &Options,
    names: &mut Vec<String>,
    grow: bool,
    left: &mut u64,
    p: &Progress,
    take: &mut Take,
) -> Result<bool, String> {
    let mut first = o.header == Some(true);
    let mut below = |r: Row, n: u64| if std::mem::take(&mut first) { Ok(true) } else { take(r, n) };
    match o.kind.unwrap_or(Kind::Csv) {
        Kind::Csv => csv(path, o, p, &mut below),
        Kind::Xlsx => xlsx(path, o, p, &mut below),
        Kind::Json => json(path, names, grow, left, p, take),
    }
}

/// Tells what is in the file.
pub fn look(path: &Path, o: &Options, p: &Progress) -> Result<Look, String> {
    let mut o = o.clone();
    let kind = match o.kind {
        Some(k) => k,
        None => kind_of(path)?,
    };
    o.kind = Some(kind);
    let mut sheets = Vec::new();
    match kind {
        Kind::Csv => {
            found_out(path, &mut o)?;
            p.of.store(path.metadata().map_or(0, |m| m.len()), Relaxed);
        }
        Kind::Xlsx => {
            sheets = book(path)?.sheet_names().to_vec();
            if o.sheet.as_ref().is_none_or(|s| !sheets.contains(s)) {
                o.sheet = sheets.first().cloned();
            }
        }
        Kind::Json => p.of.store(path.metadata().map_or(0, |m| m.len()), Relaxed),
    }
    let mut names = Vec::new();
    // The first row is held back: it may be the names.
    let mut first: Option<Row> = None;
    let mut sample: Vec<Row> = Vec::new();
    let mut n = 0;
    let commas = [false, true].map(|c| o.decimal_comma.unwrap_or(c));
    let mut guesses: [Vec<Guess>; 2] = Default::default();
    let mut left = 0;
    let all = Options { header: Some(false), ..o.clone() };
    let whole = rows(path, &all, &mut names, true, &mut left, p, &mut |r, _| {
        if kind != Kind::Json && first.is_none() {
            first = Some(r);
            return Ok(true);
        }
        for (g, comma) in guesses.iter_mut().zip(commas) {
            if g.len() < r.len() {
                // Those before it had nothing here.
                g.resize(r.len(), Guess { nulls: n > 0, ..Guess::ANY });
            }
            for (i, g) in g.iter_mut().enumerate() {
                g.see(r.get(i).and_then(Option::as_deref), comma);
            }
        }
        if sample.len() < 50 {
            sample.push(r);
        }
        n += 1;
        Ok(n < LOOK)
    })?;
    // A comma in numbers, where that makes more columns numbers.
    let numbers = |g: &[Guess]| g.iter().filter(|g| g.seen && g.number).count();
    let comma = o.decimal_comma.unwrap_or_else(|| {
        kind == Kind::Csv && o.separator != Some(',') && numbers(&guesses[1]) > numbers(&guesses[0])
    });
    o.decimal_comma = Some(comma);
    let mut guesses = std::mem::take(&mut guesses[usize::from(comma)]);
    if let Some(f) = first {
        let of = |i: usize| f.get(i).and_then(Option::as_deref);
        let header = o.header.unwrap_or_else(|| {
            // Names are all there, all different, and no numbers.
            let texts: Vec<&str> = f.iter().flatten().map(|s| &**s).collect();
            let mut different = texts.clone();
            different.sort_unstable();
            different.dedup();
            texts.len() == f.len()
                && different.len() == f.len()
                && texts.iter().all(|t| number(t, comma).is_none() && date(t).is_none() && t.len() < 100)
        });
        o.header = Some(header);
        let width = guesses.len().max(f.len());
        guesses.resize(width, Guess { nulls: true, ..Guess::ANY });
        for (i, g) in guesses.iter_mut().enumerate() {
            let name = of(i).map(str::trim).filter(|s| header && !s.is_empty());
            let mut name = name.map_or_else(|| format!("column_{}", i + 1), str::to_string);
            while names.contains(&name) {
                name += "_2";
            }
            names.push(name);
            if !header {
                g.see(of(i), comma);
            }
        }
        if !header {
            sample.insert(0, f);
            n += 1;
        }
    } else {
        o.header = Some(kind == Kind::Json);
        guesses.resize(names.len(), Guess { nulls: true, ..Guess::ANY });
    }
    for r in &mut sample {
        r.resize(names.len(), None);
    }
    let columns = names
        .into_iter()
        .zip(&guesses)
        .map(|(name, g)| Found { name, type_name: g.name().into(), nulls: g.nulls || !g.seen })
        .collect();
    Ok(Look { options: o, sheets, columns, sample, rows: n, whole })
}

/// A column of the file and where its values go.
#[derive(Clone, Debug, Deserialize)]
pub struct Into {
    pub from: usize,
    pub name: String,
    /// For a new table: as nucleus calls it.
    #[serde(default)]
    pub type_name: String,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Plan {
    /// As the catalog has it; empty: the schema in use.
    #[serde(default)]
    pub schema: String,
    pub table: String,
    /// The table is made for it.
    pub new: bool,
    /// Its rows are deleted first.
    #[serde(default)]
    pub emptied: bool,
    pub columns: Vec<Into>,
    /// The file's columns, as [`look`] told them.
    pub names: Vec<String>,
    /// Columns of the new table's primary key.
    #[serde(default)]
    pub key: Vec<String>,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Report {
    pub rows: u64,
    pub notes: Vec<String>,
}

/// A value as the column's type wants it written.
fn value(ty: &str, v: String, comma: bool) -> Option<String> {
    let blank = v.trim().is_empty();
    match ty {
        "smallint" | "integer" | "bigint" | "real" | "double precision" | "numeric" => {
            if blank {
                None
            } else {
                Some(number(&v, comma).unwrap_or(v))
            }
        }
        "date" if blank => None,
        "date" => Some(date(&v).or_else(|| moment(&v).map(|m| m.0)).unwrap_or(v)),
        "timestamp" | "timestamptz" if blank => None,
        "timestamp" | "timestamptz" => {
            Some(moment(&v).map(|m| m.0).or_else(|| date(&v).map(|d| format!("{d} 00:00:00"))).unwrap_or(v))
        }
        "boolean" => match &*v.trim().to_lowercase() {
            "" => None,
            "1" | "t" | "y" | "yes" | "igen" | "i" | "on" => Some("true".into()),
            "0" | "f" | "n" | "no" | "nem" | "off" => Some("false".into()),
            _ => Some(v),
        },
        "uuid" | "json" | "jsonb" | "time" if blank => None,
        _ => Some(v),
    }
}

/// Rows sent at once.
const PAGE: usize = 2000;

struct Loader<'a> {
    s: &'a mut dyn Session,
    db: Db,
    table: String,
    list: String,
    infos: Vec<ColumnInfo>,
    /// Their types as nucleus calls them.
    types: Vec<String>,
    page: Vec<Vec<Option<String>>>,
    sql: String,
    held: usize,
    /// The first line of the page.
    line: u64,
    rows: u64,
}

impl Loader<'_> {
    fn add(&mut self, row: Vec<Option<String>>, line: u64) -> Result<(), String> {
        if self.held == 0 {
            self.line = line;
        }
        let syntax = self.db.syntax();
        let plain = matches!(self.db, Db::Nucleus | Db::Postgres);
        let mut all = Vec::with_capacity(if plain { 0 } else { row.len() });
        for (i, v) in row.iter().enumerate() {
            // Told here, with its place, not by the server.
            let l = edit::literal(self.db, &syntax, &self.infos[i].type_name, v.as_deref()).map_err(|e| {
                format!("Line {line}, {}: {e}: {}", self.infos[i].name, v.as_deref().unwrap_or("NULL"))
            })?;
            if !plain {
                all.push(l);
            }
        }
        if plain {
            self.page.resize(self.infos.len(), Vec::new());
            for (c, v) in self.page.iter_mut().zip(row) {
                c.push(v);
            }
            self.held += 1;
            return if self.held == PAGE { self.send() } else { Ok(()) };
        }
        let one = all.join(", ");
        let head = format!("INSERT INTO {} ({}) ", self.table, self.list);
        if self.db == Db::Oracle {
            // A long text cannot stand in a query beside short ones.
            if one.contains("TO_CLOB(") {
                self.send()?;
                self.line = line;
                self.sql = format!("{head}VALUES ({one})");
                self.held = 1;
                return self.send();
            }
            self.sql += &if self.held == 0 { head } else { " UNION ALL ".into() };
            self.sql += &format!("SELECT {one} FROM dual");
        } else {
            self.sql += &if self.held == 0 { format!("{head}VALUES ") } else { ", ".into() };
            self.sql += &format!("({one})");
        }
        self.held += 1;
        let most = if self.db == Db::Oracle { 60 } else { 500 };
        if self.held == most || self.sql.len() > 1 << 18 { self.send() } else { Ok(()) }
    }

    fn send(&mut self) -> Result<(), String> {
        if self.held == 0 {
            return Ok(());
        }
        let r = if self.sql.is_empty() {
            let columns: Vec<ArrayRef> = self
                .page
                .iter_mut()
                .map(|c| Arc::new(StringArray::from(std::mem::take(c))) as ArrayRef)
                .collect();
            let fields: Vec<Field> =
                self.infos.iter().map(|c| Field::new(&c.name, DataType::Utf8, true)).collect();
            RecordBatch::try_new(Arc::new(Schema::new(fields)), columns)
                .map_err(|e| Failure::new(e.to_string()))
                .and_then(|b| self.s.load(&self.table, &self.list, &self.infos, &b))
        } else {
            run(self.s, &std::mem::take(&mut self.sql)).map(|_| ())
        };
        self.rows += self.held as u64;
        self.held = 0;
        r.map_err(|e| format!("In the rows from line {}: {}", self.line, e.message))
    }
}

/// Reads the file into the table: all of it, or nothing.
pub fn load(
    s: &mut dyn Session,
    path: &Path,
    o: &Options,
    plan: &Plan,
    p: &Progress,
) -> Result<Report, Failure> {
    let db = s.caps().design.map(|d| d.kind).ok_or_else(|| {
        Failure::new("rows can be imported into nucleus, PostgreSQL, MySQL, MariaDB, SQL Server and Oracle")
    })?;
    if plan.columns.is_empty() {
        return Err(Failure::new("no column is chosen"));
    }
    if o.kind != Some(Kind::Xlsx) {
        p.of.store(path.metadata().map_or(0, |m| m.len()), Relaxed);
    }
    let syntax = db.syntax();
    let catalog = s.catalog()?;
    let there = catalog.tables.iter().find(|t| t.schema == plan.schema && t.name == plan.table);
    let own = |n: &str| fold(n, &syntax);
    let mut infos = Vec::new();
    let design = plan.new.then(|| TableDesign {
        name: own(&plan.table),
        columns: plan
            .columns
            .iter()
            .map(|c| Column {
                name: own(&c.name),
                type_name: script::type_in(db, &c.type_name),
                nullable: !plan.key.contains(&c.name),
                ..Column::default()
            })
            .collect(),
        key: plan.key.iter().map(|k| own(k)).collect(),
        ..TableDesign::default()
    });
    let info = |name: String, type_name: String| ColumnInfo { name, type_name, numeric: false };
    match (&design, there) {
        (Some(d), None) => {
            // A text that is a key needs a length on some.
            let mut d = d.clone();
            for c in d.columns.iter_mut().filter(|c| d.key.contains(&c.name)) {
                c.type_name = match &*c.type_name {
                    "longtext" => "varchar(255)".into(),
                    "nvarchar(max)" => "nvarchar(255)".into(),
                    "CLOB" => "VARCHAR2(255 CHAR)".into(),
                    _ => continue,
                };
            }
            infos.extend(d.columns.iter().map(|c| info(c.name.clone(), c.type_name.clone())));
            return pour(s, path, o, plan, p, db, &d.name.clone(), Some(&d), infos);
        }
        (Some(d), Some(_)) => return Err(Failure::new(format!("{} is there already", d.name))),
        (None, None) => return Err(Failure::new(format!("{} is not there any more", plan.table))),
        (None, Some(t)) => {
            for c in &plan.columns {
                let of = t
                    .columns
                    .iter()
                    .find(|x| x.name == c.name)
                    .ok_or_else(|| Failure::new(format!("{} has no column {}", t.name, c.name)))?;
                infos.push(info(of.name.clone(), of.type_name.clone()));
            }
        }
    }
    pour(s, path, o, plan, p, db, &plan.table, None, infos)
}

#[allow(clippy::too_many_arguments)]
fn pour(
    s: &mut dyn Session,
    path: &Path,
    o: &Options,
    plan: &Plan,
    p: &Progress,
    db: Db,
    name: &str,
    make: Option<&TableDesign>,
    infos: Vec<ColumnInfo>,
) -> Result<Report, Failure> {
    let syntax = db.syntax();
    let table = syntax.path(&plan.schema, name);
    let begin = if db == Db::Sqlserver { "BEGIN TRANSACTION" } else { "BEGIN" };
    // Where a table made ends a transaction, it is made before it.
    let apart = matches!(db, Db::Mysql | Db::Mariadb | Db::Oracle);
    if !apart {
        run(s, begin)?;
    }
    let mut made = false;
    let mut report = Report::default();
    let mut all = |s: &mut dyn Session| -> Result<(), Failure> {
        if let Some(d) = make {
            for sql in design::script(db, &syntax, &[], None, Some(d)).map_err(Failure::new)?.statements {
                run(s, &sql)?;
                made = true;
            }
        }
        if apart {
            run(s, begin)?;
        }
        if plan.emptied {
            run(s, &format!("DELETE FROM {table}"))?;
        }
        let numbered = if db == Db::Sqlserver && make.is_none() {
            let sql = format!(
                "SELECT count(*) FROM sys.identity_columns WHERE object_id = OBJECT_ID(N'{}') AND name IN ({})",
                table.replace('\'', "''"),
                infos
                    .iter()
                    .map(|c| format!("N'{}'", c.name.replace('\'', "''")))
                    .collect::<Vec<_>>()
                    .join(", ")
            );
            run(s, &sql)?.unwrap_or(0) > 0
        } else {
            false
        };
        if numbered {
            run(s, &format!("SET IDENTITY_INSERT {table} ON"))?;
        }
        let types: Vec<String> = infos
            .iter()
            .map(|c| {
                let (t, _) = crate::migrate::type_for(&c.type_name, Db::Nucleus);
                t.split('(').next().unwrap_or("").trim().to_string()
            })
            .collect();
        let mut l = Loader {
            s,
            db,
            list: infos.iter().map(|c| syntax.name(&c.name)).collect::<Vec<_>>().join(", "),
            table: table.clone(),
            infos: infos.clone(),
            types,
            page: Vec::new(),
            sql: String::new(),
            held: 0,
            line: 0,
            rows: 0,
        };
        let (mut names, mut left) = (plan.names.clone(), 0);
        let comma = o.decimal_comma == Some(true);
        let mut longer = 0;
        rows(path, o, &mut names, false, &mut left, p, &mut |mut r, n| {
            longer += u64::from(r.len() > plan.names.len());
            let row = plan
                .columns
                .iter()
                .zip(&l.types)
                .map(|(c, ty)| r.get_mut(c.from).and_then(Option::take).and_then(|v| value(ty, v, comma)))
                .collect();
            l.add(row, n).map(|()| true)
        })
        .and_then(|_| l.send())
        .map_err(Failure::new)?;
        report.rows = l.rows;
        if longer + left > 0 {
            report.notes.push(format!(
                "{} had more in them than the first {LOOK} rows let expect: that is left out",
                if longer > 0 { format!("{longer} rows") } else { format!("some rows ({left} values)") }
            ));
        }
        if numbered {
            run(s, &format!("SET IDENTITY_INSERT {table} OFF"))?;
        }
        run(s, "COMMIT").map(|_| ())
    };
    match all(s) {
        Ok(()) => Ok(report),
        Err(mut e) => {
            if !e.lost && s.txn() != Txn::Idle {
                let _ = run(s, "ROLLBACK");
            }
            if made && apart && !e.lost {
                let _ = run(s, &format!("DROP TABLE {table}"));
            }
            if !e.lost {
                e.message += "\n\nNothing was imported.";
            }
            Err(e)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(name: &str, bytes: &[u8], o: Options) -> Result<Look, String> {
        let dir = std::env::temp_dir().join(format!("wb-import-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(name);
        std::fs::write(&path, bytes).unwrap();
        let r = look(&path, &o, &Progress::default());
        let _ = std::fs::remove_dir_all(dir);
        r
    }

    fn types(l: &Look) -> Vec<&str> {
        l.columns.iter().map(|c| &*c.type_name).collect()
    }

    #[test]
    fn a_csv_found_out() {
        let l = read(
            "a.csv",
            b"id;n\xE9v;\xE1r;kelt;k\xF3d\r\n1;\"a;\"\"b\"\"\r\nc\";1 234,5;2026.01.31.;007\r\n2;;\"\";2026-2-1;008\r\n",
            Options::default(),
        )
        .unwrap();
        let o = &l.options;
        assert_eq!((o.separator, o.header, o.decimal_comma), (Some(';'), Some(true), Some(true)));
        assert_eq!(o.encoding.as_deref(), Some("windows-1250"));
        assert_eq!(
            l.columns.iter().map(|c| &*c.name).collect::<Vec<_>>(),
            ["id", "név", "ár", "kelt", "kód"]
        );
        assert_eq!(l.sample[0][1].as_deref(), Some("a;\"b\"\r\nc"));
        assert_eq!((l.sample[1][1].as_deref(), l.sample[1][2].as_deref()), (None, Some("")));
        assert_eq!(types(&l), ["integer", "text", "numeric", "date", "text"]);
        assert_eq!((l.rows, l.whole), (2, true));

        let l = read(
            "b.csv",
            b"1,true,2026-01-01T10:20:30Z,1e5\n5000000000,false,2026-01-02 08:00:00+01,2\n",
            Options::default(),
        )
        .unwrap();
        assert_eq!(l.options.header, Some(false));
        assert_eq!(types(&l), ["bigint", "boolean", "timestamptz", "double precision"]);
        assert_eq!(l.rows, 2);
        let e = read("c.csv", b"a,b\n1,\"open\n", Options::default()).unwrap_err();
        assert!(e.contains("line 2"), "{e}");
        assert_eq!(read("d.csv", b"", Options::default()).unwrap().rows, 0);
    }

    #[test]
    fn json_of_each_shape() {
        for (name, text) in [
            ("a.json", r#" [{"a":1,"b":"x\"é"},{"b":null,"c":{"d":[1, 2]}}]"#),
            ("a.jsonl", "{\"a\":1,\"b\":\"x\\\"é\"}\n{\"b\":null,\"c\":{\"d\":[1, 2]}}\n"),
        ] {
            let l = read(name, text.as_bytes(), Options::default()).unwrap();
            assert_eq!(l.columns.iter().map(|c| &*c.name).collect::<Vec<_>>(), ["a", "b", "c"]);
            assert_eq!(l.sample[0], [Some("1".into()), Some("x\"é".into()), None]);
            assert_eq!(l.sample[1], [None, None, Some("{\"d\":[1, 2]}".into())]);
            assert!(l.columns.iter().all(|c| c.nulls), "{:?}", l.columns);
        }
        for (name, text) in [("b.json", "[[1,\"a\"],[2,\"b\"]]"), ("b.jsonl", "[1,\"a\"]\n[2,\"b\"]\n")] {
            assert_eq!(read(name, text.as_bytes(), Options::default()).unwrap().sample.len(), 2);
        }
        assert!(read("c.json", b"{\"a\":", Options::default()).unwrap_err().contains("Not JSON"));
    }

    #[test]
    fn dates_and_numbers() {
        assert_eq!(date("2026. 1. 5.").as_deref(), Some("2026-01-05"));
        assert_eq!(date("2026-13-01"), None);
        assert_eq!(moment("2026-01-05T08:09").unwrap().0, "2026-01-05 08:09:00");
        assert_eq!(moment("2026.01.05. 08:09:10").unwrap().0, "2026-01-05 08:09:10");
        assert_eq!(number("1.234,5", true).as_deref(), Some("1234.5"));
        assert_eq!(number("inf", false), None);
        assert_eq!(value("boolean", "Igen".into(), false).as_deref(), Some("true"));
    }
}
