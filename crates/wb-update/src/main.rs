// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! Puts a new version in the place of the old one, and starts it.
//!
//!     workbench-update <new> <into> <old> <start> [argument...]
//!
//! Each thing in the folder `new` takes the place of its namesake in
//! `into`, which goes to the folder `old`; what else is in `into` is not
//! touched. It begins when its standard input ends: the app holds the other
//! end, so that is when the app has ended, however it did. If a part cannot
//! be put in place, all are put back, the reason is written to `failed.txt`
//! beside `old`, and what was there is started again.
//!
//!     workbench-update --install <failed.txt> <start> <program> [argument...]
//!
//! Where an installer put the app: the new one's is run instead, and the
//! app started after it.

#![cfg_attr(windows, windows_subsystem = "windows")]

use std::ffi::OsString;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Files of a program that has just ended can be held for a moment, by the
/// system or by what looks for viruses.
fn moved(from: &Path, to: &Path, most: Duration) -> Result<(), String> {
    let start = Instant::now();
    loop {
        match std::fs::rename(from, to) {
            Ok(()) => return Ok(()),
            Err(e) if start.elapsed() >= most || e.kind() == std::io::ErrorKind::NotFound => {
                return Err(format!("{} → {}: {e}", from.display(), to.display()));
            }
            Err(_) => std::thread::sleep(Duration::from_millis(100)),
        }
    }
}

fn replace(new: &Path, into: &Path, old: &Path, most: Duration) -> Result<(), String> {
    let mut names = std::fs::read_dir(new)
        .and_then(|d| d.map(|e| e.map(|e| e.file_name())).collect::<Result<Vec<_>, _>>())
        .map_err(|e| format!("{}: {e}", new.display()))?;
    names.sort();
    if names.is_empty() {
        return Err(format!("nothing in {}", new.display()));
    }
    std::fs::create_dir_all(old).map_err(|e| format!("{}: {e}", old.display()))?;
    // What was done, to undo it backwards: (from, to).
    let mut done: Vec<(PathBuf, PathBuf)> = Vec::new();
    let step = |from: PathBuf, to: PathBuf, done: &mut Vec<_>| {
        moved(&from, &to, most)?;
        done.push((from, to));
        Ok::<(), String>(())
    };
    for n in &names {
        let there = into.join(n);
        let r = if there.symlink_metadata().is_ok() {
            step(there.clone(), old.join(n), &mut done)
        } else {
            Ok(())
        }
        .and_then(|()| step(new.join(n), there, &mut done));
        if let Err(mut why) = r {
            for (from, to) in done.iter().rev() {
                if let Err(e) = moved(to, from, most) {
                    why = format!("{why}; not put back: {e}");
                }
            }
            return Err(why);
        }
    }
    Ok(())
}

fn install(program: &OsString, rest: &[OsString]) -> Result<(), String> {
    let name = program.to_string_lossy();
    let s = std::process::Command::new(program).args(rest).status().map_err(|e| format!("{name}: {e}"))?;
    // Windows Installer's 3010: done, a restart of the system is wanted.
    if s.success() || s.code() == Some(3010) { Ok(()) } else { Err(format!("{name}: {s}")) }
}

fn main() {
    let a: Vec<OsString> = std::env::args_os().skip(1).collect();
    if let [how, failed, start, program, rest @ ..] = &a[..]
        && how == "--install"
    {
        let _ = std::io::stdin().read_to_end(&mut Vec::new());
        let r = install(program, rest);
        if let Err(why) = &r {
            let _ = std::fs::write(failed, why);
        }
        let started = std::process::Command::new(start).spawn();
        std::process::exit(i32::from(r.is_err() || started.is_err()));
    }
    let [new, into, old, start, rest @ ..] = &a[..] else {
        eprintln!("workbench-update <new> <into> <old> <start> [argument...]");
        std::process::exit(2);
    };
    let _ = std::io::stdin().read_to_end(&mut Vec::new());
    let r = replace(new.as_ref(), into.as_ref(), old.as_ref(), Duration::from_secs(20));
    if let Err(why) = &r {
        let _ = std::fs::write(Path::new(old).with_file_name("failed.txt"), why);
    }
    let started = std::process::Command::new(start).args(rest).current_dir(into).spawn();
    std::process::exit(i32::from(r.is_err() || started.is_err()));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str, files: &[(&str, &str)]) -> PathBuf {
        let d = std::env::temp_dir().join(format!("wb-update-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        for (f, text) in files {
            std::fs::create_dir_all(d.join(f).parent().unwrap()).unwrap();
            std::fs::write(d.join(f), text).unwrap();
        }
        d
    }

    fn text(d: &Path, f: &str) -> String {
        std::fs::read_to_string(d.join(f)).unwrap()
    }

    const SOON: Duration = Duration::from_millis(250);

    #[test]
    fn takes_the_place_and_leaves_the_rest() {
        let into =
            folder("a-into", &[("app", "1"), ("data/x", "1"), ("data/gone", "1"), ("mine.sql", "mine")]);
        let new = folder("a-new", &[("app", "2"), ("data/x", "2"), ("lib/y", "2")]);
        let old = folder("a-old", &[]).join("old");
        replace(&new, &into, &old, SOON).unwrap();
        assert_eq!(["app", "data/x", "lib/y", "mine.sql"].map(|f| text(&into, f)), ["2", "2", "2", "mine"]);
        assert!(!into.join("data/gone").exists());
        assert_eq!(text(&old, "app"), "1");
    }

    /// The second part cannot go aside: the first is put back as it was.
    #[test]
    fn puts_all_back() {
        let into = folder("b-into", &[("app", "1"), ("data/x", "1")]);
        let new = folder("b-new", &[("app", "2"), ("data/x", "2")]);
        // Its place is taken by a folder that is not empty.
        let old = folder("b-old", &[("data/there", "")]);
        let why = replace(&new, &into, &old, SOON).unwrap_err();
        assert!(why.contains("data") && !why.contains("not put back"), "{why}");
        assert_eq!(["app", "data/x"].map(|f| text(&into, f)), ["1", "1"]);
        assert_eq!(["app", "data/x"].map(|f| text(&new, f)), ["2", "2"]);
    }

    #[cfg(unix)]
    #[test]
    fn tells_how_an_installer_ended() {
        let sh = |code: &str| install(&"sh".into(), &["-c".into(), code.into()]);
        assert!(sh("exit 0").is_ok());
        assert!(sh("exit 3").unwrap_err().contains('3'));
        assert!(install(&"no-such-program".into(), &[]).is_err());
    }

    #[test]
    fn nothing_new_changes_nothing() {
        let into = folder("c-into", &[("app", "1")]);
        assert!(replace(&folder("c-new", &[]), &into, &into.join("old"), SOON).is_err());
        assert_eq!(text(&into, "app"), "1");
    }
}
