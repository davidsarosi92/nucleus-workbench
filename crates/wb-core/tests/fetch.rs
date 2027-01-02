// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! A driver fetched with what it needs, from a repository of the test's own,
//! and run though it can do very little. Needs a JDK, as the host itself does.
//! With `WORKBENCH_TEST_FETCH` also from where users have it: Java, a known
//! driver, and one only Maven Central knows.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};
use wb_core::driver::*;
use wb_core::fetch::{self, Sum};
use wb_core::jdbc::Jdbc;
use wb_core::library::Library;
use wb_core::maven;
use wb_core::session::*;
use wb_core::sort::Progress;

fn folder(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("wb-fetch-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// The JDK that `java` is of; none: nothing to test with.
fn tool(name: &str) -> Option<PathBuf> {
    let mut all: Vec<PathBuf> =
        std::env::var_os("JAVA_HOME").map(|h| PathBuf::from(h).join("bin")).into_iter().collect();
    all.push(PathBuf::new());
    for h in ["/opt/homebrew/opt", "/usr/local/opt"] {
        all.extend(["openjdk", "openjdk@21", "openjdk@17"].map(|v| Path::new(h).join(v).join("bin")));
    }
    all.into_iter()
        .map(|b| b.join(name))
        .find(|t| Command::new(t).arg("--version").output().is_ok_and(|o| o.status.success()))
}

/// The odd driver's jar, and that of what it needs.
fn odd(dir: &Path) -> Option<(Vec<u8>, Vec<u8>)> {
    let (javac, jar) = (tool("javac")?, tool("jar")?);
    let from = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/java/odd");
    let classes = dir.join("classes");
    let o = Command::new(javac)
        .args(["--release", "17", "-encoding", "UTF-8", "-d"])
        .arg(&classes)
        .args([from.join("OddDriver.java"), from.join("Needed.java")])
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let pack = |name: &str, needed: bool| {
        let to = dir.join(name);
        let mut c = Command::new(&jar);
        c.arg("cf").arg(&to);
        for f in std::fs::read_dir(classes.join("odd")).unwrap().flatten() {
            let f = f.file_name().into_string().unwrap();
            if f.starts_with("Needed") == needed {
                c.arg("-C").arg(&classes).arg(format!("odd/{f}"));
            }
        }
        assert!(c.status().unwrap().success());
        std::fs::read(to).unwrap()
    };
    Some((pack("d.jar", false), pack("n.jar", true)))
}

/// Answers with those files, and 404.
fn serve(files: HashMap<String, Vec<u8>>) -> String {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let at = format!("http://{}", l.local_addr().unwrap());
    let files = Arc::new(files);
    std::thread::spawn(move || {
        for s in l.incoming() {
            let (mut s, files) = (s.unwrap(), Arc::clone(&files));
            std::thread::spawn(move || {
                let mut r = BufReader::new(s.try_clone().unwrap());
                let mut first = String::new();
                r.read_line(&mut first).unwrap();
                let mut line = String::new();
                while r.read_line(&mut line).unwrap() > 2 {
                    line.clear();
                }
                let (method, path) = first.split_once(' ').unwrap();
                let path = path.split([' ', '?']).next().unwrap();
                let none = Vec::new();
                let (code, body) = files.get(path).map_or(("404 Not Found", &none), |b| ("200 OK", b));
                let _ = write!(
                    s,
                    "HTTP/1.1 {code}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                if method == "GET" {
                    let _ = s.write_all(body);
                }
            });
        }
    });
    at
}

fn sha256(b: &[u8]) -> String {
    Sha256::digest(b).iter().map(|b| format!("{b:02x}")).collect()
}

fn until(what: &str, mut f: impl FnMut() -> bool) {
    let from = Instant::now();
    while !f() {
        assert!(from.elapsed() < Duration::from_secs(30), "never: {what}");
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn a_driver_with_what_it_needs() {
    let dir = folder("odd");
    let Some((driver, needed)) = odd(&dir) else {
        eprintln!("no JDK: nothing is tested");
        return;
    };
    let mut files = HashMap::new();
    let mut put = |path: &str, b: Vec<u8>| _ = files.insert(format!("/m/{path}"), b);
    let pom =
        |inside: &str| format!("<project><modelVersion>4.0.0</modelVersion>{inside}</project>").into_bytes();
    let dependency = |a: &str, v: &str, more: &str| {
        format!(
            "<dependency><groupId>x.odd</groupId><artifactId>{a}</artifactId><version>{v}</version>{more}</dependency>"
        )
    };
    // The driver: its version from a property of its parent, what it needs by
    // a managed range; one it can do without, one for tests, one shut out.
    put("x/odd/odd-jdbc/maven-metadata.xml", b"<metadata><versioning><latest>2.0-beta1</latest><versions><version>1.9</version><version>2.0-beta1</version><version>1.10</version></versions></versioning></metadata>".to_vec());
    put(
        "x/odd/parent/1/parent-1.pom",
        pom(&format!(
            "<packaging>pom</packaging><licenses><license><name>Odd &amp; free</name></license></licenses>\
         <properties><needed.version>[1.0,2.0)</needed.version></properties>\
         <dependencyManagement><dependencies>{}</dependencies></dependencyManagement>",
            dependency("needed", "${needed.version}", "")
        )),
    );
    let without = "<exclusions><exclusion><groupId>x.odd</groupId><artifactId>shut-out</artifactId></exclusion></exclusions>";
    put(
        "x/odd/odd-jdbc/1.10/odd-jdbc-1.10.pom",
        pom(&format!(
            "<parent><groupId>x.odd</groupId><artifactId>parent</artifactId><version>1</version></parent>\
         <artifactId>odd-jdbc</artifactId><dependencies>\
         <dependency><groupId>${{project.groupId}}</groupId><artifactId>needed</artifactId>{without}</dependency>{}{}{}</dependencies>",
            dependency("extra", "1", "<optional>true</optional>"),
            dependency("junit", "1", "<scope>test</scope>"),
            dependency("gone", "3", ""),
        )),
    );
    put("x/odd/odd-jdbc/1.10/odd-jdbc-1.10.jar", driver.clone());
    put("x/odd/odd-jdbc/1.10/odd-jdbc-1.10.jar.sha256", sha256(&driver).into_bytes());
    put("x/odd/needed/maven-metadata.xml", b"<metadata><versioning><versions><version>1.0</version><version>1.5</version><version>2.0</version></versions></versioning></metadata>".to_vec());
    put(
        "x/odd/needed/1.5/needed-1.5.pom",
        pom(&format!("<dependencies>{}</dependencies>", dependency("shut-out", "1", ""))),
    );
    put("x/odd/needed/1.5/needed-1.5.jar", needed.clone());
    let sha1 = ring::digest::digest(&ring::digest::SHA1_FOR_LEGACY_USE_ONLY, &needed);
    let sha1: String = sha1.as_ref().iter().map(|b| format!("{b:02x}")).collect();
    put("x/odd/needed/1.5/needed-1.5.jar.sha1", format!("{sha1}  needed-1.5.jar\n").into_bytes());
    files.insert("/search".into(), br#"{"response":{"docs":[
        {"g":"x.spring","a":"odd-jdbc-spring","latestVersion":"1","p":"jar"}, {"g":"x.odd","a":"odd-jdbc","latestVersion":"1.9","p":"jar"},
        {"g":"x.odd","a":"odd-pom","latestVersion":"1","p":"pom"}, {"g":"../x","a":"odd","latestVersion":"1","p":"jar"}]}}"#.to_vec());
    let at = serve(files);

    // The user's own file goes before what is built in, part by part.
    let write = |known: &str| {
        let s = format!(
            r#"{{"maven": ["{at}/none", "{at}/m"], "search": ["{at}/broken", "{at}/search"], "drivers": [{known}]}}"#
        );
        std::fs::write(dir.join("sources.json"), s).unwrap();
    };
    let entry = |sum: &str| {
        let files = [("odd-jdbc:1.10", &driver), ("needed:1.5", &needed)]
            .map(|(n, b)| format!(r#"{{"maven": "x.odd:{n}", "size": {}, "sha256": "{sum}"}}"#, b.len()));
        format!(
            r#"{{"name": "Odd", "address": "jdbc:odd:", "example": "jdbc:odd:x", "maven": "x.odd:odd-jdbc:1.10", "files": [{}]}}"#,
            files.join(",")
        )
    };
    write(r#"{"name": "Odd", "address": "jdbc:odd:", "example": "jdbc:odd:x", "maven": "x.odd:odd-jdbc"}"#);
    let s = fetch::sources(&dir).unwrap();
    assert_eq!(s.drivers[0].name, "Odd");
    assert!(s.drivers.len() > 15 && s.java.files.len() == 5, "the built-in ones are there still");
    let found = maven::search(&s, "Odd!").unwrap();
    assert_eq!(found.iter().map(|h| &*h.artifact).collect::<Vec<_>>(), ["odd-jdbc", "odd-jdbc-spring"]);
    let versions = maven::versions(&s, "x.odd:odd-jdbc").unwrap();
    assert_eq!(versions, [("2.0-beta1".into(), false), ("1.10".into(), true), ("1.9".into(), true)]);

    let p = Progress::default();
    let plan = fetch::plan(&dir, "odd", &p).unwrap();
    assert_eq!((&*plan.maven, &*plan.licence), ("x.odd:odd-jdbc:1.10", "Odd & free"));
    assert_eq!(
        plan.files.iter().map(|f| &*f.name).collect::<Vec<_>>(),
        ["odd-jdbc-1.10.jar", "needed-1.5.jar"]
    );
    assert!(matches!((&plan.files[0].sum, &plan.files[1].sum), (Sum::Sha256(_), Sum::Sha1(_))), "{plan:?}");
    assert_eq!(plan.missing, ["x.odd:gone:3"]);

    let library = Library::open(&dir).unwrap();
    // Another file than the one known, too long a one, and none at all.
    write(&entry(&"0".repeat(64)));
    let bad = fetch::plan(&dir, "Odd", &p).unwrap();
    assert!(fetch::driver(&library, &bad, &p).unwrap_err().contains("not the file it should be"));
    let mut long = plan.clone();
    long.files[0].size -= 1;
    assert!(fetch::driver(&library, &long, &p).unwrap_err().contains("longer than it should be"));
    long.files[0].name = "../x.jar".into();
    assert!(fetch::driver(&library, &long, &p).unwrap_err().contains("no name for a file"));
    assert!(fetch::plan(&dir, "x.odd:nothing", &p).unwrap_err().contains("in no repository"));
    assert!(fetch::plan(&dir, "something", &p).unwrap_err().contains("no driver is known"));
    let stopped = Progress::default();
    stopped.stop.store(true, Ordering::Relaxed);
    assert!(fetch::driver(&library, &plan, &stopped).unwrap_err().contains("stopped"));
    assert!(library.list().is_empty());

    let d = fetch::driver(&library, &plan, &p).unwrap();
    assert_eq!(
        (&*d.class, d.maven.as_deref(), d.files.len()),
        ("odd.OddDriver", Some("x.odd:odd-jdbc:1.10"), 2)
    );
    assert!(
        std::fs::read_dir(&dir).unwrap().flatten().all(|f| !f.file_name().to_string_lossy().starts_with('.'))
    );

    // It does what such a driver lets it.
    let (at, id) = (dir.clone(), d.id.clone());
    let open = move || {
        let l = Library::open(&at).map_err(Failure::lost)?;
        Ok(Box::new(Jdbc::connect(&l, &id, "jdbc:odd:x", "", "")?) as Box<dyn Session>)
    };
    let c = Conn::open(Box::new(open), Limits { spill: std::env::temp_dir(), memory: 1 << 20 });
    until("the connection", || c.status().link != Link::Connecting);
    let status = c.status();
    assert!(matches!(status.link, Link::Ready | Link::Busy), "{status:?}");
    // Names as its driver says: in capitals unless quoted, as MySQL quotes.
    assert_eq!(status.caps.syntax.path("", "small"), "`small`");
    assert_eq!(status.caps.syntax.path("", "BIG"), "BIG");
    until("the catalog", || !c.catalog().tables.is_empty());
    assert_eq!(c.catalog().tables[0].columns[0].name, "A");
    let r = c.run("SELECT anything", 0);
    until("its end", || r.status().phase.over());
    assert_eq!((r.status().phase, r.status().count), (Phase::Done, 2), "{:?}", r.status().error);
    let set = r.result().unwrap();
    assert_eq!(set.value(0, 0).unwrap().as_deref(), Some("heard: SELECT anything"));
    assert_eq!(set.value(1, 0).unwrap(), None);
    drop(c);

    // Chosen by hand, without what it needs: it says so, when it is needed.
    let alone = library.add(&[dir.join("d.jar")], None).unwrap();
    let mut s = Jdbc::connect(&library, &alone.id, "jdbc:odd:x", "", "").unwrap();
    struct Nowhere;
    impl Sink for Nowhere {
        fn columns(
            &mut self,
            _: Arc<arrow_schema::Schema>,
            _: Vec<wb_core::store::ColumnInfo>,
        ) -> Result<(), Failure> {
            Ok(())
        }
        fn batch(&mut self, _: arrow_array::RecordBatch) -> Result<Flow, Failure> {
            Ok(Flow::More)
        }
    }
    let e = s.run("SELECT 1", &mut Nowhere).unwrap_err().message;
    assert!(e.contains("odd.Needed is in none of them"), "{e}");
    assert!(library.add(&[dir.join("n.jar")], None).unwrap_err().contains("no JDBC driver"));
    // In whatever order they were chosen.
    let all = library.add_all(&[dir.join("n.jar"), dir.join("d.jar")]).unwrap();
    assert_eq!((all.len(), &*all[0].class), (1, "odd.OddDriver"));
    drop(s);

    std::fs::write(dir.join("sources.json"), "{").unwrap();
    assert!(fetch::sources(&dir).unwrap_err().contains("sources.json"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// Every address of the built-in list leads somewhere that does not change.
#[test]
fn what_is_known_is_whole() {
    let s = fetch::sources(Path::new("/nowhere")).unwrap();
    let hex = |s: &str| s.len() == 64 && s.chars().all(|c| c.is_ascii_hexdigit());
    for f in s.java.files.values() {
        assert!(hex(&f.sha256) && f.size > 1 << 20, "{f:?}");
        let fixed = |u: &String| u.starts_with("https://") && u.contains("/releases/download/jdk-");
        assert!(!f.urls.is_empty() && f.urls.iter().all(fixed), "{f:?}");
    }
    assert!(s.maven.iter().chain(&s.search).all(|u| u.starts_with("https://")));
    for d in &s.drivers {
        assert!(d.address.starts_with("jdbc:") && d.example.starts_with(&d.address), "{d:?}");
        assert!(!d.files.is_empty() && d.files.iter().all(|f| hex(&f.sha256) && f.size > 0), "{d:?}");
        fetch::plan(Path::new("/nowhere"), &d.name, &Progress::default()).unwrap();
    }
}

#[test]
fn from_where_users_have_it() {
    if std::env::var_os("WORKBENCH_TEST_FETCH").is_none() {
        return;
    }
    let dir = folder("real");
    let library = Library::open(&dir).unwrap();
    let p = Progress::default();
    let java = fetch::java(&library, &p).unwrap();
    assert!(java.starts_with(&dir) && library.java().unwrap() == java, "{java:?}");
    let state = fetch::java_state(&library).unwrap();
    assert!(state.own && state.offer.is_none() && state.version.starts_with("21."), "{state:?}");

    let connect = |id: &str, url: &str| Jdbc::connect(&library, id, url, "", "").map(|s| s.server()).unwrap();
    let h2 = fetch::driver(&library, &fetch::plan(&dir, "H2", &p).unwrap(), &p).unwrap();
    assert!(connect(&h2.id, "jdbc:h2:mem:a").starts_with("H2 "));
    // One that is in no list, found as a user finds it.
    let s = fetch::sources(&dir).unwrap();
    let hits = maven::search(&s, "calcite").unwrap();
    assert!(hits.iter().any(|h| h.group == "org.apache.calcite" && h.artifact == "calcite-core"), "{hits:?}");
    let plan = fetch::plan(&dir, "org.apache.calcite:calcite-core", &p).unwrap();
    assert!(plan.files.len() > 5 && plan.missing.is_empty(), "{plan:?}");
    let calcite = fetch::driver(&library, &plan, &p).unwrap();
    eprintln!("{} with {} files", plan.maven, plan.files.len());
    assert!(connect(&calcite.id, "jdbc:calcite:").contains("Calcite"));
    let _ = std::fs::remove_dir_all(&dir);
}
