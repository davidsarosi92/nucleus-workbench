// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! Drivers in Maven repositories: searched, their versions listed, and what
//! else each needs found out from its POMs, by Maven's rules as far as
//! drivers use them: parents, properties, managed versions, BOMs, exclusions,
//! ranges; the nearest version wins.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::Rc;
use std::sync::atomic::Ordering::Relaxed;

use serde::Serialize;

use crate::fetch::{Plan, Sources, Sum, Trouble, Wanted, Web};
use crate::sort::Progress;

/// What may be part of an address and of a file's name.
pub(crate) fn plain(s: &str) -> bool {
    !s.is_empty()
        && !s.starts_with('.')
        && !s.contains("..")
        && s.chars().all(|c| c.is_ascii_alphanumeric() || "._-+".contains(c))
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) struct Coordinate {
    group: String,
    artifact: String,
    /// Empty: the newest.
    version: String,
    classifier: String,
}

impl Coordinate {
    /// `group:artifact[:version[:classifier]]`.
    pub(crate) fn read(s: &str) -> Result<Self, String> {
        let parts: Vec<&str> = s.trim().split(':').collect();
        if !(2..=4).contains(&parts.len()) || !parts.iter().all(|p| plain(p)) {
            return Err(format!("{s:?} is not as Maven names things: group:artifact:version"));
        }
        let at = |n: usize| parts.get(n).unwrap_or(&"").to_string();
        Ok(Self { group: at(0), artifact: at(1), version: at(2), classifier: at(3) })
    }

    fn folder(&self, base: &str) -> String {
        format!("{}/{}/{}", base.trim_end_matches('/'), self.group.replace('.', "/"), self.artifact)
    }

    pub(crate) fn file(&self) -> String {
        let of = if self.classifier.is_empty() { String::new() } else { format!("-{}", self.classifier) };
        format!("{}-{}{of}.jar", self.artifact, self.version)
    }

    pub(crate) fn url(&self, base: &str) -> String {
        format!("{}/{}/{}", self.folder(base), self.version, self.file())
    }

    fn pom(&self, base: &str) -> String {
        format!("{}/{}/{}-{}.pom", self.folder(base), self.version, self.artifact, self.version)
    }

    fn told(&self) -> String {
        format!("{}:{}:{}", self.group, self.artifact, self.version)
    }
}

// -------------------------------------------------------------- versions

/// Words and numbers by themselves: `1.0.jre11` is 1, 0, jre, 11.
fn parts(v: &str) -> Vec<Result<u64, String>> {
    let mut out: Vec<Result<u64, String>> = Vec::new();
    for word in v.to_ascii_lowercase().split(['.', '-', '_', '+']) {
        let mut rest = word;
        while let Some(c) = rest.chars().next() {
            let digits = c.is_ascii_digit();
            let end = rest.find(|c: char| c.is_ascii_digit() != digits).unwrap_or(rest.len());
            let (one, more) = rest.split_at(end);
            out.push(one.parse().map_err(|_| one.to_string()));
            rest = more;
        }
    }
    out
}

/// Which version is the older one.
pub(crate) fn compare(a: &str, b: &str) -> Ordering {
    // A word after the same numbers: before the release, or beside it.
    let word = |w: &str| match w {
        "alpha" | "a" => 0,
        "beta" | "b" => 1,
        "milestone" | "m" => 2,
        "rc" | "cr" => 3,
        "snapshot" | "preview" | "ea" | "pre" => 4,
        "" | "final" | "ga" | "release" => 5,
        _ => 6,
    };
    let (a, b) = (parts(a), parts(b));
    for i in 0..a.len().max(b.len()) {
        let none = Ok(0);
        let (x, y) = (a.get(i), b.get(i));
        let o = match (x.unwrap_or(&none), y.unwrap_or(&none)) {
            (Ok(x), Ok(y)) => x.cmp(y),
            (Err(x), Err(y)) => word(x).cmp(&word(y)).then_with(|| x.cmp(y)),
            (Err(w), Ok(_)) if y.is_none() => word(w).cmp(&5),
            (Ok(_), Err(w)) if x.is_none() => 5.cmp(&word(w)),
            (Err(_), Ok(_)) => Ordering::Less,
            (Ok(_), Err(_)) => Ordering::Greater,
        };
        if o != Ordering::Equal {
            return o;
        }
    }
    Ordering::Equal
}

/// Not one that is still tried out.
fn stable(v: &str) -> bool {
    let parts = parts(v);
    // By their day, as the oldest ones of some were.
    let day = matches!(parts.first(), Some(Ok(n)) if *n > 19_000_000);
    const TRIED: &[&str] = &[
        "alpha",
        "a",
        "beta",
        "b",
        "milestone",
        "m",
        "rc",
        "cr",
        "snapshot",
        "preview",
        "ea",
        "pre",
        "dev",
        "test",
        "special",
        "incubating",
        "nightly",
    ];
    !day && !parts.iter().any(|p| matches!(p, Err(w) if TRIED.contains(&&**w)))
}

/// Whether `v` is in a range as `[1.0,2.0)`, several with commas between.
fn within(range: &str, v: &str) -> bool {
    let mut rest = range.trim();
    while let Some(open) = rest.chars().next().filter(|c| matches!(c, '[' | '(')) {
        let Some(end) = rest.find([']', ')']) else { return false };
        let (from, to) = rest[1..end].split_once(',').unwrap_or((&rest[1..end], &rest[1..end]));
        let low = from.trim().is_empty()
            || match compare(v, from.trim()) {
                Ordering::Equal => open == '[',
                o => o == Ordering::Greater,
            };
        let high = to.trim().is_empty()
            || match compare(v, to.trim()) {
                Ordering::Equal => rest[end..].starts_with(']'),
                o => o == Ordering::Less,
            };
        if low && high {
            return true;
        }
        rest = rest[end + 1..].trim_start_matches([',', ' ']);
    }
    false
}

// ------------------------------------------------------------------ POMs

#[derive(Debug, Default)]
struct Node {
    name: String,
    text: String,
    children: Vec<Node>,
}

impl Node {
    fn read(xml: &str) -> Result<Self, String> {
        use quick_xml::events::Event;
        let bad = |e: &dyn std::fmt::Display| format!("not as expected: {e}");
        let mut r = quick_xml::Reader::from_str(xml);
        let mut open = vec![Node::default()];
        loop {
            let event = r.read_event().map_err(|e| bad(&e))?;
            let last = open.len() - 1;
            match event {
                Event::Start(e) => {
                    if open.len() > 100 {
                        return Err(bad(&"too deep"));
                    }
                    let name = e.local_name().as_ref().to_string();
                    open.push(Node { name, ..Self::default() });
                }
                Event::End(_) => {
                    let mut done = open.pop().expect("the one begun");
                    done.text = done.text.trim().into();
                    open.last_mut().ok_or_else(|| bad(&"an end too many"))?.children.push(done);
                }
                Event::Empty(e) => {
                    let name = e.local_name().as_ref().to_string();
                    open[last].children.push(Node { name, ..Self::default() });
                }
                Event::Text(t) => open[last].text.push_str(&t.xml10_content()),
                Event::CData(t) => open[last].text.push_str(&t.xml10_content()),
                Event::GeneralRef(e) => {
                    let c = match e.resolve_char_ref() {
                        Ok(Some(c)) => c.to_string(),
                        _ => match &*e.xml10_content() {
                            "amp" => "&",
                            "lt" => "<",
                            "gt" => ">",
                            "quot" => "\"",
                            "apos" => "'",
                            _ => "",
                        }
                        .into(),
                    };
                    open[last].text.push_str(&c);
                }
                Event::Eof => break,
                _ => {}
            }
        }
        if open.len() != 1 {
            return Err(bad(&"it ends too early"));
        }
        open.pop().and_then(|mut n| n.children.pop()).ok_or_else(|| bad(&"it is empty"))
    }

    fn child(&self, name: &str) -> Option<&Node> {
        self.children.iter().find(|c| c.name == name)
    }

    fn of(&self, name: &str) -> &str {
        self.child(name).map_or("", |c| &c.text)
    }

    fn list<'a>(&'a self, path: &[&str]) -> impl Iterator<Item = &'a Node> {
        let mut at = Some(self);
        for p in path {
            at = at.and_then(|n| n.child(p));
        }
        at.into_iter().flat_map(|n| &n.children)
    }
}

#[derive(Clone, Debug, Default)]
struct Dependency {
    at: Coordinate,
    scope: String,
    kind: String,
    optional: bool,
    /// `group:artifact`, either may be `*`.
    without: Vec<(String, String)>,
}

impl Dependency {
    fn key(&self) -> (String, String, String) {
        (self.at.group.clone(), self.at.artifact.clone(), self.at.classifier.clone())
    }
}

/// A POM with what it has from its parents, its properties put in.
#[derive(Debug, Default)]
struct Pom {
    packaging: String,
    licence: String,
    dependencies: Vec<Dependency>,
    managed: HashMap<(String, String, String), Dependency>,
}

/// With `${…}` filled in, as far as they are known.
fn filled(s: &str, properties: &HashMap<String, String>) -> String {
    let mut out = s.to_string();
    for _ in 0..20 {
        let Some(from) = out.find("${") else { break };
        let Some(end) = out[from..].find('}') else { break };
        let Some(v) = properties.get(&out[from + 2..from + end]) else { break };
        out.replace_range(from..=from + end, v);
    }
    out
}

struct Repository<'a> {
    web: Web,
    bases: &'a [String],
    progress: &'a Progress,
    poms: HashMap<Coordinate, Rc<Pom>>,
    versions: HashMap<(String, String), Vec<String>>,
}

impl<'a> Repository<'a> {
    fn new(bases: &'a [String], progress: &'a Progress) -> Self {
        Self { web: Web::new(), bases, progress, poms: HashMap::new(), versions: HashMap::new() }
    }

    /// The first repository's that has it.
    fn text(&self, of: impl Fn(&str) -> String) -> Result<String, Trouble> {
        let mut last = Trouble::Missing;
        for b in self.bases {
            if self.progress.stop.load(Relaxed) {
                return Err(Trouble::Other("stopped".into()));
            }
            match self.web.text(&of(b), &[]) {
                Err(Trouble::Missing) => {}
                Err(e) => last = e,
                Ok(t) => return Ok(t),
            }
        }
        Err(last)
    }

    /// From the newest to the oldest.
    fn versions(&mut self, c: &Coordinate) -> Result<Vec<String>, String> {
        let key = (c.group.clone(), c.artifact.clone());
        if let Some(v) = self.versions.get(&key) {
            return Ok(v.clone());
        }
        let xml = self.text(|b| format!("{}/maven-metadata.xml", c.folder(b))).map_err(|e| match e {
            Trouble::Missing => format!("{}:{} is in no repository", c.group, c.artifact),
            Trouble::Other(e) => e,
        })?;
        let n = Node::read(&xml)?;
        let mut all: Vec<String> = n
            .list(&["versioning", "versions"])
            .filter(|v| v.name == "version" && plain(&v.text))
            .map(|v| v.text.clone())
            .collect();
        all.sort_by(|a, b| compare(b, a));
        self.versions.insert(key, all.clone());
        Ok(all)
    }

    fn newest(&mut self, c: &Coordinate, fits: impl Fn(&str) -> bool) -> Result<String, String> {
        let all = self.versions(c)?;
        let found = all.iter().find(|v| stable(v) && fits(v)).or_else(|| all.iter().find(|v| fits(v)));
        found.cloned().ok_or_else(|| format!("{}:{} has no version that fits", c.group, c.artifact))
    }

    fn pom(&mut self, c: &Coordinate, deep: usize) -> Result<Rc<Pom>, String> {
        let key = Coordinate { classifier: String::new(), ..c.clone() };
        if let Some(p) = self.poms.get(&key) {
            return Ok(Rc::clone(p));
        }
        if deep > 20 {
            return Err(format!("{}: its parents have no end", c.told()));
        }
        // It and its parents, itself first.
        let mut line: Vec<Node> = Vec::new();
        let mut at = key.clone();
        loop {
            let xml = self.text(|b| at.pom(b)).map_err(|e| format!("{}: {}", at.told(), String::from(e)))?;
            let n = Node::read(&xml).map_err(|e| format!("{}: {e}", at.told()))?;
            let parent = n.child("parent").map(|p| {
                let of = |k: &str| p.of(k).to_string();
                Coordinate {
                    group: of("groupId"),
                    artifact: of("artifactId"),
                    version: of("version"),
                    classifier: String::new(),
                }
            });
            line.push(n);
            let Some(parent) = parent else { break };
            if line.len() > 20 || ![&parent.group, &parent.artifact, &parent.version].iter().all(|p| plain(p))
            {
                return Err(format!("{}: its parent cannot be made out", c.told()));
            }
            at = parent;
        }
        let mut properties = HashMap::new();
        for n in line.iter().rev() {
            for p in n.list(&["properties"]) {
                properties.insert(p.name.clone(), p.text.clone());
            }
        }
        if let Some(p) = line[0].child("parent") {
            for (k, v) in [("groupId", "groupId"), ("version", "version"), ("artifactId", "artifactId")] {
                properties.insert(format!("project.parent.{k}"), p.of(v).into());
            }
        }
        for (k, v) in [("groupId", &c.group), ("artifactId", &c.artifact), ("version", &c.version)] {
            for before in ["project.", "pom.", ""] {
                properties.entry(format!("{before}{k}")).or_insert_with(|| v.clone());
            }
        }
        let read = |d: &Node| {
            let of = |k: &str| filled(d.of(k), &properties);
            Dependency {
                at: Coordinate {
                    group: of("groupId"),
                    artifact: of("artifactId"),
                    version: of("version"),
                    classifier: of("classifier"),
                },
                scope: of("scope"),
                kind: of("type"),
                optional: of("optional") == "true",
                without: d
                    .list(&["exclusions"])
                    .map(|e| (e.of("groupId").into(), e.of("artifactId").into()))
                    .collect(),
            }
        };
        let mut pom = Pom {
            packaging: line[0].of("packaging").into(),
            licence: line
                .iter()
                .map(|n| {
                    n.list(&["licenses"]).map(|l| l.of("name")).filter(|n| !n.is_empty()).collect::<Vec<_>>()
                })
                .find(|l| !l.is_empty())
                .map(|l| l.join(", "))
                .unwrap_or_default(),
            ..Pom::default()
        };
        let mut boms = Vec::new();
        for n in &line {
            for d in n.list(&["dependencies"]).map(read) {
                if !pom.dependencies.iter().any(|had| had.key() == d.key()) {
                    pom.dependencies.push(d);
                }
            }
            for d in n.list(&["dependencyManagement", "dependencies"]).map(read) {
                if d.scope == "import" {
                    boms.push(d.at);
                } else {
                    pom.managed.entry(d.key()).or_insert(d);
                }
            }
        }
        for b in boms {
            // One that cannot be had is missed only if a version hangs on it.
            if let Ok(b) = self.pom(&b, deep + 1) {
                for (k, d) in &b.managed {
                    pom.managed.entry(k.clone()).or_insert_with(|| d.clone());
                }
            }
        }
        let pom = Rc::new(pom);
        self.poms.insert(key, Rc::clone(&pom));
        Ok(pom)
    }

    /// What goes with `root`, itself first, and what could not be found.
    fn closure(&mut self, root: &Coordinate) -> Result<(Vec<Coordinate>, Vec<String>), String> {
        const MOST: usize = 300;
        let first = self.pom(root, 0)?;
        let mut out = vec![root.clone()];
        let mut missing = Vec::new();
        let mut seen: HashSet<(String, String, String)> =
            [(root.group.clone(), root.artifact.clone(), root.classifier.clone())].into();
        type Without = Rc<Vec<(String, String)>>;
        let mut next: VecDeque<(Rc<Pom>, Without)> = [(Rc::clone(&first), Without::default())].into();
        while let Some((pom, without)) = next.pop_front() {
            for d in &pom.dependencies {
                let key = d.key();
                let own = pom.managed.get(&key);
                // The root's word on a version goes before the nearer one's.
                let above = (!Rc::ptr_eq(&pom, &first)).then(|| first.managed.get(&key)).flatten();
                let or = |mine: &str, of: fn(&Dependency) -> &str| {
                    let mine = if mine.is_empty() { own.map_or("", of) } else { mine };
                    mine.to_string()
                };
                let scope = or(&d.scope, |m| &m.scope);
                if d.optional || !matches!(&*scope, "" | "compile" | "runtime") {
                    continue;
                }
                let kind = or(&d.kind, |m| &m.kind);
                if !matches!(&*kind, "" | "jar" | "bundle") {
                    continue;
                }
                let is = |p: &str, v: &str| p == "*" || p == v;
                if without.iter().any(|(g, a)| is(g, &d.at.group) && is(a, &d.at.artifact))
                    || !seen.insert(key)
                {
                    continue;
                }
                let mut c = d.at.clone();
                c.version = match above.map(|a| &*a.at.version).filter(|v| !v.is_empty()) {
                    Some(v) => v.into(),
                    None => or(&d.at.version, |m| &m.at.version),
                };
                let name = format!("{}:{}", c.group, c.artifact);
                if c.version.starts_with(['[', '(']) {
                    let range = std::mem::take(&mut c.version);
                    match self.newest(&c, |v| within(&range, v)) {
                        Ok(v) => c.version = v,
                        Err(e) if self.progress.stop.load(Relaxed) => return Err(e),
                        Err(_) => {
                            missing.push(format!("{name} {range}"));
                            continue;
                        }
                    }
                }
                let whole = [&c.group, &c.artifact, &c.version].iter().all(|p| plain(p))
                    && (c.classifier.is_empty() || plain(&c.classifier));
                if !whole {
                    missing.push(name);
                    continue;
                }
                if out.len() >= MOST {
                    return Err(format!("{} needs more than {MOST} others: that is no driver", root.told()));
                }
                *crate::store::lock(&self.progress.note) = c.told();
                match self.pom(&c, 0) {
                    Ok(p) => {
                        let mut all = (*without).clone();
                        all.extend(d.without.iter().chain(own.into_iter().flat_map(|m| &m.without)).cloned());
                        if p.packaging != "pom" {
                            out.push(c);
                        }
                        next.push_back((p, Rc::new(all)));
                    }
                    Err(e) if self.progress.stop.load(Relaxed) => return Err(e),
                    Err(_) => missing.push(c.told()),
                }
            }
        }
        Ok((out, missing))
    }

    /// Where it is, how long, and its sum as the repository tells it.
    fn wanted(web: &Web, bases: &[String], c: &Coordinate) -> Result<Option<Wanted>, String> {
        for b in bases {
            let url = c.url(b);
            let size = match web.size(&url) {
                Ok(n) => n,
                Err(Trouble::Missing) => continue,
                Err(Trouble::Other(e)) => return Err(e),
            };
            let sum = |kind: &str, letters: usize| -> Result<Option<String>, String> {
                match web.text(&format!("{url}.{kind}"), &[]) {
                    Ok(t) => {
                        let s = t.split_whitespace().next().unwrap_or("").to_string();
                        Ok(Some(s).filter(|s| s.len() == letters && s.chars().all(|c| c.is_ascii_hexdigit())))
                    }
                    Err(Trouble::Missing) => Ok(None),
                    Err(Trouble::Other(e)) => Err(e),
                }
            };
            let sum = match sum("sha256", 64)? {
                Some(s) => Sum::Sha256(s),
                None => Sum::Sha1(
                    sum("sha1", 40)?.ok_or_else(|| format!("{}: its repository tells no sum", c.told()))?,
                ),
            };
            return Ok(Some(Wanted { name: c.file(), urls: vec![url], size, sum }));
        }
        Ok(None)
    }
}

/// What to fetch for `group:artifact[:version]`.
pub(crate) fn plan(s: &Sources, what: &str, p: &Progress) -> Result<Plan, String> {
    let mut root = Coordinate::read(what)?;
    let mut r = Repository::new(&s.maven, p);
    if root.version.is_empty() {
        root.version = r.newest(&root, |_| true)?;
    }
    let (all, mut missing) = r.closure(&root)?;
    let licence = r.pom(&root, 0)?.licence.clone();
    // Each by itself: some at once.
    let (web, bases) = (&r.web, r.bases);
    let next = std::sync::atomic::AtomicUsize::new(0);
    let mut found: Vec<(usize, Result<Option<Wanted>, String>)> = std::thread::scope(|t| {
        let ask = || {
            let mut mine = Vec::new();
            while let Some((i, c)) = Some(next.fetch_add(1, Relaxed)).and_then(|i| Some((i, all.get(i)?))) {
                if p.stop.load(Relaxed) {
                    mine.push((i, Err("stopped".into())));
                    break;
                }
                mine.push((i, Repository::wanted(web, bases, c)));
            }
            mine
        };
        let each: Vec<_> = (0..all.len().min(6)).map(|_| t.spawn(ask)).collect();
        each.into_iter().flat_map(|h| h.join().expect("no panic in it")).collect()
    });
    found.sort_by_key(|f| f.0);
    let mut files: Vec<Wanted> = Vec::new();
    for (i, f) in found {
        match f? {
            Some(mut f) => {
                // Two groups may name theirs alike.
                if files.iter().any(|had| had.name == f.name) {
                    f.name = format!("{}-{}", all[i].group, f.name);
                }
                files.push(f);
            }
            None if i == 0 => return Err(format!("{} has no .jar", root.told())),
            None => missing.push(all[i].told()),
        }
    }
    Ok(Plan { name: root.artifact.clone(), maven: root.told(), licence, files, missing })
}

/// From the newest to the oldest, and whether each is a finished one.
pub fn versions(s: &Sources, what: &str) -> Result<Vec<(String, bool)>, String> {
    let p = Progress::default();
    let all = Repository::new(&s.maven, &p).versions(&Coordinate::read(what)?)?;
    Ok(all.into_iter().map(|v| (v.clone(), stable(&v))).collect())
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Hit {
    pub group: String,
    pub artifact: String,
    /// The newest the index knows.
    pub version: String,
}

/// What a repository's index has for some words, the likeliest first.
pub fn search(s: &Sources, text: &str) -> Result<Vec<Hit>, String> {
    // Only what has no meaning of its own to the index.
    let words: Vec<String> = text
        .split(|c: char| !(c.is_ascii_alphanumeric() || "._-".contains(c)))
        .map(|w| w.trim_matches(['.', '-', '_']).to_ascii_lowercase())
        .filter(|w| !w.is_empty())
        .collect();
    if words.is_empty() {
        return Ok(Vec::new());
    }
    let ask = |words: &[String]| -> Result<Vec<Hit>, String> {
        let q = words.join(" AND ");
        let mut last = "no index to search is named in sources.json".to_string();
        for url in &s.search {
            let got = Web::new().text(url, &[("q", &q), ("rows", "100"), ("wt", "json")]);
            let read = got.map_err(String::from).and_then(|t| hits(&t));
            match read {
                Ok(h) => return Ok(h),
                Err(e) => last = e,
            }
        }
        Err(last)
    };
    let mut all = ask(&words)?;
    // Drivers are seldom called by the database's name alone.
    if words.len() == 1 && !words[0].contains("jdbc") {
        let more = ask(&[words[0].clone(), "jdbc".into()]).unwrap_or_default();
        all.extend(more);
    }
    let mut seen = HashSet::new();
    all.retain(|h| seen.insert((h.group.clone(), h.artifact.clone())));
    all.sort_by_key(|h| {
        let (g, a) = (h.group.to_lowercase(), h.artifact.to_lowercase());
        // Its maker's group has the name too, more often than not.
        let named = words.iter().filter(|w| a.contains(&***w)).count()
            + words.iter().filter(|w| g.contains(&***w)).count();
        let other =
            ["spring", "testcontainers", "quarkus", "camel", "hibernate", "plugin", "dialect", "scala"];
        (
            other.iter().any(|o| g.contains(o) || a.contains(o)),
            !(a.contains("jdbc") || a.contains("driver") || words.contains(&a)),
            std::cmp::Reverse(named),
            a.len(),
        )
    });
    all.truncate(40);
    Ok(all)
}

fn hits(json: &str) -> Result<Vec<Hit>, String> {
    let v: serde_json::Value =
        serde_json::from_str(json).map_err(|_| "the index did not answer as expected")?;
    let docs = v["response"]["docs"].as_array().ok_or("the index did not answer as expected")?;
    Ok(docs
        .iter()
        .filter(|d| matches!(d["p"].as_str(), None | Some("jar" | "bundle")))
        .filter_map(|d| {
            let of = |k: &str| d[k].as_str().filter(|s| plain(s)).map(str::to_string);
            let version = of("latestVersion").or_else(|| of("v")).unwrap_or_default();
            Some(Hit { group: of("g")?, artifact: of("a")?, version })
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_in_their_order() {
        let mut v = vec![
            "1.0",
            "1.0.1",
            "1.0-rc1",
            "1.0-beta2",
            "1.0-alpha",
            "1.10",
            "1.9",
            "2.0.jre8",
            "2.0.jre11",
            "2.0.jre11-preview",
            "1.0-SNAPSHOT",
        ];
        v.sort_by(|a, b| compare(a, b));
        assert_eq!(
            v,
            [
                "1.0-alpha",
                "1.0-beta2",
                "1.0-rc1",
                "1.0-SNAPSHOT",
                "1.0",
                "1.0.1",
                "1.9",
                "1.10",
                "2.0.jre8",
                "2.0.jre11-preview",
                "2.0.jre11"
            ]
        );
        assert_eq!(compare("1.0", "1.0.0"), Ordering::Equal);
        for v in ["1.0-M3", "14.1.1.jre11-preview", "3.1-RC2", "20040616", "12.1.5.0_special_89304", "2.0b1"]
        {
            assert!(!stable(v), "{v}");
        }
        for v in ["42.7.15", "13.2.1.jre11", "23.26.4.0.0", "1.0.Final", "33.0-jre", "25.3.0-0"] {
            assert!(stable(v), "{v}");
        }
    }

    #[test]
    fn ranges() {
        assert!(within("[1.0,2.0)", "1.5") && within("[1.0,2.0)", "1.0") && !within("[1.0,2.0)", "2.0"));
        assert!(within("[1.2]", "1.2") && !within("[1.2]", "1.3") && within("(,1.0],[2.0,)", "3"));
        assert!(!within("(,1.0],[2.0,)", "1.5") && !within("[1.0", "1.0"));
    }

    #[test]
    fn names_that_lead_elsewhere_are_refused() {
        for bad in ["a", "a:b:c:d:e", "a:../b:1", "a:b:..", "a/b:c:1", "a::1", "a:b:1?x", "a:b:.1", "a b:c"] {
            assert!(Coordinate::read(bad).is_err(), "{bad}");
        }
        let c = Coordinate::read("org.x:y:1.0:all").unwrap();
        assert_eq!(c.url("https://m/"), "https://m/org/x/y/1.0/y-1.0-all.jar");
    }

    #[test]
    fn a_pom_is_read() {
        let n =
            Node::read("<?xml version='1.0'?><project xmlns='x'><a>1 &amp; &#50;</a><b><c/></b></project>")
                .unwrap();
        assert_eq!((n.of("a"), n.child("b").unwrap().children.len()), ("1 & 2", 1));
        for bad in ["", "<a>", "<a></b>", "</a>", "x"] {
            assert!(Node::read(bad).is_err(), "{bad}");
        }
        let p = HashMap::from([
            ("a".into(), "${b}1".into()),
            ("b".into(), "x".into()),
            ("l".into(), "${l}".into()),
        ]);
        assert_eq!(filled("${a}-${c}", &p), "x1-${c}");
        filled("${l}", &p); // it ends
    }
}
