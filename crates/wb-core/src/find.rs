// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! A text looked for in every table of a database: which have it, in which
//! columns, and the query that shows the rows. It only reads, a table at a
//! time, and stops in the middle of one when asked.

use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering::Relaxed;
use std::time::Duration;

use arrow_array::{Array, RecordBatch};
use arrow_schema::SchemaRef;
use serde::{Deserialize, Serialize};

use crate::design::Kind;
use crate::driver::*;
use crate::format;
use crate::migrate::type_for;
use crate::script;
use crate::sort::Progress;
use crate::sql::Syntax;
use crate::store::{ColumnInfo, lock};

/// Rows of a table counted; past it there are only "more".
const MOST: usize = 100;
/// Characters of a value shown around what was found.
const AROUND: usize = 60;

#[derive(Clone, Debug, Default, Deserialize)]
pub struct Ask {
    pub text: String,
    /// Capitals count.
    #[serde(default)]
    pub case: bool,
    /// The whole value, not a part of it.
    #[serde(default)]
    pub whole: bool,
    /// Numbers, dates and the like too, as they are written.
    #[serde(default)]
    pub all: bool,
    /// Only in these schemas, as the catalog has them; empty: in all.
    #[serde(default)]
    pub schemas: Vec<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Place {
    pub column: String,
    pub rows: usize,
    /// One of the values, cut around what was found.
    pub like: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct Hit {
    pub schema: String,
    pub table: String,
    pub rows: usize,
    pub more: bool,
    pub places: Vec<Place>,
    /// Shows the rows.
    pub sql: String,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Found {
    pub hits: Vec<Hit>,
    /// Tables looked through.
    pub looked: usize,
    /// Those that could not be, and why.
    pub failed: Vec<(String, String)>,
    /// It was told to stop: the rest was not looked at.
    pub stopped: bool,
}

/// A value of any type as a text; none: how is not known.
pub(crate) fn as_text(kind: Option<Kind>, value: &str) -> Option<String> {
    Some(match kind? {
        Kind::Mysql | Kind::Mariadb => format!("CAST({value} AS CHAR)"),
        Kind::Sqlserver => format!("CAST({value} AS nvarchar(max))"),
        Kind::Oracle => format!("TO_CHAR({value})"),
        Kind::Nucleus | Kind::Postgres => format!("CAST({value} AS text)"),
    })
}

/// What `LIKE` is given to find `wanted` as it is written, and whether `!`
/// was put before what would mean something else.
pub(crate) fn pattern(kind: Option<Kind>, wanted: &str, before: &str, after: &str) -> (String, bool) {
    let mut like = String::from(before);
    let mut escaped = false;
    for ch in wanted.chars() {
        if matches!(ch, '%' | '_' | '!') || ch == '[' && kind == Some(Kind::Sqlserver) {
            escaped = true;
            like.push('!');
        }
        like.push(ch);
    }
    like.push_str(after);
    let mut out = String::new();
    script::text(&mut out, kind.unwrap_or(Kind::Postgres), &like);
    (out, escaped)
}

/// How a column is looked at; none: it is not.
fn condition(kind: Option<Kind>, syntax: &Syntax, c: &TableColumn, ask: &Ask) -> Option<String> {
    let (ty, _) = type_for(&c.type_name, Kind::Postgres);
    let ty = ty.split('(').next().unwrap_or("");
    let own = c.type_name.trim().to_ascii_lowercase();
    let is_text = ty == "text" && type_for(&c.type_name, Kind::Postgres) == ("text".into(), false);
    let name = syntax.name(&c.name);
    let text = |s: &str| {
        let mut out = String::new();
        script::text(&mut out, kind.unwrap_or(Kind::Postgres), s);
        out
    };
    if ty == "bytea" || own.contains("vector") {
        return None;
    }
    let value = if is_text && !(own == "text" || own == "ntext") || is_text && kind != Some(Kind::Sqlserver) {
        name
    } else if is_text || ask.all {
        as_text(kind, &name)?
    } else {
        return None;
    };
    let one = |value: &str, wanted: &str| {
        if ask.whole {
            return format!("{value} = {}", text(wanted));
        }
        format!("{value} LIKE {} ESCAPE '!'", pattern(kind, wanted, "%", "%").0)
    };
    let exact = || match kind {
        // Their texts are the same whatever the capitals, unless told not to be.
        Some(Kind::Mysql | Kind::Mariadb) => one(&format!("CAST({value} AS BINARY)"), &ask.text),
        Some(Kind::Sqlserver) => one(&format!("{value} COLLATE Latin1_General_BIN2"), &ask.text),
        _ => one(&value, &ask.text),
    };
    Some(if ask.case {
        exact()
    } else {
        let low = one(&format!("LOWER({value})"), &ask.text.to_lowercase());
        // SQLite knows the small letters of English only.
        if kind.is_none() && !ask.text.is_ascii() {
            format!("({low} OR {})", one(&value, &ask.text))
        } else {
            low
        }
    })
}

/// Where in a value it is, to show it: not what decides whether it is there.
fn within(v: &str, ask: &Ask) -> Option<usize> {
    if ask.case {
        return v.find(&ask.text);
    }
    let (low, wanted) = (v.to_lowercase(), ask.text.to_lowercase());
    // Small letters may be longer: then it is shown from its start.
    low.find(&wanted).map(|i| if v.is_char_boundary(i) && low.len() == v.len() { i } else { 0 })
}

fn around(v: &str, at: usize) -> String {
    let from = v[..at].char_indices().rev().nth(AROUND / 3).map_or(0, |(i, _)| i);
    let mut out = if from > 0 { "…".to_string() } else { String::new() };
    let mut rest = v[from..].chars();
    out.extend(rest.by_ref().take(AROUND).map(|c| if c.is_control() { ' ' } else { c }));
    if rest.next().is_some() {
        out.push('…');
    }
    out
}

struct Look<'a> {
    ask: &'a Ask,
    places: Vec<Place>,
    rows: usize,
}

impl Sink for Look<'_> {
    fn columns(&mut self, _: SchemaRef, c: Vec<ColumnInfo>) -> Result<(), Failure> {
        self.places = c.into_iter().map(|c| Place { column: c.name, rows: 0, like: String::new() }).collect();
        Ok(())
    }

    fn batch(&mut self, b: RecordBatch) -> Result<Flow, Failure> {
        for r in 0..b.num_rows() {
            if self.rows > MOST {
                return Ok(Flow::Stop);
            }
            self.rows += 1;
            for (p, a) in self.places.iter_mut().zip(b.columns()) {
                if a.is_null(r) {
                    continue;
                }
                let mut v = String::new();
                format::cell(&mut v, a, r, usize::MAX);
                if let Some(at) = within(&v, self.ask) {
                    if p.rows == 0 {
                        p.like = around(&v, at);
                    }
                    p.rows += 1;
                }
            }
        }
        Ok(if self.rows > MOST { Flow::Stop } else { Flow::More })
    }
}

pub fn find(s: &mut dyn Session, ask: &Ask, p: &Progress) -> Result<Found, Failure> {
    if ask.text.is_empty() {
        return Err(Failure::new("nothing to look for was given"));
    }
    let caps = s.caps();
    let kind = caps.design.as_ref().map(|d| d.kind);
    let all = s.catalog()?;
    let tables: Vec<&Table> = all
        .tables
        .iter()
        // A view's rows are those of tables.
        .filter(|t| t.kind != TableKind::View)
        .filter(|t| ask.schemas.is_empty() || ask.schemas.contains(&t.schema))
        .collect();
    p.of.store(tables.len() as u64, Relaxed);
    let mut out = Found::default();
    let (stop, over) = (s.canceller(), AtomicBool::new(false));
    std::thread::scope(|scope| {
        scope.spawn(|| {
            // Within a table too: a large one is not waited for.
            while !over.load(Relaxed) {
                if p.stop.load(Relaxed)
                    && let Some(now) = stop.as_ref().and_then(|aim| aim())
                {
                    now();
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        });
        let mut lost = Ok(());
        for t in tables {
            if p.stop.load(Relaxed) {
                break;
            }
            let of = caps.syntax.path(&t.schema, &t.name);
            lock(&p.note).clone_from(&of);
            let (names, tests): (Vec<_>, Vec<_>) = t
                .columns
                .iter()
                .filter_map(|c| Some((caps.syntax.name(&c.name), condition(kind, &caps.syntax, c, ask)?)))
                .unzip();
            if !names.is_empty() {
                let tests = tests.join(" OR ");
                let mut look = Look { ask, places: Vec::new(), rows: 0 };
                match s.run(&format!("SELECT {} FROM {of} WHERE {tests}", names.join(", ")), &mut look) {
                    Ok(_) if look.rows > 0 => out.hits.push(Hit {
                        schema: t.schema.clone(),
                        table: t.name.clone(),
                        rows: look.rows.min(MOST),
                        more: look.rows > MOST,
                        places: look.places.into_iter().filter(|p| p.rows > 0).collect(),
                        sql: format!("SELECT * FROM {of} WHERE {tests}"),
                    }),
                    Ok(_) => {}
                    Err(_) if p.stop.load(Relaxed) => break,
                    Err(e) if e.lost => {
                        lost = Err(e);
                        break;
                    }
                    Err(e) => out.failed.push((of, e.message)),
                }
            }
            out.looked += 1;
            p.done.fetch_add(1, Relaxed);
        }
        over.store(true, Relaxed);
        lost
    })?;
    out.stopped = p.stop.load(Relaxed);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asked_as_it_is_kept() {
        let c = |ty: &str| TableColumn { name: "a".into(), type_name: ty.into(), ..TableColumn::default() };
        let ask = |text: &str, all| Ask { text: text.into(), all, ..Ask::default() };
        let of = |k: Kind, ty: &str, a: &Ask| condition(Some(k), &k.syntax(), &c(ty), a);
        assert_eq!(
            of(Kind::Postgres, "text", &ask("50%_O'!", false)).unwrap(),
            "LOWER(a) LIKE '%50!%!_o''!!%' ESCAPE '!'"
        );
        assert_eq!(of(Kind::Postgres, "int", &ask("5", false)), None);
        assert_eq!(of(Kind::Postgres, "bytea", &ask("5", true)), None);
        assert_eq!(
            of(Kind::Postgres, "int", &ask("5", true)).unwrap(),
            "LOWER(CAST(a AS text)) LIKE '%5%' ESCAPE '!'"
        );
        let whole = Ask { text: "Ab".into(), whole: true, case: true, ..Ask::default() };
        assert_eq!(of(Kind::Nucleus, "varchar(10)", &whole).unwrap(), "a = 'Ab'");
    }

    #[test]
    fn shown_around_it() {
        let ask = Ask { text: "Kovács".into(), ..Ask::default() };
        let v = format!("{} KOVÁCS {}", "x".repeat(100), "y".repeat(100));
        let s = around(&v, within(&v, &ask).unwrap());
        assert!(s.starts_with('…') && s.ends_with('…') && s.contains("KOVÁCS"), "{s}");
        assert_eq!(around("a\nb", 0), "a b");
        assert_eq!(within("nothing", &ask), None);
    }
}
