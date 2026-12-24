// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! Files into tables: on nucleus, and on the databases of
//! `WORKBENCH_TEST_DESIGN` (see `design.rs`).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use arrow_array::RecordBatch;
use arrow_schema::SchemaRef;
use wb_core::design::Kind;
use wb_core::driver::*;
use wb_core::export::{self, Options as Export};
use wb_core::import::{self, Into, Options, Plan};
use wb_core::jdbc::Jdbc;
use wb_core::library::Library;
use wb_core::nucleus::Nucleus;
use wb_core::sort::Progress;
use wb_core::store::{ColumnInfo, ResultSet};

#[derive(Default)]
struct Kept(Option<Arc<ResultSet>>);

impl Sink for Kept {
    fn columns(&mut self, s: SchemaRef, c: Vec<ColumnInfo>) -> Result<(), Failure> {
        let path = std::env::temp_dir().join(format!("wb-imported-{}", std::process::id()));
        self.0 = Some(ResultSet::new(s, c, 1 << 22, path));
        Ok(())
    }
    fn batch(&mut self, b: RecordBatch) -> Result<Flow, Failure> {
        self.0.as_ref().unwrap().push(b).unwrap();
        Ok(Flow::More)
    }
}

fn read(s: &mut dyn Session, sql: &str) -> Arc<ResultSet> {
    let mut k = Kept::default();
    s.run(sql, &mut k).unwrap_or_else(|e| panic!("{sql}: {}", e.message));
    k.0.expect("rows")
}

fn cells(s: &mut dyn Session, sql: &str) -> Vec<Vec<Option<String>>> {
    let set = read(s, sql);
    (0..set.usage().rows)
        .map(|r| (0..set.columns.len()).map(|c| set.value(r, c).unwrap()).collect())
        .collect()
}

fn plan(table: &str, new: bool, l: &import::Look) -> Plan {
    Plan {
        schema: String::new(),
        table: table.into(),
        new,
        emptied: false,
        columns: l
            .columns
            .iter()
            .enumerate()
            .map(|(from, c)| Into { from, name: c.name.clone(), type_name: c.type_name.clone() })
            .collect(),
        names: l.columns.iter().map(|c| c.name.clone()).collect(),
        key: vec!["id".into()],
    }
}

fn through(s: &mut dyn Session, dir: &Path) {
    let p = Progress::default();
    let kind = s.caps().design.unwrap().kind;
    let up = |n: &str| if kind == Kind::Oracle { n.to_uppercase() } else { n.to_string() };
    for t in ["wb_goods", "wb_back"] {
        let _ = s.run(&format!("DROP TABLE {t}"), &mut Kept::default());
    }
    let path = dir.join("goods.csv");
    let mut text = String::from("id;name;price;made\n");
    for i in 1..=5000 {
        let name = if i % 7 == 0 { String::new() } else { format!("\"é;{i} 'x'\"\"\\\"") };
        text += &format!("{i};{name};{}.{:03},25;2026.01.{:02}.\n", i / 1000 + 1, i % 1000, i % 28 + 1);
    }
    std::fs::write(&path, &text).unwrap();
    let l = import::look(&path, &Options::default(), &p).unwrap();
    assert_eq!(l.rows, 5000);
    let r = import::load(s, &path, &l.options, &plan("wb_goods", true, &l), &p)
        .unwrap_or_else(|e| panic!("{kind:?}: {}", e.message));
    assert_eq!(r.rows, 5000);
    let sql = "SELECT id, name, price FROM wb_goods WHERE id IN (6, 7, 4999) ORDER BY id";
    let got = cells(s, sql);
    assert_eq!(got[0][1].as_deref(), Some("é;6 'x'\"\\"), "{kind:?}");
    assert_eq!(got[1][1], None);
    assert_eq!(got[2][2].as_ref().unwrap().parse::<f64>().unwrap(), 5999.25);
    assert_eq!(cells(s, "SELECT count(*) FROM wb_goods")[0][0].as_deref(), Some("5000"));

    // Once more, into the same: its keys are there, so nothing is.
    let mut again = plan(&up("wb_goods"), false, &l);
    for c in &mut again.columns {
        c.name = up(&c.name);
    }
    let e = import::load(s, &path, &l.options, &again, &p).unwrap_err();
    assert!(e.message.contains("Nothing was imported"), "{}", e.message);
    assert_eq!(cells(s, "SELECT count(*) FROM wb_goods")[0][0].as_deref(), Some("5000"));
    again.emptied = true;
    import::load(s, &path, &l.options, &again, &p).unwrap_or_else(|e| panic!("{kind:?}: {}", e.message));
    // A value that is none of the column's, far down.
    std::fs::write(&path, format!("{text}6000;x;what;2026.01.01.\n")).unwrap();
    let e = import::load(s, &path, &l.options, &again, &p).unwrap_err();
    assert!(e.message.contains("Line 5002, ") && e.message.contains("what"), "{}", e.message);
    assert_eq!(cells(s, "SELECT count(*) FROM wb_goods")[0][0].as_deref(), Some("5000"));

    // What was exported comes back as it was.
    let all = "SELECT * FROM wb_goods ORDER BY id";
    let was = cells(s, all);
    let set = read(s, all);
    for (name, of) in [
        ("back.xlsx", export::Kind::Xlsx),
        ("back.json", export::Kind::Json),
        ("back.csv", export::Kind::Csv),
    ] {
        let path = dir.join(name);
        export::export(&set, &Export { kind: of, ..Export::default() }, &path, &p).unwrap();
        let l = import::look(&path, &Options::default(), &p).unwrap();
        let mut plan = plan("wb_back", true, &l);
        plan.key = vec![up("id")];
        import::load(s, &path, &l.options, &plan, &p)
            .unwrap_or_else(|e| panic!("{kind:?} {name}: {}\n{l:?}", e.message));
        let is = cells(s, "SELECT * FROM wb_back ORDER BY 1");
        assert_eq!(is.len(), was.len(), "{kind:?} {name}");
        for (a, b) in is.iter().zip(&was) {
            assert_eq!(a[..2], b[..2], "{kind:?} {name}");
            let n = |v: &Option<String>| v.as_ref().unwrap().parse::<f64>().unwrap();
            assert_eq!(n(&a[2]), n(&b[2]), "{kind:?} {name}");
            assert_eq!(a[3].as_ref().unwrap()[..10], b[3].as_ref().unwrap()[..10], "{kind:?} {name}");
        }
        s.run("DROP TABLE wb_back", &mut Kept::default()).unwrap();
    }
    s.run("DROP TABLE wb_goods", &mut Kept::default()).unwrap();
}

#[test]
fn nucleus() {
    let dir = std::env::temp_dir().join(format!("wb-import-n-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    through(&mut Nucleus::local(":memory:", "cache=16MB").unwrap(), &dir);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn others() {
    std::thread::scope(|scope| {
        for (n, one) in
            std::env::var("WORKBENCH_TEST_DESIGN").unwrap_or_default().split_whitespace().enumerate()
        {
            let p: Vec<String> = one.split('|').map(String::from).collect();
            scope.spawn(move || {
                let dir = std::env::temp_dir().join(format!("wb-import-{n}-{}", std::process::id()));
                std::fs::create_dir_all(&dir).unwrap();
                let library = Library::open(&dir.join("lib")).unwrap();
                let driver = library.add(&[PathBuf::from(&p[0])], None).unwrap();
                through(&mut Jdbc::connect(&library, &driver.id, &p[1], &p[2], &p[3]).unwrap(), &dir);
                let _ = std::fs::remove_dir_all(dir);
            });
        }
    });
}
