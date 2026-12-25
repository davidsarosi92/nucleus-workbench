// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! Changes of a schema as files in a folder git keeps, and which of them a
//! database has: `20261225010530_orders.sql`, and beside it, if one was
//! written, the way back, `20261225010530_orders.down.sql`. What a database
//! has is in a table of its own, `workbench_migrations`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::design::{self, Kind, Outcome, texts};
use crate::driver::{Failure, Session};
use crate::{format, script, sql};

const TABLE: &str = "workbench_migrations";
/// Larger files are data, not a change of a schema.
const MOST: u64 = 16 << 20;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Migration {
    /// The file's, without `.sql`.
    pub name: String,
    /// `applied`; `waiting`; `changed` since it was applied; `missing`:
    /// applied, but there is no such file.
    pub state: &'static str,
    /// When it was applied, in UTC.
    pub at: String,
    /// Waits, though a later one is applied.
    pub late: bool,
    /// There is a way back.
    pub back: bool,
    pub sql: String,
}

/// The file's text as it is run, and its hash whatever git made of its
/// line ends.
fn text(path: &Path) -> Result<(String, String), String> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let told = |e: std::io::Error| format!("{name}: {e}");
    if path.metadata().map_err(told)?.len() > MOST {
        return Err(format!("{name} is too large for a migration"));
    }
    let s =
        String::from_utf8(std::fs::read(path).map_err(told)?).map_err(|_| format!("{name} is not UTF-8"))?;
    let s = s.trim_start_matches('\u{feff}').replace("\r\n", "\n");
    let hash = Sha256::digest(s.as_bytes()).iter().map(|b| format!("{b:02x}")).collect();
    Ok((s, hash))
}

/// Each migration by its name, with its way back.
fn files(folder: &Path) -> Result<BTreeMap<String, (PathBuf, Option<PathBuf>)>, String> {
    let mut all = BTreeMap::new();
    let mut backs = Vec::new();
    for f in std::fs::read_dir(folder).map_err(|e| format!("{}: {e}", folder.display()))? {
        let path = f.map_err(|e| e.to_string())?.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else { continue };
        // What the system and editors leave beside files.
        if name.starts_with('.') || !path.is_file() {
            continue;
        }
        let Some(base) = name.strip_suffix(".sql") else { continue };
        if let Some(of) = base.strip_suffix(".down") {
            backs.push((of.to_string(), path));
        } else {
            all.insert(base.strip_suffix(".up").unwrap_or(base).to_string(), (path, None));
        }
    }
    for (of, path) in backs {
        if let Some(m) = all.get_mut(&of) {
            m.1 = Some(path);
        }
    }
    Ok(all)
}

struct Applied {
    hash: String,
    at: String,
}

/// What the database has, in its schema in use; `None`: it has no table.
fn applied(s: &mut dyn Session) -> Result<Option<BTreeMap<String, Applied>>, Failure> {
    if !s.catalog()?.tables.iter().any(|t| t.schema.is_empty() && t.name.eq_ignore_ascii_case(TABLE)) {
        return Ok(None);
    }
    let rows = texts(s, &format!("SELECT name, hash, applied_at FROM {TABLE}"))?;
    Ok(Some(
        rows.into_iter()
            .filter_map(|r| {
                let [name, hash, at] = <[String; 3]>::try_from(r).ok()?;
                Some((name, Applied { hash, at }))
            })
            .collect(),
    ))
}

pub fn look(s: &mut dyn Session, folder: &Path) -> Result<Vec<Migration>, Failure> {
    let mut there = applied(s)?.unwrap_or_default();
    let files = files(folder).map_err(Failure::new)?;
    let last = there.keys().next_back().cloned().unwrap_or_default();
    let mut out = Vec::new();
    for (name, (path, back)) in files {
        let (sql, hash) = text(&path).map_err(Failure::new)?;
        let a = there.remove(&name);
        out.push(Migration {
            state: match &a {
                None => "waiting",
                Some(a) if a.hash == hash => "applied",
                Some(_) => "changed",
            },
            late: a.is_none() && name < last,
            at: a.map(|a| a.at).unwrap_or_default(),
            back: back.is_some(),
            name,
            sql,
        });
    }
    for (name, a) in there {
        out.push(Migration {
            name,
            state: "missing",
            at: a.at,
            late: false,
            back: false,
            sql: String::new(),
        });
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(out)
}

fn literal(kind: Kind, s: &str) -> String {
    let mut out = String::new();
    script::text(&mut out, kind, s);
    out
}

/// `2026-12-25 01:05:30`, in UTC.
fn now() -> String {
    let s = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
    let (y, m, d) = format::civil((s / 86400) as i64);
    format!("{y:04}-{m:02}-{d:02} {:02}:{:02}:{:02}", s / 3600 % 24, s / 60 % 60, s % 60)
}

fn make_table(s: &mut dyn Session, kind: Kind) -> Result<(), Failure> {
    if applied(s)?.is_none() {
        let t = if kind == Kind::Oracle { "VARCHAR2" } else { "varchar" };
        texts(
            s,
            &format!(
                "CREATE TABLE {TABLE} (name {t}(200) NOT NULL PRIMARY KEY, hash {t}(64) NOT NULL, applied_at {t}(30) NOT NULL)"
            ),
        )?;
    }
    Ok(())
}

/// The statements of a file, none of which may end the transaction they are
/// all in.
fn statements(kind: Kind, name: &str, text: &str) -> Result<Vec<String>, Failure> {
    let syntax = kind.syntax();
    let all: Vec<String> =
        sql::statements_in(text, &syntax).into_iter().map(|r| text[r].trim().to_string()).collect();
    if kind.rules().together
        && let Some(own) = all.iter().find(|s| {
            matches!(&*sql::first_word(s), "COMMIT" | "ROLLBACK")
                || (sql::first_word(s) == "BEGIN" && s.split_whitespace().count() < 3)
        })
    {
        return Err(Failure::new(format!(
            "{name}: take {} out of it: a migration is one transaction by itself",
            sql::first_word(own)
        )));
    }
    Ok(all)
}

/// Runs those of `names` that wait, in order, to the first that fails. Each
/// is there with its mark or not at all, where the database can.
pub fn apply(s: &mut dyn Session, kind: Kind, folder: &Path, names: &[String]) -> Result<Outcome, Failure> {
    let files = files(folder).map_err(Failure::new)?;
    let there = applied(s)?.unwrap_or_default();
    let mut steps = Vec::new();
    // Read before any is run: none is begun if one cannot be read.
    for (name, (path, _)) in files.iter().filter(|(n, _)| names.contains(n)) {
        if there.contains_key(name) {
            return Err(Failure::new(format!("{name} is applied already")));
        }
        let (sql, hash) = text(path).map_err(Failure::new)?;
        let mut all = statements(kind, name, &sql)?;
        all.push(mark(kind, name, &hash));
        steps.push((name, all));
    }
    make_table(s, kind)?;
    let mut out = Outcome { of: steps.iter().map(|s| s.1.len() - 1).sum(), ..Outcome::default() };
    for (name, all) in steps {
        let one = design::run(s, kind, &all, true);
        out.done += one.done.min(all.len() - 1);
        if let Some(e) = one.error {
            out.error = Some(e);
            out.at = Some(format!("{name}: {}", one.at.unwrap_or_default()));
            break;
        }
    }
    Ok(out)
}

fn mark(kind: Kind, name: &str, hash: &str) -> String {
    format!(
        "INSERT INTO {TABLE} (name, hash, applied_at) VALUES ({}, '{hash}', '{}')",
        literal(kind, name),
        now()
    )
}

/// Notes that the database has these already, without running them: it is
/// where they were made, or their files were changed since.
pub fn have(s: &mut dyn Session, kind: Kind, folder: &Path, names: &[String]) -> Result<Outcome, Failure> {
    let mut all = Vec::new();
    for (name, (path, _)) in files(folder).map_err(Failure::new)?.iter().filter(|(n, _)| names.contains(n)) {
        let (_, hash) = text(path).map_err(Failure::new)?;
        all.push(forget(kind, name));
        all.push(mark(kind, name, &hash));
    }
    make_table(s, kind)?;
    Ok(design::run(s, kind, &all, true))
}

fn forget(kind: Kind, name: &str) -> String {
    format!("DELETE FROM {TABLE} WHERE name = {}", literal(kind, name))
}

/// Takes back the last one applied, by the way back written for it.
pub fn back(s: &mut dyn Session, kind: Kind, folder: &Path, name: &str) -> Result<Outcome, Failure> {
    let there = applied(s)?.unwrap_or_default();
    if there.keys().next_back().is_none_or(|last| last != name) {
        return Err(Failure::new("only the last one applied can be taken back"));
    }
    let files = files(folder).map_err(Failure::new)?;
    let path = files
        .get(name)
        .and_then(|f| f.1.as_ref())
        .ok_or_else(|| Failure::new(format!("there is no {name}.down.sql")))?;
    let mut all = statements(kind, name, &text(path).map_err(Failure::new)?.0)?;
    all.push(forget(kind, name));
    let mut out = design::run(s, kind, &all, true);
    out.of -= 1;
    out.done = out.done.min(out.of);
    Ok(out)
}

/// Writes a new one, and its way back if there is one; its name.
pub fn write(folder: &Path, title: &str, sql: &str, down: &str) -> Result<String, String> {
    let title: String = title
        .trim()
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join("_")
        .chars()
        .take(80)
        .collect();
    if title.is_empty() {
        return Err("the migration needs a name".into());
    }
    let mut stamp: u64 = now().chars().filter(char::is_ascii_digit).collect::<String>().parse().unwrap_or(0);
    // After all that are there, though another computer's clock was ahead.
    if let Some(last) = files(folder)?.keys().next_back()
        && let Ok(n) = last.chars().take_while(char::is_ascii_digit).collect::<String>().parse::<u64>()
        && last.starts_with(|c: char| c.is_ascii_digit())
        && n.to_string().len() == 14
    {
        stamp = stamp.max(n + 1);
    }
    let name = format!("{stamp}_{title}");
    let put = |file: String, text: &str| {
        let path = folder.join(&file);
        let mut f = std::fs::File::create_new(&path).map_err(|e| format!("{file}: {e}"))?;
        std::io::Write::write_all(&mut f, format!("{}\n", text.trim()).as_bytes())
            .map_err(|e| format!("{file}: {e}"))
    };
    put(format!("{name}.sql"), sql)?;
    if !down.trim().is_empty() {
        put(format!("{name}.down.sql"), down)?;
    }
    Ok(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_line_ends() {
        let dir = std::env::temp_dir().join(format!("wb-migrations-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let a = write(&dir, " Új rendelések: 1/2 ", "SELECT 1;", "SELECT 2").unwrap();
        assert!(a.ends_with("_új_rendelések_1_2"), "{a}");
        let b = write(&dir, "next", "SELECT 1;\n", "").unwrap();
        assert!(b > a);
        assert!(write(&dir, " / ", "x", "").is_err());
        std::fs::write(dir.join("99991231235958_far.sql"), "x").unwrap();
        assert_eq!(write(&dir, "after", "x", "").unwrap(), "99991231235959_after");
        std::fs::write(dir.join(".hidden.sql"), "x").unwrap();
        std::fs::write(dir.join("README.md"), "x").unwrap();
        let all = files(&dir).unwrap();
        assert_eq!(all.len(), 4);
        assert!(all[&a].1.is_some() && all[&b].1.is_none());
        std::fs::write(dir.join("crlf.sql"), "\u{feff}a\r\nb").unwrap();
        std::fs::write(dir.join("lf.sql"), "a\nb").unwrap();
        assert_eq!(text(&dir.join("crlf.sql")).unwrap(), text(&dir.join("lf.sql")).unwrap());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
