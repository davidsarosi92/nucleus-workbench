// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! What JDBC needs and the app does not bring, fetched when the user says so:
//! Java, and the drivers of databases. Where from is in `sources.json`, with
//! the sums of what is known; a file of that name in the app's folder goes
//! before it, part by part.

use std::collections::{BTreeMap, HashMap};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::library::{Installed, Library, private_dir};
use crate::maven::{self, Coordinate};
use crate::sort::Progress;

#[derive(Clone, Debug, Deserialize)]
pub struct Sources {
    /// Maven repositories, asked one after another.
    pub maven: Vec<String>,
    /// Where they are searched: each is asked until one answers.
    pub search: Vec<String>,
    pub java: Java,
    pub drivers: Vec<Known>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Java {
    pub version: String,
    /// By system: `macos-aarch64`.
    pub files: HashMap<String, Package>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Package {
    /// The same file at several places.
    pub urls: Vec<String>,
    pub size: u64,
    pub sha256: String,
}

/// A database whose driver is known by name.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Known {
    pub name: String,
    /// How its addresses begin, and one to show.
    pub address: String,
    pub example: String,
    #[serde(default)]
    pub licence: String,
    /// `group:artifact`, with a version or the newest.
    pub maven: String,
    /// The driver's file and those it needs; none: they are looked up.
    #[serde(default)]
    pub files: Vec<Pinned>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Pinned {
    pub maven: String,
    pub size: u64,
    pub sha256: String,
}

/// What a file must be.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Sum {
    /// Known to this build, or to the user's `sources.json`.
    Known(String),
    /// As the repository itself tells.
    Sha256(String),
    Sha1(String),
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Wanted {
    pub name: String,
    pub urls: Vec<String>,
    /// 0: not told.
    pub size: u64,
    pub sum: Sum,
}

/// What would be fetched for a driver: shown before it is.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Plan {
    /// What the driver is called here.
    pub name: String,
    /// `group:artifact:version`.
    pub maven: String,
    pub licence: String,
    /// The driver's own first.
    pub files: Vec<Wanted>,
    /// What it asks for and could not be found.
    pub missing: Vec<String>,
}

/// The Java drivers run with, and the one that can be had.
#[derive(Debug, Serialize)]
pub struct JavaState {
    pub path: Option<PathBuf>,
    pub version: String,
    /// It was fetched by the app.
    pub own: bool,
    pub offer: Option<JavaOffer>,
}

#[derive(Debug, Serialize)]
pub struct JavaOffer {
    pub version: String,
    pub size: u64,
    pub url: String,
}

pub fn system() -> String {
    format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH)
}

/// The built-in sources, with what the user's own file puts in their place.
pub fn sources(data: &Path) -> Result<Sources, String> {
    let mut all: BTreeMap<String, serde_json::Value> =
        serde_json::from_str(include_str!("sources.json")).expect("sources.json");
    let own = data.join("sources.json");
    let wrong = |e: &dyn std::fmt::Display| format!("{}: {e}", own.display());
    match std::fs::read(&own) {
        Ok(b) => {
            let theirs: BTreeMap<String, serde_json::Value> =
                serde_json::from_slice(&b).map_err(|e| wrong(&e))?;
            for (k, v) in theirs {
                match (&*k, v) {
                    // Theirs beside ours: one of the same name in its place.
                    ("drivers", serde_json::Value::Array(mut more)) => {
                        if let Some(serde_json::Value::Array(had)) = all.remove("drivers") {
                            let new: Vec<_> = more.iter().map(|d| d["name"].clone()).collect();
                            more.extend(had.into_iter().filter(|d| !new.contains(&d["name"])));
                        }
                        all.insert(k, more.into());
                    }
                    (_, v) => _ = all.insert(k, v),
                }
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(wrong(&e)),
    }
    let all = serde_json::Value::Object(all.into_iter().collect());
    serde_json::from_value(all).map_err(|e| wrong(&e))
}

// ------------------------------------------------------------- over HTTP

pub(crate) enum Trouble {
    /// The server has no such file.
    Missing,
    Other(String),
}

impl From<Trouble> for String {
    fn from(t: Trouble) -> Self {
        match t {
            Trouble::Missing => "it is not there".into(),
            Trouble::Other(e) => e,
        }
    }
}

pub(crate) struct Web(ureq::Agent);

fn host(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let server = rest.split(['/', '?']).next().unwrap_or(rest);
    server.rsplit('@').next().unwrap_or(server)
}

impl Web {
    pub(crate) fn new() -> Self {
        use ureq::tls::{RootCerts, TlsConfig};
        let config = ureq::Agent::config_builder()
            .user_agent("nucleus-workbench")
            .timeout_connect(Some(Duration::from_secs(15)))
            .timeout_recv_response(Some(Duration::from_secs(30)))
            .timeout_per_read(Some(Duration::from_secs(60)))
            .tls_config(TlsConfig::builder().root_certs(RootCerts::PlatformVerifier).build())
            .build();
        Self(config.into())
    }

    fn told(url: &str, e: ureq::Error) -> Trouble {
        match e {
            ureq::Error::StatusCode(404 | 410) => Trouble::Missing,
            ureq::Error::StatusCode(n) => Trouble::Other(format!("{} answered {n}", host(url))),
            e => Trouble::Other(format!("{} cannot be reached: {e}", host(url))),
        }
    }

    fn open(&self, url: &str) -> Result<ureq::http::Response<ureq::Body>, Trouble> {
        // From https never on to http. Plain http only where the user's own
        // sources name it.
        let request = self.0.get(url).config().https_only(url.starts_with("https:")).build();
        request.call().map_err(|e| Self::told(url, e))
    }

    /// A small text.
    pub(crate) fn text(&self, url: &str, query: &[(&str, &str)]) -> Result<String, Trouble> {
        let mut r = self.0.get(url).config().https_only(url.starts_with("https:"));
        r = r.timeout_global(Some(Duration::from_secs(30)));
        let mut r = r.build();
        for (k, v) in query {
            r = r.query(k, v);
        }
        let mut answer = r.call().map_err(|e| Self::told(url, e))?;
        let body = answer.body_mut().with_config().limit(16 << 20).lossy_utf8(true);
        body.read_to_string().map_err(|e| Self::told(url, e))
    }

    /// How long a file is; 0 if the server does not say.
    pub(crate) fn size(&self, url: &str) -> Result<u64, Trouble> {
        let r = self.0.head(url).config().https_only(url.starts_with("https:")).build();
        let r = r.call().map_err(|e| Self::told(url, e))?;
        let n = r.headers().get("content-length").and_then(|v| v.to_str().ok()?.parse().ok());
        Ok(n.unwrap_or(0))
    }

    /// Writes the file to `to` if it is the one wanted.
    fn file(&self, w: &Wanted, to: &Path, p: &Progress) -> Result<(), String> {
        let mut last = format!("{}: no address to fetch it from", w.name);
        let begun = p.done.load(Ordering::Relaxed);
        for url in &w.urls {
            p.done.store(begun, Ordering::Relaxed);
            match self.one(w, url, to, p) {
                Ok(()) => return Ok(()),
                Err(e) if p.stop.load(Ordering::Relaxed) => return Err(e),
                Err(e) => last = format!("{}: {e}", w.name),
            }
        }
        Err(last)
    }

    fn one(&self, w: &Wanted, url: &str, to: &Path, p: &Progress) -> Result<(), String> {
        /// What no driver is as large as.
        const MOST: u64 = 1 << 30;
        let text = |e: std::io::Error| e.to_string();
        let most = if w.size > 0 { w.size } else { MOST };
        let mut from = self.open(url)?.into_body().into_reader();
        let mut out = std::fs::File::create(to).map_err(text)?;
        let (mut sha256, mut had, mut b) = (Sha256::new(), 0u64, vec![0; 1 << 16]);
        let mut sha1 = ring::digest::Context::new(&ring::digest::SHA1_FOR_LEGACY_USE_ONLY);
        loop {
            let n = from.read(&mut b).map_err(|e| format!("{}: {e}", host(url)))?;
            if n == 0 {
                break;
            }
            had += n as u64;
            if had > most {
                return Err("it is longer than it should be: it is not used".into());
            }
            sha256.update(&b[..n]);
            sha1.update(&b[..n]);
            out.write_all(&b[..n]).map_err(text)?;
            p.step(n).map_err(text)?;
        }
        out.sync_all().map_err(text)?;
        let hex = |b: &[u8]| b.iter().map(|b| format!("{b:02x}")).collect::<String>();
        let (wanted, is) = match &w.sum {
            Sum::Known(s) | Sum::Sha256(s) => (s, hex(&sha256.finalize())),
            Sum::Sha1(s) => (s, hex(sha1.finish().as_ref())),
        };
        if !wanted.eq_ignore_ascii_case(&is) {
            return Err(format!("what {} gave is not the file it should be: it is not used", host(url)));
        }
        Ok(())
    }
}

/// A folder for what is on its way, gone with this.
struct Work(PathBuf);

impl Work {
    fn new(data: &Path, what: &str) -> Result<Self, String> {
        static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = N.fetch_add(1, Ordering::Relaxed);
        let p = data.join(format!(".{what}-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        private_dir(data).and_then(|()| private_dir(&p)).map_err(|e| format!("{}: {e}", p.display()))?;
        Ok(Self(p))
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn note(p: &Progress, what: &str) {
    *crate::store::lock(&p.note) = what.into();
}

// ------------------------------------------------------------------ Java

fn java_in(folder: &Path) -> Option<PathBuf> {
    let exe = if cfg!(windows) { "java.exe" } else { "java" };
    ["bin", "Contents/Home/bin"].map(|b| folder.join(b).join(exe)).into_iter().find(|p| p.is_file())
}

/// The Java fetched before, if there is one.
pub(crate) fn own_java(data: &Path) -> Option<PathBuf> {
    let mut all: Vec<PathBuf> =
        std::fs::read_dir(data.join("java")).ok()?.flatten().map(|d| d.path()).collect();
    all.retain(|p| !p.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.')));
    all.sort_by(|a, b| {
        let of = |p: &Path| p.file_name().unwrap_or_default().to_string_lossy().into_owned();
        maven::compare(&of(b), &of(a))
    });
    all.iter().find_map(|p| java_in(p))
}

pub fn java_state(library: &Library) -> Result<JavaState, String> {
    let java = sources(library.data())?.java;
    let path = library.java().ok();
    let own = own_java(library.data());
    let version = path.as_deref().and_then(crate::library::java_version).unwrap_or_default();
    let have = library.data().join("java").join(&java.version);
    let offer = java.files.get(&system()).filter(|_| java_in(&have).is_none()).map(|f| JavaOffer {
        version: java.version.clone(),
        size: f.size,
        url: f.urls.first().cloned().unwrap_or_default(),
    });
    Ok(JavaState { own: own.is_some() && own == path, path, version, offer })
}

/// Fetches Java into the app's own folder; nothing else on the computer
/// changes.
pub fn java(library: &Library, p: &Progress) -> Result<PathBuf, String> {
    let java = sources(library.data())?.java;
    let f = java
        .files
        .get(&system())
        .ok_or("there is no Java to download for this system: install Java 17 or newer")?;
    if !maven::plain(&java.version) {
        return Err(format!("{:?} is no version of Java", java.version));
    }
    let root = library.data().join("java");
    let to = root.join(&java.version);
    if let Some(p) = java_in(&to) {
        return Ok(p);
    }
    private_dir(&root).map_err(|e| format!("{}: {e}", root.display()))?;
    let work = Work::new(&root, "java")?;
    let name = f.urls.first().and_then(|u| u.rsplit('/').next()).unwrap_or("java").to_string();
    p.of.fetch_add(f.size, Ordering::Relaxed);
    note(p, &format!("Java {}", java.version));
    let archive = work.0.join("package");
    let w = Wanted { name, urls: f.urls.clone(), size: f.size, sum: Sum::Known(f.sha256.clone()) };
    Web::new().file(&w, &archive, p)?;
    let new = work.0.join("new");
    private_dir(&new).map_err(|e| e.to_string())?;
    crate::update::unpack(&archive, &new)?;
    // One folder, with Java in it.
    let one = std::fs::read_dir(&new).map_err(|e| e.to_string())?.flatten().map(|d| d.path());
    let one =
        one.filter(|d| d.is_dir()).find(|d| java_in(d).is_some()).ok_or("the package is not as expected")?;
    let begins = java_in(&one).and_then(|j| crate::library::java_version(&j));
    if begins.is_none() {
        return Err(
            "the Java that was downloaded does not start on this system: install Java 17 or newer".into()
        );
    }
    if let Err(e) = std::fs::rename(&one, &to) {
        // Another window was faster.
        return java_in(&to).ok_or_else(|| format!("{}: {e}", to.display()));
    }
    java_in(&to).ok_or_else(|| "the package is not as expected".into())
}

/// Removes the Java the app fetched.
pub fn remove_java(data: &Path) -> Result<(), String> {
    match std::fs::remove_dir_all(data.join("java")) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
        _ => Ok(()),
    }
}

// --------------------------------------------------------------- drivers

/// What to fetch for `what`: a known database's name, or
/// `group:artifact[:version]`.
pub fn plan(data: &Path, what: &str, p: &Progress) -> Result<Plan, String> {
    let s = sources(data)?;
    let known = s.drivers.iter().find(|d| d.name.eq_ignore_ascii_case(what.trim()));
    if let Some(k) = known.filter(|k| !k.files.is_empty()) {
        let files = k.files.iter().map(|f| {
            let c = Coordinate::read(&f.maven)?;
            Ok(Wanted {
                name: c.file(),
                urls: s.maven.iter().map(|m| c.url(m)).collect(),
                size: f.size,
                sum: Sum::Known(f.sha256.clone()),
            })
        });
        let files = files.collect::<Result<_, String>>()?;
        return Ok(Plan {
            name: k.name.clone(),
            maven: k.maven.clone(),
            licence: k.licence.clone(),
            files,
            missing: Vec::new(),
        });
    }
    let what = known.map_or(what.trim(), |k| &k.maven);
    if !what.contains(':') {
        return Err(format!("no driver is known as {what:?}: name it as group:artifact, as Maven does"));
    }
    let mut plan = maven::plan(&s, what, p)?;
    if let Some(k) = known {
        plan.name = k.name.clone();
    }
    Ok(plan)
}

/// Fetches what `plan` names and adds it as a driver; Java too, if there is
/// none to run it with.
pub fn driver(library: &Library, plan: &Plan, p: &Progress) -> Result<Installed, String> {
    let size: u64 = plan.files.iter().map(|f| f.size).sum();
    p.of.fetch_add(size, Ordering::Relaxed);
    if library.java().is_err() {
        java(library, p)?;
    }
    let work = Work::new(library.data(), "drivers")?;
    let web = Web::new();
    let mut jars = Vec::new();
    for f in &plan.files {
        if !maven::plain(&f.name) {
            return Err(format!("{:?} is no name for a file", f.name));
        }
        note(p, &f.name);
        let to = work.0.join(&f.name);
        web.file(f, &to, p)?;
        jars.push(to);
    }
    library.add_from(&jars, None, Some((&plan.name, &plan.maven)))
}
