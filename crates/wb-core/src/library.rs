// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! The drivers the user brought: jars copied into the workbench's own
//! folder, known by their contents' hash. A file changed since is not run.

use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

static HOST: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/host.jar"));

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Installed {
    /// From its files' hashes: the same files are one driver.
    pub id: String,
    pub name: String,
    pub version: String,
    pub class: String,
    pub files: Vec<StoredFile>,
    /// Where it was fetched from, as Maven names it; none: the user's files.
    #[serde(default)]
    pub maven: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct StoredFile {
    pub name: String,
    pub sha256: String,
}

pub struct Library {
    root: PathBuf,
}

pub use crate::place::data_dir;

/// Makes a folder only this user may enter.
pub(crate) fn private_dir(p: &Path) -> io::Result<()> {
    std::fs::create_dir_all(p)?;
    #[cfg(unix)]
    std::fs::set_permissions(p, std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
    Ok(())
}

pub(crate) fn hash(p: &Path) -> io::Result<String> {
    let mut h = Sha256::new();
    let (mut f, mut b) = (std::fs::File::open(p)?, vec![0; 1 << 16]);
    while let n @ 1.. = io::Read::read(&mut f, &mut b)? {
        h.update(&b[..n]);
    }
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// The release of the Java at `p`: 17.
fn java_release(p: &Path) -> Option<u32> {
    java_version(p)?.split(['.', '-', '+']).next()?.parse().ok()
}

/// As it tells it: 17.0.15.
pub(crate) fn java_version(p: &Path) -> Option<String> {
    let mut c = Command::new(p);
    c.arg("-version").stdin(std::process::Stdio::null());
    windowless(&mut c);
    let text = String::from_utf8_lossy(&c.output().ok()?.stderr).into_owned();
    Some(text.split('"').nth(1)?.to_string())
}

/// On Windows a program of the console would open one.
pub(crate) fn windowless(_c: &mut Command) {
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(_c, 0x0800_0000);
}

/// A Java to run drivers with, 17 or newer: the one the app fetched, for that
/// was asked for; else the computer's.
fn java(data: &Path) -> Result<PathBuf, String> {
    let exe = if cfg!(windows) { "java.exe" } else { "java" };
    let mut all: Vec<PathBuf> = Vec::new();
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    all.extend(crate::fetch::own_java(data));
    #[cfg(any(target_os = "android", target_os = "ios"))]
    let _ = data;
    all.extend(std::env::var_os("JAVA_HOME").map(|h| PathBuf::from(h).join("bin").join(exe)));
    if cfg!(target_os = "macos") {
        // An app started from the Finder has no shell's PATH.
        if let Ok(o) = Command::new("/usr/libexec/java_home").args(["-v", "17+"]).output()
            && o.status.success()
        {
            all.push(Path::new(String::from_utf8_lossy(&o.stdout).trim()).join("bin/java"));
        }
        for h in ["/opt/homebrew/opt", "/usr/local/opt"] {
            all.extend(
                ["openjdk", "openjdk@21", "openjdk@17"].map(|v| Path::new(h).join(v).join("bin/java")),
            );
        }
    }
    all.extend(std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()).map(|p| p.join(exe)));
    all.into_iter().find(|p| p.is_file() && java_release(p).is_some_and(|v| v >= 17)).ok_or_else(|| {
        "JDBC drivers need Java 17 or newer, and none was found on this computer: download it in the \
             settings, under Drivers"
            .into()
    })
}

impl Library {
    pub fn open(data: &Path) -> Result<Self, String> {
        let root = data.join("drivers");
        private_dir(data)
            .and_then(|()| private_dir(&root))
            .map_err(|e| format!("{}: {e}", root.display()))?;
        Ok(Self { root })
    }

    /// The app's folder, which the drivers' is in.
    pub(crate) fn data(&self) -> &Path {
        self.root.parent().expect("it is in one")
    }

    pub fn java(&self) -> Result<PathBuf, String> {
        java(self.data())
    }

    /// The host's jar, written anew when it is not this build's.
    pub fn host(&self) -> Result<PathBuf, String> {
        if HOST.is_empty() {
            return Err("this build has no JDBC support (no JDK when it was built)".into());
        }
        let p = self.root.join("host.jar");
        if std::fs::read(&p).ok().as_deref() != Some(HOST) {
            // Whole or not at all: another window may be starting it.
            let new = self.root.join(format!("host.{}.new", std::process::id()));
            std::fs::write(&new, HOST).and_then(|()| std::fs::rename(&new, &p)).map_err(|e| e.to_string())?;
        }
        Ok(p)
    }

    pub fn list(&self) -> Vec<Installed> {
        let mut all: Vec<Installed> = std::fs::read_dir(&self.root)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|d| std::fs::read(d.path().join("driver.json")).ok())
            .filter_map(|b| serde_json::from_slice(&b).ok())
            .collect();
        all.sort_by(|a, b| (&a.name, &a.version).cmp(&(&b.name, &b.version)));
        all
    }

    /// Takes the jars in; `class` when they declare none themselves.
    pub fn add(&self, jars: &[PathBuf], class: Option<&str>) -> Result<Installed, String> {
        self.add_from(jars, class, None)
    }

    /// What the host tells of files: `class`, `title`, `version`, and by its
    /// number which one `declares` a driver.
    fn inspect(&self, jars: &[PathBuf]) -> Result<Vec<(String, String)>, String> {
        let mut c = Command::new(self.java()?);
        c.arg("-cp").arg(self.host()?).args(["wb.Host", "--inspect"]).args(jars);
        windowless(&mut c);
        let o = c.output().map_err(|e| e.to_string())?;
        if !o.status.success() {
            let why = String::from_utf8_lossy(&o.stderr);
            let why = why.lines().next().unwrap_or("unreadable");
            return Err(format!("not a driver's jar: {why}"));
        }
        let text = String::from_utf8_lossy(&o.stdout);
        Ok(text
            .lines()
            .filter_map(|l| l.split_once('\t'))
            .map(|(k, v)| (k.into(), v.trim().into()))
            .collect())
    }

    /// Adds files given together: each that is a driver as one, with those
    /// that are none beside it, as what it needs.
    pub fn add_all(&self, jars: &[PathBuf]) -> Result<Vec<Installed>, String> {
        let told = self.inspect(jars)?;
        let drivers: Vec<usize> = (told.iter().filter(|(k, _)| k == "declares"))
            .filter_map(|(_, n)| n.parse::<usize>().ok()?.checked_sub(1))
            .collect();
        if drivers.len() < 2 {
            return Ok(vec![self.add(jars, None)?]);
        }
        let others = || (0..jars.len()).filter(|i| !drivers.contains(i));
        let each = drivers.iter().map(|d| {
            let its: Vec<PathBuf> = std::iter::once(*d).chain(others()).map(|i| jars[i].clone()).collect();
            self.add(&its, None)
        });
        each.collect()
    }

    pub(crate) fn add_from(
        &self,
        jars: &[PathBuf],
        class: Option<&str>,
        // Its name here and its `group:artifact:version`.
        from: Option<(&str, &str)>,
    ) -> Result<Installed, String> {
        if jars.is_empty() {
            return Err("no file given".into());
        }
        let at = |p: &Path, e: io::Error| format!("{}: {e}", p.display());
        let told = self.inspect(jars)?;
        let first = |k: &str| told.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone());
        let class = class
            .map(str::to_string)
            .or_else(|| first("class"))
            .ok_or("there is no JDBC driver in these files: add the driver's own .jar too")?;
        let mut files = Vec::new();
        for j in jars {
            let name = j.file_name().ok_or("a file is needed")?.to_string_lossy().into_owned();
            if files.iter().any(|f: &StoredFile| f.name == name) {
                return Err(format!("{name} is given twice"));
            }
            files.push(StoredFile { name, sha256: hash(j).map_err(|e| at(j, e))? });
        }
        let mut sums: Vec<_> = files.iter().map(|f| &*f.sha256).collect();
        sums.sort_unstable();
        let id: String =
            Sha256::digest(sums.concat() + &class)[..8].iter().map(|b| format!("{b:02x}")).collect();
        let d = Installed {
            id: id.clone(),
            name: match from {
                Some((name, _)) => name.into(),
                None => first("title").unwrap_or_else(|| class.clone()),
            },
            version: match from.and_then(|(_, maven)| maven.split(':').nth(2)) {
                Some(v) => v.into(),
                None => first("version").unwrap_or_default(),
            },
            class,
            files,
            maven: from.map(|(_, maven)| maven.into()),
        };
        // There already, whole: written over, it would break what runs from it.
        if self.files(&id).is_ok() {
            return Ok(d);
        }
        let dir = self.root.join(&id);
        private_dir(&dir).map_err(|e| at(&dir, e))?;
        for (j, f) in jars.iter().zip(&d.files) {
            let to = dir.join(&f.name);
            std::fs::copy(j, &to).map_err(|e| at(&to, e))?;
        }
        // Last: without it the folder is no driver.
        let json = serde_json::to_vec_pretty(&d).map_err(|e| e.to_string())?;
        std::fs::write(dir.join("driver.json"), json).map_err(|e| at(&dir, e))?;
        self.files(&id)?; // what was copied is what was hashed
        Ok(d)
    }

    pub fn remove(&self, id: &str) -> Result<(), String> {
        let d = self.find(id)?;
        std::fs::remove_dir_all(self.root.join(d.id)).map_err(|e| e.to_string())
    }

    fn find(&self, id: &str) -> Result<Installed, String> {
        self.list().into_iter().find(|d| d.id == id).ok_or_else(|| "this driver is not installed".into())
    }

    /// The driver and its jars, unchanged since they were added.
    pub fn files(&self, id: &str) -> Result<(Installed, Vec<PathBuf>), String> {
        let d = self.find(id)?;
        let mut out = Vec::new();
        for f in &d.files {
            let p = self.root.join(&d.id).join(&f.name);
            if hash(&p).ok().as_ref() != Some(&f.sha256) {
                return Err(format!(
                    "{} has changed since it was added: remove the driver and add it again",
                    f.name
                ));
            }
            out.push(p);
        }
        Ok((d, out))
    }
}
