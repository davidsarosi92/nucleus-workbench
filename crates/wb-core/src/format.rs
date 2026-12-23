// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! Values as the grid's text.

use std::fmt::Write;

use arrow_array::cast::AsArray;
use arrow_array::types::*;
use arrow_array::{Array, ArrayRef};
use arrow_schema::{DataType, TimeUnit};

const DAY: i64 = 86_400_000_000;

/// Writes `text`, at most `limit` bytes on one character's edge; whether it
/// was cut.
fn cut(out: &mut String, text: &str, limit: usize) -> bool {
    if text.len() <= limit {
        out.push_str(text);
        return false;
    }
    let mut end = limit;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    out.push_str(&text[..end]);
    true
}

/// Year, month and day of a day since 1970-01-01 (Hinnant's
/// `civil_from_days`).
fn civil(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + i64::from(month <= 2), month, day)
}

fn date(out: &mut String, days: i64) {
    let (y, m, d) = civil(days);
    if y > 0 {
        let _ = write!(out, "{y:04}-{m:02}-{d:02}");
    } else {
        let _ = write!(out, "{:04}-{m:02}-{d:02} BC", 1 - y);
    }
}

fn time(out: &mut String, us: i64) {
    let s = us / 1_000_000;
    let _ = write!(out, "{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60);
    let f = us % 1_000_000;
    if f != 0 {
        let digits = format!("{f:06}");
        let _ = write!(out, ".{}", digits.trim_end_matches('0'));
    }
}

/// Appends the value at `row` (not NULL), at most `limit` bytes of text;
/// whether it was cut short.
pub fn cell(out: &mut String, a: &ArrayRef, row: usize, limit: usize) -> bool {
    match a.data_type() {
        DataType::Boolean => {
            out.push_str(if a.as_boolean().value(row) {
                "true"
            } else {
                "false"
            });
        }
        DataType::Int16 => _ = write!(out, "{}", a.as_primitive::<Int16Type>().value(row)),
        DataType::Int32 => _ = write!(out, "{}", a.as_primitive::<Int32Type>().value(row)),
        DataType::Int64 => _ = write!(out, "{}", a.as_primitive::<Int64Type>().value(row)),
        DataType::Float32 => _ = write!(out, "{}", a.as_primitive::<Float32Type>().value(row)),
        DataType::Float64 => _ = write!(out, "{}", a.as_primitive::<Float64Type>().value(row)),
        DataType::Date32 => match a.as_primitive::<Date32Type>().value(row) {
            i32::MAX => out.push_str("infinity"),
            i32::MIN => out.push_str("-infinity"),
            d => date(out, i64::from(d)),
        },
        DataType::Time64(TimeUnit::Microsecond) => {
            time(out, a.as_primitive::<Time64MicrosecondType>().value(row));
        }
        DataType::Timestamp(TimeUnit::Microsecond, tz) => {
            match a.as_primitive::<TimestampMicrosecondType>().value(row) {
                i64::MAX => out.push_str("infinity"),
                i64::MIN => out.push_str("-infinity"),
                us => {
                    date(out, us.div_euclid(DAY));
                    out.push(' ');
                    time(out, us.rem_euclid(DAY));
                    if tz.is_some() {
                        out.push_str("+00");
                    }
                }
            }
        }
        DataType::Utf8 => return cut(out, a.as_string::<i32>().value(row), limit),
        DataType::Binary => {
            let b = a.as_binary::<i32>().value(row);
            let n = b.len().min(limit.saturating_sub(2) / 2);
            out.push_str("\\x");
            for x in &b[..n] {
                let _ = write!(out, "{x:02x}");
            }
            return n < b.len();
        }
        DataType::FixedSizeBinary(16) => {
            for (i, x) in a.as_fixed_size_binary().value(row).iter().enumerate() {
                if matches!(i, 4 | 6 | 8 | 10) {
                    out.push('-');
                }
                let _ = write!(out, "{x:02x}");
            }
        }
        other => _ = write!(out, "<{other}>"),
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn shown(a: ArrayRef) -> String {
        let mut s = String::new();
        cell(&mut s, &a, 0, 8);
        s
    }

    #[test]
    fn values() {
        use arrow_array::*;
        assert_eq!(shown(Arc::new(Date32Array::from(vec![0]))), "1970-01-01");
        assert_eq!(
            shown(Arc::new(Date32Array::from(vec![11_016]))),
            "2000-02-29"
        );
        assert_eq!(shown(Arc::new(Date32Array::from(vec![-1]))), "1969-12-31");
        assert_eq!(
            shown(Arc::new(TimestampMicrosecondArray::from(vec![-1]))),
            "1969-12-31 23:59:59.999999"
        );
        assert_eq!(
            shown(Arc::new(
                TimestampMicrosecondArray::from(vec![1_500_000]).with_timezone("UTC")
            )),
            "1970-01-01 00:00:01.5+00"
        );
        // Cut on a character's edge: `é` is two bytes.
        assert_eq!(
            shown(Arc::new(StringArray::from(vec!["1234567é"]))),
            "1234567"
        );
        assert_eq!(
            shown(Arc::new(BinaryArray::from(vec![&[1u8, 255, 3, 4][..]]))),
            "\\x01ff03"
        );
    }
}
