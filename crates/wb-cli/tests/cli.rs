// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! The program itself, on databases in folders; with `WORKBENCH_TEST_DESIGN`
//! (`<jar>|<url>|<user>|<password>` …, as in wb-core's tests) on the first of
//! those as well.

use std::path::{Path, PathBuf};
use std::process::Command;

struct Shell {
    dir: PathBuf,
    env: Vec<(&'static str, String)>,
}

impl Shell {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("wb-cli-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for d in ["one", "two", "data", "changes"] {
            std::fs::create_dir_all(dir.join(d)).unwrap();
        }
        Self { dir, env: Vec::new() }
    }

    /// The code it ended with, its output and its errors.
    fn run(&self, args: &[&str]) -> (i32, String, String) {
        let o = Command::new(env!("CARGO_BIN_EXE_workbench-cli"))
            .args(args)
            .current_dir(&self.dir)
            .env("WORKBENCH_DATA", self.dir.join("data"))
            .envs(self.env.iter().map(|(k, v)| (k, v)))
            .output()
            .unwrap();
        let text = |b: Vec<u8>| String::from_utf8(b).unwrap().replace("\r\n", "\n");
        (o.status.code().unwrap(), text(o.stdout), text(o.stderr))
    }

    fn ok(&self, args: &[&str]) -> String {
        let (code, out, err) = self.run(args);
        assert_eq!(code, 0, "{args:?}: {out}{err}");
        out
    }

    fn file(&self, name: &str, text: &str) {
        std::fs::write(self.dir.join(name), text).unwrap();
    }

    fn read(&self, name: &str) -> Vec<u8> {
        std::fs::read(self.dir.join(name)).unwrap()
    }
}

impl Drop for Shell {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

const TABLES: &str = "CREATE TABLE people (id int PRIMARY KEY, name text NOT NULL);\n\
    INSERT INTO people VALUES (1, 'Anna'), (2, 'Béla, Jr.');\n";

#[test]
fn from_one_to_another() {
    let s = Shell::new("all");
    s.file("tables.sql", TABLES);
    s.ok(&["run", "./one", "tables.sql"]);
    assert_eq!(
        s.ok(&["export", "./one", "SELECT * FROM people ORDER BY id"]),
        "id,name\n1,Anna\n2,\"Béla, Jr.\"\n"
    );
    s.file("q.sql", "SELECT name FROM people WHERE id = :id");
    let asked = ["export", "./one", "-f", "q.sql", "--as", "json", "--param", "id=2"];
    let v: serde_json::Value = serde_json::from_str(&s.ok(&asked)).unwrap();
    assert_eq!(v[0]["name"], "Béla, Jr.");
    s.ok(&["export", "./one", "SELECT * FROM people", "-o", "people.xlsx"]);
    assert!(s.read("people.xlsx").starts_with(b"PK"));
    let (code, _, err) = s.run(&["export", "./one", "DELETE FROM people"]);
    assert!(code == 2 && err.contains("reads"), "{err}");
    let (code, _, err) = s.run(&["export", "./one", "-f", "q.sql"]);
    assert!(code == 2 && err.contains("--param id="), "{err}");

    // The other has none of it, then all of it.
    let (code, out, _) = s.run(&["compare", "./one", "./two", "-o", "like.sql"]);
    assert!(code == 1 && out.contains("new") && out.contains("people"), "{out}");
    s.ok(&["run", "./two", "like.sql"]);
    assert_eq!(s.ok(&["compare", "./one", "./two"]), "0 of 1 tables differ\n");
    let (code, out, _) = s.run(&["rows", "./one", "./two", "people", "-o", "rows.sql"]);
    assert_eq!((code, &*out), (1, "0 same, 2 new, 0 changed, 0 gone\n"));
    s.ok(&["run", "./two", "rows.sql"]);
    let v: serde_json::Value =
        serde_json::from_str(&s.ok(&["rows", "./one", "./two", "people", "--json"])).unwrap();
    assert_eq!((&v["same"], &v["changed"]), (&2.into(), &0.into()));

    let out = s.ok(&["backup", "./one", "-o", "all.sql.gz"]);
    assert!(out.contains("1 tables, 2 rows"), "{out}");
    let (code, _, err) = s.run(&["restore", "./two", "all.sql.gz"]);
    assert_eq!(code, 2, "{err}");
    s.ok(&["restore", "./two", "all.sql.gz", "--there", "replace"]);
    assert_eq!(s.ok(&["export", "./two", "SELECT count(*) AS n FROM people"]), "n\n2\n");

    s.file("bad.sql", "INSERT INTO people VALUES (3, 'C');\nINSERT INTO nowhere VALUES (1);\n");
    let (code, _, err) = s.run(&["run", "./one", "bad.sql"]);
    assert!(code == 2 && err.contains("line 2") && err.contains("nothing of it"), "{err}");
    assert_eq!(s.ok(&["export", "./one", "SELECT count(*) AS n FROM people"]), "n\n2\n");
}

#[test]
fn files_of_a_folder_in_turn() {
    let s = Shell::new("migrate");
    s.file("changes/001_people.sql", TABLES);
    s.file("changes/002_city.sql", "ALTER TABLE people ADD COLUMN city text;\n");
    let (code, out, _) = s.run(&["migrate", "./one", "changes"]);
    assert_eq!((code, &*out), (1, "waiting  001_people\nwaiting  002_city\n"));
    assert_eq!(s.ok(&["migrate", "./one", "changes", "--apply"]), "applied  001_people\napplied  002_city\n");
    assert_eq!(s.ok(&["migrate", "./one", "changes"]), "applied  001_people\napplied  002_city\n");
    // What was applied is not what is there.
    s.file("changes/002_city.sql", "ALTER TABLE people ADD COLUMN town text;\n");
    assert_eq!(s.run(&["migrate", "./one", "changes"]).0, 1);
    let (code, _, err) = s.run(&["migrate", "./one", "changes", "--apply"]);
    assert!(code == 2 && err.contains("002_city is changed"), "{err}");
}

#[test]
fn what_is_wrong_is_told() {
    let mut s = Shell::new("wrong");
    s.env.push(("SHOP", "nucleus://anna:very-secret@127.0.0.1:1/shop".into()));
    for (args, told) in [
        (&["connections"][..], "nothing saved"),
        (&["export", "shop", "SELECT 1"], "nothing saved"),
        (&["export", "./none", "SELECT 1"], "no such folder"),
        (&["export", "env:NONE", "SELECT 1"], "NONE is not set"),
        (&["export", "env:SHOP", "SELECT 1"], ""),
        (&["backup", "./one"], "-o"),
        (&["backup", "./one", "-o", "x.sql", "--table", "nobody"], "no table nobody"),
        (&["compare", "./one"], "<to> is missing"),
        (&["export", "./one", "SELECT 1", "--apply"], "not for this command"),
        (&["frobnicate"], "not a command"),
    ] {
        let (code, out, err) = s.run(args);
        assert!(code == 2 && out.is_empty() && err.contains(told), "{args:?}: {code} {out} {err}");
        assert!(!err.contains("secret"), "{err}");
    }
    assert!(!s.dir.join("data/home").exists(), "nothing is made by asking");
    assert!(s.ok(&["--help"]).contains("migrate"));
    assert!(s.ok(&["--version"]).contains(env!("CARGO_PKG_VERSION")));
}

#[test]
fn through_a_driver() {
    let all = std::env::var("WORKBENCH_TEST_DESIGN").unwrap_or_default();
    let Some(one) = all.split_whitespace().next() else { return };
    let p: Vec<&str> = one.split('|').collect();
    let mut s = Shell::new("driver");
    s.env.extend([("WORKBENCH_USER", p[2].into()), ("WORKBENCH_PASSWORD", p[3].into())]);
    assert!(Path::new(p[0]).exists());
    assert_eq!(s.ok(&["export", p[1], "SELECT 1 AS n", "--driver", p[0]]), "n\n1\n");
    // Added by now.
    assert_eq!(s.ok(&["export", p[1], "SELECT 2 AS n"]), "n\n2\n");
    let (code, _, err) = s.run(&["export", "jdbc:nobody://x/y", "SELECT 1"]);
    assert!(code == 2 && err.contains("--driver"), "{err}");
}
