// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! The core's C interface. Requests and answers are JSON, windows of rows
//! are binary ([`wb_core::store::ResultSet::window`]). Everything returns
//! at once but `value` and the drivers' library, which may use the disk and
//! are called off the UI's thread. Text positions are UTF-16 units, as Dart's.

use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

use serde_json::{Value, json};
use wb_core::driver::Target;
use wb_core::session::{Conn, Limits, Run};
use wb_core::{complete, sql};

#[derive(Default)]
struct App {
    conns: HashMap<u64, Arc<Conn>>,
    runs: HashMap<u64, (u64, Arc<Run>)>,
}

fn app() -> MutexGuard<'static, App> {
    static A: OnceLock<Mutex<App>> = OnceLock::new();
    A.get_or_init(Mutex::default).lock().unwrap_or_else(|e| e.into_inner())
}

fn next() -> u64 {
    static N: AtomicU64 = AtomicU64::new(1);
    N.fetch_add(1, Ordering::Relaxed)
}

fn to_byte(s: &str, utf16: usize) -> usize {
    let mut n = 0;
    for (i, c) in s.char_indices() {
        if n >= utf16 {
            return i;
        }
        n += c.len_utf16();
    }
    s.len()
}

fn to_utf16(s: &str, byte: usize) -> usize {
    s[..byte].encode_utf16().count()
}

fn library() -> Result<wb_core::library::Library, String> {
    wb_core::library::Library::open(&wb_core::library::data_dir()?)
}

fn answer(q: &Value) -> Result<Value, String> {
    let text = |k: &str| q[k].as_str().ok_or_else(|| format!("{k}: a text is needed"));
    let number = |k: &str| q[k].as_u64().ok_or_else(|| format!("{k}: a number is needed"));
    let conn = || {
        let id = number("conn")?;
        app().conns.get(&id).cloned().ok_or_else(|| "no such connection".to_string())
    };
    let run = || {
        let id = number("run")?;
        app().runs.get(&id).cloned().ok_or_else(|| "no such run".to_string())
    };
    let json = |v: &dyn erased::Json| v.json();
    Ok(match text("op")? {
        "connect" => {
            let target: Target = serde_json::from_value(q["target"].clone()).map_err(|e| e.to_string())?;
            let limits = Limits { spill: PathBuf::from(text("temp")?), memory: number("memory")? as usize };
            let id = next();
            let c = Conn::open(Box::new(move || wb_core::connect(&target)), limits);
            app().conns.insert(id, Arc::new(c));
            json!(id)
        }
        "conn" => json(&conn()?.status()),
        "catalog" => json(&*conn()?.catalog()),
        "refresh" => {
            conn()?.refresh();
            Value::Null
        }
        "disconnect" => {
            let id = number("conn")?;
            let c = app().conns.remove(&id);
            if let Some(c) = c {
                c.abandon();
            }
            Value::Null
        }
        "run" => {
            let r = conn()?.run(text("sql")?, number("limit")?);
            let id = next();
            app().runs.insert(id, (number("conn")?, r));
            json!(id)
        }
        "status" => {
            let (_, r) = run()?;
            let mut s = json(&r.status());
            s["columns"] = r.result().map_or(Value::Null, |set| json(&set.columns));
            s
        }
        "cancel" => {
            let (c, r) = run()?;
            let c = app().conns.get(&c).cloned();
            if let Some(c) = c {
                c.cancel(&r);
            }
            Value::Null
        }
        "forget" => {
            let gone = app().runs.remove(&number("run")?);
            // Large results take a moment to free.
            std::thread::spawn(move || drop(gone));
            Value::Null
        }
        "value" => {
            let (_, r) = run()?;
            let set = r.result().ok_or("no result")?;
            let v = set.value(number("row")?, number("column")? as usize);
            json!(v.map_err(|e| e.to_string())?)
        }
        // The drivers' library: these read files, and are called off the UI's thread.
        "drivers" => json!({
            "installed": json(&library()?.list()),
            "profiles": json(&wb_core::jdbc::profiles()),
        }),
        "driver_add" => {
            let files: Vec<PathBuf> =
                serde_json::from_value(q["files"].clone()).map_err(|e| e.to_string())?;
            json(&library()?.add(&files, q["class"].as_str())?)
        }
        "driver_remove" => {
            library()?.remove(text("id")?)?;
            Value::Null
        }
        "complete" => {
            let s = text("sql")?;
            let c = complete::complete(s, to_byte(s, number("caret")? as usize), &conn()?.catalog());
            json!({ "from": to_utf16(s, c.from), "items": json(&c.items) })
        }
        "statement" => {
            let s = text("sql")?;
            match sql::statement_at(s, to_byte(s, number("caret")? as usize)) {
                Some(r) => json!({ "start": to_utf16(s, r.start), "end": to_utf16(s, r.end) }),
                None => Value::Null,
            }
        }
        "tokens" => {
            // Kind, start and end of each, in one pass over the text.
            let s = text("sql")?;
            let (mut byte, mut unit) = (0, 0);
            let mut at = |b: usize| {
                unit += s[byte..b].encode_utf16().count();
                byte = b;
                unit
            };
            let mut out = Vec::new();
            for t in sql::tokens(s) {
                out.extend([t.kind as usize, at(t.span.start), at(t.span.end)]);
            }
            json!(out)
        }
        other => return Err(format!("no operation {other:?}")),
    })
}

mod erased {
    /// Anything serde writes, as a JSON value.
    pub trait Json {
        fn json(&self) -> serde_json::Value;
    }
    impl<T: serde::Serialize> Json for T {
        fn json(&self) -> serde_json::Value {
            serde_json::to_value(self).unwrap_or_default()
        }
    }
}

/// Gives `bytes` to the caller, who gives them back to [`wb_free`].
fn give(bytes: Vec<u8>, len: *mut usize) -> *mut u8 {
    let b = bytes.into_boxed_slice();
    // SAFETY: the caller gives a valid pointer for the length.
    unsafe { *len = b.len() };
    Box::into_raw(b).cast()
}

/// Answers a JSON request: `{"ok": …}` or `{"error": "…"}`.
///
/// # Safety
/// `request` points to `request_len` readable bytes, `len` to a writable one.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wb_call(request: *const u8, request_len: usize, len: *mut usize) -> *mut u8 {
    // SAFETY: as the caller promises.
    let request = unsafe { std::slice::from_raw_parts(request, request_len) };
    let r = catch_unwind(AssertUnwindSafe(|| {
        let q: Value = serde_json::from_slice(request).map_err(|e| e.to_string())?;
        answer(&q)
    }))
    .unwrap_or_else(|_| Err("the core failed (a bug)".into()));
    let a = match r {
        Ok(v) => json!({ "ok": v }),
        Err(e) => json!({ "error": e }),
    };
    give(a.to_string().into_bytes(), len)
}

/// A window of a run's rows; null when there is no result.
///
/// # Safety
/// `columns` points to `column_count` readable `u32`s, `len` to a writable
/// length.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wb_window(
    run: u64,
    first: u64,
    count: u32,
    columns: *const u32,
    column_count: usize,
    len: *mut usize,
) -> *mut u8 {
    // SAFETY: as the caller promises.
    let columns = unsafe { std::slice::from_raw_parts(columns, column_count) };
    let set = app().runs.get(&run).and_then(|(_, r)| r.result().cloned());
    let w = set.and_then(|set| {
        let columns: Vec<usize> = columns.iter().map(|&c| c as usize).collect();
        catch_unwind(AssertUnwindSafe(|| set.window(first, count as usize, &columns))).ok()
    });
    match w {
        Some(w) => give(w, len),
        None => std::ptr::null_mut(),
    }
}

/// Frees what the calls above gave.
///
/// # Safety
/// `data` and `len` are as given, once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wb_free(data: *mut u8, len: usize) {
    if !data.is_null() {
        // SAFETY: made by `give`, from a boxed slice of this length.
        drop(unsafe { Box::from_raw(std::ptr::slice_from_raw_parts_mut(data, len)) });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(q: Value) -> Value {
        answer(&q).unwrap()
    }

    #[test]
    fn positions_are_utf16() {
        // `𝄞` is two UTF-16 units and four bytes.
        let s = call(json!({"op": "statement", "sql": "SELECT '𝄞'; é x", "caret": 13}));
        assert_eq!(s, json!({"start": 13, "end": 16}));
        let t = call(json!({"op": "tokens", "sql": "'𝄞' é"}));
        assert_eq!(t, json!([2, 0, 4, 0, 5, 6]));
    }

    #[test]
    fn a_statement_from_end_to_end() {
        let c = call(json!({"op": "connect", "target": {"driver": "local", "path": ":memory:"},
            "temp": std::env::temp_dir(), "memory": 1 << 20}));
        let r = call(json!({"op": "run", "conn": c, "sql": "SELECT 7 AS n", "limit": 0}));
        let s = loop {
            let s = call(json!({"op": "status", "run": r}));
            if ["done", "failed"].contains(&s["phase"].as_str().unwrap()) {
                break s;
            }
            std::thread::yield_now();
        };
        assert_eq!(s["columns"][0]["name"], "n", "{s}");
        let mut len = 0;
        // SAFETY: valid pointers, freed once.
        unsafe {
            let w = wb_window(r.as_u64().unwrap(), 0, 10, [0].as_ptr(), 1, &mut len);
            let bytes = std::slice::from_raw_parts(w, len).to_vec();
            wb_free(w, len);
            assert_eq!(bytes.last(), Some(&b'7'));
        }
        call(json!({"op": "disconnect", "conn": c}));
        assert!(answer(&json!({"op": "conn", "conn": c})).is_err());
    }
}
