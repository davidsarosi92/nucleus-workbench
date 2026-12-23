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
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct StoredFile {
    pub name: String,
    pub sha256: String,
}

pub struct Library {
    root: PathBuf,
}

/// The workbench's own folder on this system.
pub fn data_dir() -> Result<PathBuf, String> {
    let var = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    if let Some(d) = var("WORKBENCH_DATA") {
        return Ok(d);
    }
    let base = if cfg!(target_os = "macos") {
        var("HOME").map(|h| h.join("Library/Application Support"))
    } else if cfg!(windows) {
        var("LOCALAPPDATA")
    } else {
        var("XDG_DATA_HOME").or_else(|| var("HOME").map(|h| h.join(".local/share")))
    };
    base.map(|b| b.join("nucleus-workbench")).ok_or_else(|| "no folder for the app's data".into())
}

/// Makes a folder only this user may enter.
pub(crate) fn private_dir(p: &Path) -> io::Result<()> {
    std::fs::create_dir_all(p)?;
    #[cfg(unix)]
    std::fs::set_permissions(p, std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
    Ok(())
}

fn hash(p: &Path) -> io::Result<String> {
    let mut h = Sha256::new();
    let (mut f, mut b) = (std::fs::File::open(p)?, vec![0; 1 << 16]);
    while let n @ 1.. = io::Read::read(&mut f, &mut b)? {
        h.update(&b[..n]);
    }
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// A Java to run drivers with: 17 or newer.
pub fn java() -> Result<PathBuf, String> {
    let exe = if cfg!(windows) { "java.exe" } else { "java" };
    let mut all: Vec<PathBuf> = Vec::new();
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
    let version = |p: &Path| -> Option<u32> {
        let o = Command::new(p).arg("-version").output().ok()?;
        let text = String::from_utf8_lossy(&o.stderr).into_owned();
        text.split('"').nth(1)?.split(['.', '-', '+']).next()?.parse().ok()
    };
    all.into_iter()
        .find(|p| p.is_file() && version(p).is_some_and(|v| v >= 17))
        .ok_or_else(|| "JDBC drivers need Java 17 or newer, and none was found on this computer".into())
}

impl Library {
    pub fn open(data: &Path) -> Result<Self, String> {
        let root = data.join("drivers");
        private_dir(data)
            .and_then(|()| private_dir(&root))
            .map_err(|e| format!("{}: {e}", root.display()))?;
        Ok(Self { root })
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
        if jars.is_empty() {
            return Err("no file given".into());
        }
        let at = |p: &Path, e: io::Error| format!("{}: {e}", p.display());
        let o = Command::new(java()?)
            .arg("-cp")
            .arg(self.host()?)
            .args(["wb.Host", "--inspect"])
            .args(jars)
            .output()
            .map_err(|e| e.to_string())?;
        if !o.status.success() {
            let why = String::from_utf8_lossy(&o.stderr);
            return Err(format!("not a driver's jar: {}", why.lines().next().unwrap_or("unreadable")));
        }
        let text = String::from_utf8_lossy(&o.stdout);
        let first = |k: &str| {
            text.lines().filter_map(|l| l.split_once('\t')).find(|(n, _)| *n == k).map(|(_, v)| v.to_string())
        };
        let class = class
            .map(str::to_string)
            .or_else(|| first("class"))
            .ok_or("these files declare no JDBC driver; add the driver's own jar, or give its class")?;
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
            name: first("title").unwrap_or_else(|| class.clone()),
            version: first("version").unwrap_or_default(),
            class,
            files,
        };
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
