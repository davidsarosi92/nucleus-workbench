// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! Writes `src/sources.json` anew: `cargo run --example sources [name…]`, all
//! or only those named (`java`, `PostgreSQL`…). Each driver is fetched with
//! what it needs, loaded, and has to refuse a server that is not there by
//! itself: one that lacks a class fails otherwise, and is not written.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

use serde_json::{Value, json};
use wb_core::fetch;
use wb_core::jdbc::Jdbc;
use wb_core::library::Library;

const JAVA: u32 = 21;

/// Derby's newer ones want more than Java 17.
/// Name, `group:artifact`, how its addresses begin, one to show, one to try.
const DRIVERS: &[[&str; 5]] = &[
    [
        "PostgreSQL",
        "org.postgresql:postgresql",
        "jdbc:postgresql:",
        "jdbc:postgresql://host:5432/database",
        "//127.0.0.1:1/a",
    ],
    [
        "MySQL",
        "com.mysql:mysql-connector-j",
        "jdbc:mysql:",
        "jdbc:mysql://host:3306/database",
        "//127.0.0.1:1/a",
    ],
    [
        "MariaDB",
        "org.mariadb.jdbc:mariadb-java-client",
        "jdbc:mariadb:",
        "jdbc:mariadb://host:3306/database",
        "//127.0.0.1:1/a",
    ],
    [
        "SQL Server",
        "com.microsoft.sqlserver:mssql-jdbc",
        "jdbc:sqlserver:",
        "jdbc:sqlserver://host:1433;databaseName=database",
        "//127.0.0.1:1;databaseName=a",
    ],
    [
        "Oracle",
        "com.oracle.database.jdbc:ojdbc11",
        "jdbc:oracle:",
        "jdbc:oracle:thin:@//host:1521/service",
        "thin:@//127.0.0.1:1/a",
    ],
    ["SQLite", "org.xerial:sqlite-jdbc", "jdbc:sqlite:", "jdbc:sqlite:/path/to/file.db", ":memory:"],
    ["DuckDB", "org.duckdb:duckdb_jdbc", "jdbc:duckdb:", "jdbc:duckdb:/path/to/file.duckdb", ""],
    ["H2", "com.h2database:h2", "jdbc:h2:", "jdbc:h2:/path/to/file", "mem:a"],
    [
        "ClickHouse",
        "com.clickhouse:clickhouse-jdbc",
        "jdbc:clickhouse:",
        "jdbc:clickhouse://host:8123/database",
        "//127.0.0.1:1/a",
    ],
    [
        "Amazon Redshift",
        "com.amazon.redshift:redshift-jdbc42",
        "jdbc:redshift:",
        "jdbc:redshift://host:5439/database",
        "//127.0.0.1:1/a",
    ],
    [
        "Snowflake",
        "net.snowflake:snowflake-jdbc",
        "jdbc:snowflake:",
        "jdbc:snowflake://account.snowflakecomputing.com/?db=database&warehouse=warehouse",
        "//127.0.0.1:1/?db=a&loginTimeout=3",
    ],
    [
        "Databricks",
        "com.databricks:databricks-jdbc",
        "jdbc:databricks:",
        "jdbc:databricks://host:443;httpPath=/sql/1.0/warehouses/id",
        "//127.0.0.1:1;httpPath=/sql/1.0/warehouses/a",
    ],
    [
        "Trino",
        "io.trino:trino-jdbc",
        "jdbc:trino:",
        "jdbc:trino://host:8080/catalog/schema",
        "//127.0.0.1:1/a",
    ],
    [
        "Firebird",
        "org.firebirdsql.jdbc:jaybird",
        "jdbc:firebird:",
        "jdbc:firebird://host:3050/database",
        "//127.0.0.1:1/a",
    ],
    ["IBM Db2", "com.ibm.db2:jcc", "jdbc:db2:", "jdbc:db2://host:50000/database", "//127.0.0.1:1/a"],
    [
        "SAP HANA",
        "com.sap.cloud.db.jdbc:ngdbc",
        "jdbc:sap:",
        "jdbc:sap://host:443/?encrypt=true",
        "//127.0.0.1:1/",
    ],
    [
        "SingleStore",
        "com.singlestore:singlestore-jdbc-client",
        "jdbc:singlestore:",
        "jdbc:singlestore://host:3306/database",
        "//127.0.0.1:1/a",
    ],
    [
        "Vertica",
        "com.vertica.jdbc:vertica-jdbc",
        "jdbc:vertica:",
        "jdbc:vertica://host:5433/database",
        "//127.0.0.1:1/a",
    ],
    ["HSQLDB", "org.hsqldb:hsqldb", "jdbc:hsqldb:", "jdbc:hsqldb:file:/path/to/file", "mem:a"],
    [
        "Apache Derby",
        "org.apache.derby:derbyclient:10.16.1.1",
        "jdbc:derby:",
        "jdbc:derby://host:1527/database",
        "//127.0.0.1:1/a",
    ],
];

fn java() -> Value {
    let url =
        format!("https://api.adoptium.net/v3/assets/latest/{JAVA}/hotspot?image_type=jre&vendor=eclipse");
    let text = ureq::get(url).call().unwrap().body_mut().read_to_string().unwrap();
    let all: Vec<Value> = serde_json::from_str(&text).unwrap();
    let mut files = serde_json::Map::new();
    let mut version = String::new();
    for (system, os, arch) in [
        ("macos-aarch64", "mac", "aarch64"),
        ("macos-x86_64", "mac", "x64"),
        ("linux-x86_64", "linux", "x64"),
        ("linux-aarch64", "linux", "aarch64"),
        ("windows-x86_64", "windows", "x64"),
    ] {
        let a = all
            .iter()
            .find(|a| a["binary"]["os"] == os && a["binary"]["architecture"] == arch)
            .expect(system);
        let v = a["release_name"].as_str().unwrap().trim_start_matches("jdk-");
        assert!(
            version.is_empty() || version == v,
            "{system} is at {v}, the others at {version}: wait for it"
        );
        version = v.into();
        let p = &a["binary"]["package"];
        files.insert(
            system.into(),
            json!({ "urls": [p["link"]], "size": p["size"], "sha256": p["checksum"] }),
        );
    }
    json!({ "version": version, "files": files })
}

fn driver(data: &Path, [name, maven, address, example, tried]: [&str; 5]) -> Result<Value, String> {
    let library = Library::open(&data.join(name))?;
    let p = Default::default();
    let plan = fetch::plan(data, maven, &p)?;
    if !plan.missing.is_empty() {
        return Err(format!("not found: {:?}", plan.missing));
    }
    let d = fetch::driver(&library, &plan, &p)?;
    let told = match Jdbc::connect(&library, &d.id, &format!("{address}{tried}"), "a", "a") {
        Ok(_) => "connected".into(),
        Err(e) => e.message,
    };
    let wrong = ["needs more than the files", "does not take this address", "newer Java", "process ended"];
    let broke = told.split_whitespace().next().is_some_and(|w| w.ends_with("Error:")); // Java's own
    if broke || wrong.iter().any(|w| told.contains(w)) {
        return Err(told);
    }
    println!(
        "{name}: {} in {} files; {}",
        plan.maven,
        plan.files.len(),
        told.lines().next().unwrap_or_default()
    );
    // Of what came, whatever sum the repository told.
    let files = plan.files.iter().zip(&d.files).map(|(f, had)| {
        assert_eq!(f.name, had.name);
        let path: Vec<&str> = f.urls[0].trim_start_matches("https://repo1.maven.org/maven2/").split('/').collect();
        let [group @ .., artifact, version, _] = &path[..] else { panic!("{path:?}") };
        let classifier = f.name.trim_end_matches(".jar").split_once(&format!("{artifact}-{version}-"));
        let classifier = classifier.map_or(String::new(), |(_, c)| format!(":{c}"));
        json!({ "maven": format!("{}:{artifact}:{version}{classifier}", group.join(".")), "size": f.size, "sha256": had.sha256 })
    });
    Ok(json!({
        "name": name, "address": address, "example": example, "licence": plan.licence, "maven": plan.maven,
        "files": files.collect::<Vec<_>>(),
    }))
}

fn main() {
    let only: Vec<String> = std::env::args().skip(1).collect();
    let wanted = |n: &str| only.is_empty() || only.iter().any(|o| o.eq_ignore_ascii_case(n));
    let out = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/sources.json");
    let mut all: Value = serde_json::from_slice(&std::fs::read(&out).unwrap()).unwrap();
    if wanted("java") {
        all["java"] = java();
    }
    let data = std::env::temp_dir().join(format!("wb-sources-{}", std::process::id()));
    std::fs::create_dir_all(&data).unwrap();
    let had = all["drivers"].as_array().unwrap().clone();
    // Some at once: each is a download and a Java.
    let next = AtomicUsize::new(0);
    let made = Mutex::new(vec![None; DRIVERS.len()]);
    std::thread::scope(|s| {
        for _ in 0..8 {
            s.spawn(|| {
                while let Some((i, d)) =
                    Some(next.fetch_add(1, Relaxed)).and_then(|i| Some((i, DRIVERS.get(i)?)))
                {
                    let before = had.iter().find(|h| h["name"] == d[0]).cloned();
                    let now = if wanted(d[0]) { driver(&data, *d).map(Some) } else { Ok(before.clone()) };
                    made.lock().unwrap()[i] = now.unwrap_or_else(|e| {
                        eprintln!("{}: {e}", d[0]);
                        before
                    });
                }
            });
        }
    });
    let made = made.into_inner().unwrap();
    all["drivers"] = made.into_iter().flatten().collect();
    std::fs::write(&out, serde_json::to_string_pretty(&all).unwrap() + "\n").unwrap();
    let _ = std::fs::remove_dir_all(&data);
}
