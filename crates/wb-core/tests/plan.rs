// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! A schema planned beside the database, and the database made so: on
//! nucleus, and on the databases of `WORKBENCH_TEST_DESIGN` (see `design.rs`).

use std::path::PathBuf;

use arrow_array::{Array, RecordBatch};
use arrow_schema::SchemaRef;
use wb_core::compare::{Comparison, planned};
use wb_core::design::{self, Column, Index, Kind, Reference, TableDesign};
use wb_core::driver::*;
use wb_core::jdbc::Jdbc;
use wb_core::library::Library;
use wb_core::nucleus::Nucleus;
use wb_core::store::ColumnInfo;

#[derive(Default)]
struct Rows(usize);

impl Sink for Rows {
    fn columns(&mut self, _: SchemaRef, _: Vec<ColumnInfo>) -> Result<(), Failure> {
        Ok(())
    }
    fn batch(&mut self, b: RecordBatch) -> Result<Flow, Failure> {
        self.0 += b.num_rows();
        assert!(b.columns().iter().all(|c| c.null_count() == 0));
        Ok(Flow::More)
    }
}

fn exec(s: &mut dyn Session, sql: &str) -> usize {
    let mut r = Rows::default();
    s.run(sql, &mut r).unwrap_or_else(|e| panic!("{sql}: {}", e.message));
    r.0
}

const OURS: [&str; 6] = ["wbp_line", "wbp_order", "wbp_client", "wbp_buyer", "wbp_tag", "wbp_client_tag"];

fn own(s: &mut dyn Session, kind: Kind) -> Vec<TableDesign> {
    let all = design::read(s, kind).unwrap();
    all.into_iter().filter(|t| OURS.contains(&&*t.name.to_lowercase())).collect()
}

fn column(name: &str, type_name: &str, nullable: bool) -> Column {
    Column { name: name.into(), type_name: type_name.into(), nullable, ..Column::default() }
}

fn relation(columns: &[&str], to: &str, there: &[&str]) -> Reference {
    let all = |c: &[&str]| c.iter().map(|c| c.to_string()).collect();
    Reference { columns: all(columns), to: to.into(), to_columns: all(there), ..Reference::default() }
}

fn clear(s: &mut dyn Session) {
    for t in ["wbp_client_tag", "wbp_line", "wbp_order", "wbp_client", "wbp_buyer", "wbp_tag"] {
        let _ = s.run(&format!("DROP TABLE {t}"), &mut Rows::default());
    }
}

fn through(s: &mut dyn Session) {
    let rules = s.caps().design.unwrap();
    let (kind, syntax) = (rules.kind, s.caps().syntax);
    let int = rules.types[0];
    let word = match kind {
        Kind::Oracle => "VARCHAR2(60)",
        Kind::Sqlserver => "nvarchar(60)",
        _ => "varchar(60)",
    };
    let same = |n: &str| if kind == Kind::Oracle { n.to_uppercase() } else { n.to_string() };
    let look = |plan: &[TableDesign], to: &[TableDesign], only: Option<&[String]>| -> Comparison {
        planned(kind, &syntax, plan, to, only).unwrap_or_else(|e| panic!("{kind:?}: {e}"))
    };
    let put = |s: &mut dyn Session, c: &Comparison| {
        let r = design::run(s, kind, &c.script.statements, true);
        assert!(r.error.is_none(), "{kind:?}: {r:?}\n{:#?}", c.script);
    };
    clear(s);

    // All new, in no order: each refers to the next, and one to itself.
    let id = || column("id", int, false);
    let plan = vec![
        TableDesign {
            name: "wbp_line".into(),
            columns: vec![id(), column("order_id", int, false)],
            key: vec!["id".into()],
            foreign_keys: vec![relation(&["order_id"], "wbp_order", &["id"])],
            ..TableDesign::default()
        },
        TableDesign {
            name: "wbp_order".into(),
            columns: vec![id(), column("buyer", int, true)],
            key: vec!["id".into()],
            foreign_keys: vec![relation(&["buyer"], "wbp_client", &["id"])],
            ..TableDesign::default()
        },
        TableDesign {
            name: "wbp_client".into(),
            columns: vec![id(), column("name", word, true), column("parent", int, true)],
            key: vec!["id".into()],
            foreign_keys: vec![relation(&["parent"], "wbp_client", &["id"])],
            ..TableDesign::default()
        },
    ];
    let c = look(&plan, &[], None);
    assert!(c.tables.iter().all(|t| t.state == "new"));
    put(s, &c);
    let there = own(s, kind);
    assert_eq!(there.len(), 3, "{kind:?}");
    let again = look(&plan, &there, None);
    assert!(
        again.tables.iter().all(|t| t.state == "same") && again.script.statements.is_empty(),
        "{again:#?}"
    );
    exec(s, "INSERT INTO wbp_client (id, name, parent) VALUES (1, 'Anna', 1)");
    exec(s, "INSERT INTO wbp_order (id, buyer) VALUES (1, 1)");
    exec(s, "INSERT INTO wbp_line (id, order_id) VALUES (1, 1)");

    // Taken in; then other names, a field more, and a table between.
    let mut plan = there.clone();
    let at = |plan: &[TableDesign], n: &str| plan.iter().position(|t| t.name == same(n)).unwrap();
    let (client, order) = (at(&plan, "wbp_client"), at(&plan, "wbp_order"));
    plan[client].name = same("wbp_buyer");
    let own_name = plan[client].name.clone();
    for c in plan[client].columns.iter_mut().filter(|c| c.name == same("name")) {
        c.name = same("full_name");
    }
    for c in plan[client].columns.iter_mut().filter(|c| c.name == same("id")) {
        c.name = same("nr");
    }
    plan[client].key = vec![same("nr")];
    for t in [client, order] {
        for k in &mut plan[t].foreign_keys {
            (k.to, k.to_columns) = (own_name.clone(), vec![same("nr")]);
        }
    }
    plan[order].columns.push(column("note", word, true));
    plan.push(TableDesign {
        name: "wbp_tag".into(),
        columns: vec![id()],
        key: vec!["id".into()],
        ..TableDesign::default()
    });
    plan.push(TableDesign {
        name: "wbp_client_tag".into(),
        columns: vec![column("buyer_nr", int, false), column("tag_id", int, false)],
        key: vec!["buyer_nr".into(), "tag_id".into()],
        foreign_keys: vec![
            relation(&["buyer_nr"], &own_name, &["nr"]),
            relation(&["tag_id"], "wbp_tag", &["id"]),
        ],
        ..TableDesign::default()
    });
    let c = look(&plan, &there, None);
    let state = |c: &Comparison, n: &str| c.tables.iter().find(|t| t.name == same(n)).map(|t| t.state);
    assert_eq!(state(&c, "wbp_buyer"), Some("changed"), "{c:#?}");
    assert_eq!((state(&c, "wbp_client"), state(&c, "wbp_line")), (None, Some("same")), "{c:#?}");
    assert!(!c.script.statements.iter().any(|q| q.contains("DROP")), "{kind:?}: {:#?}", c.script);
    // What a chosen one refers to is called so too, and nothing else is done.
    let one = look(&plan, &there, Some(&[same("wbp_order")]));
    assert!(one.script.statements.len() < c.script.statements.len());
    put(s, &c);
    assert_eq!(exec(s, "SELECT full_name FROM wbp_buyer WHERE nr = 1"), 1);
    let now = own(s, kind);
    let again = look(&plan, &now, None);
    assert!(again.tables.iter().all(|t| t.state == "same"), "{kind:?}: {again:#?}");
    // Left off the diagram it is gone from the plan, to be chosen by hand.
    let less = look(&plan[..2], &now, Some(&[]));
    assert!(less.script.statements.is_empty() && less.tables.iter().any(|t| t.state == "gone"));

    // One that cannot be is told apart, and the rest can be made.
    let mut half = plan.clone();
    half[0].columns.push(column("no_type", "", true));
    half[1].columns.push(column("fine", int, true));
    let c = look(&half, &now, None);
    let of = |n: &str| c.tables.iter().find(|t| t.name == n).unwrap();
    assert!(of(&half[0].name).problem.contains("needs a type") && of(&half[1].name).problem.is_empty());
    assert_eq!(c.script.statements.len(), 1, "{c:#?}");

    // One to one and many to one again, under another name: what a relation
    // stands on is made and dropped below it.
    let (mut plan, mut now) = (plan, now);
    for one in [true, false] {
        plan = now.clone();
        let t = plan.iter_mut().find(|t| t.name == same("wbp_order")).unwrap();
        if one {
            t.indexes.push(Index { columns: vec![same("buyer")], unique: true, ..Index::default() });
            t.foreign_keys[0].name = same("wbp_bought_by");
        } else {
            t.indexes.retain(|i| !i.unique);
        }
        let c = look(&plan, &now, None);
        put(s, &c);
        now = own(s, kind);
        let t = now.iter().find(|t| t.name == same("wbp_order")).unwrap();
        assert_eq!(t.indexes.iter().any(|i| i.unique), one, "{kind:?}: {t:#?}");
        assert_eq!(t.foreign_keys.len(), 1, "{kind:?}: {t:#?}");
        assert_eq!(t.foreign_keys[0].name, same("wbp_bought_by"), "{kind:?}");
        let again = look(&plan, &now, None);
        assert!(again.tables.iter().all(|t| t.state == "same"), "{kind:?}: {again:#?}");
    }

    let twice = vec![plan[0].clone(), plan[0].clone()];
    assert!(planned(kind, &syntax, &twice, &now, None).unwrap_err().contains("two tables"));
    clear(s);
}

#[test]
fn nucleus() {
    through(&mut Nucleus::local(":memory:", "cache=16MB").unwrap());
}

#[test]
fn others() {
    std::thread::scope(|scope| {
        for (n, one) in
            std::env::var("WORKBENCH_TEST_DESIGN").unwrap_or_default().split_whitespace().enumerate()
        {
            let p: Vec<String> = one.split('|').map(String::from).collect();
            scope.spawn(move || {
                let dir = std::env::temp_dir().join(format!("wb-plan-{n}-{}", std::process::id()));
                let library = Library::open(&dir).unwrap();
                let driver = library.add(&[PathBuf::from(&p[0])], None).unwrap();
                through(&mut Jdbc::connect(&library, &driver.id, &p[1], &p[2], &p[3]).unwrap());
                let _ = std::fs::remove_dir_all(dir);
            });
        }
    });
}
