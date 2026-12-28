// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! A plan of several schemas with views, and the database made so and
//! changed: on nucleus as far as it goes there, and on the databases of
//! `WORKBENCH_TEST_DESIGN` (see `design.rs`).

use std::path::PathBuf;

use wb_core::compare::Comparison;
use wb_core::design::{self, Column, Kind, Reference, TableDesign};
use wb_core::drawing::{self, Drawing, View};
use wb_core::driver::*;
use wb_core::jdbc::Jdbc;
use wb_core::library::Library;
use wb_core::nucleus::Nucleus;
use wb_core::sql::Syntax;

struct Nowhere;
impl Sink for Nowhere {
    fn columns(
        &mut self,
        _: arrow_schema::SchemaRef,
        _: Vec<wb_core::store::ColumnInfo>,
    ) -> Result<(), Failure> {
        Ok(())
    }
    fn batch(&mut self, _: arrow_array::RecordBatch) -> Result<Flow, Failure> {
        Ok(Flow::More)
    }
}

fn exec(s: &mut dyn Session, sql: &str) {
    s.run(sql, &mut Nowhere).unwrap_or_else(|e| panic!("{sql}: {}", e.message));
}

fn column(name: &str, type_name: &str, nullable: bool) -> Column {
    Column { name: name.into(), type_name: type_name.into(), nullable, ..Column::default() }
}

fn table(schema: &str, name: &str, columns: Vec<Column>) -> TableDesign {
    TableDesign {
        schema: schema.into(),
        name: name.into(),
        key: vec!["id".into()],
        columns,
        ..TableDesign::default()
    }
}

fn view(schema: &str, name: &str, sql: &str) -> View {
    View { schema: schema.into(), name: name.into(), sql: sql.into(), ..View::default() }
}

fn relation(column: &str, schema: &str, to: &str) -> Reference {
    Reference {
        columns: vec![column.into()],
        to_schema: schema.into(),
        to: to.into(),
        to_columns: vec!["id".into()],
        ..Reference::default()
    }
}

fn state<'a>(c: &'a Comparison, name: &str) -> &'a str {
    c.tables.iter().find(|t| t.name == name).map_or("not there", |t| t.state)
}

fn several(s: &mut dyn Session) {
    let rules = s.caps().design.unwrap();
    let (kind, syntax) = (rules.kind, s.caps().syntax);
    if !rules.plan_schemas || !rules.create_schema && !rules.create_database {
        return;
    }
    let mysql = matches!(kind, Kind::Mysql | Kind::Mariadb);
    for n in ["wbd_audit", "wbd_shop"] {
        let _ = s.run(&format!("DROP SCHEMA {n}{}", if mysql { "" } else { " CASCADE" }), &mut Nowhere);
    }
    let home = s.catalog().unwrap().schema;
    let schemas = vec!["wbd_shop".to_string(), "wbd_audit".to_string()];
    let int = rules.types[0];
    let id = || column("id", int, false);
    let mut entry = table("wbd_audit", "entry", vec![id(), column("customer_id", int, true)]);
    entry.foreign_keys.push(relation("customer_id", "wbd_shop", "customer"));
    let mut order = table("wbd_shop", "orders", vec![id(), column("customer_id", int, false)]);
    order.foreign_keys.push(relation("customer_id", "", "customer"));
    let mut plan = Drawing {
        schemas: schemas.clone(),
        // The same name in both, and nothing in the order it is needed in.
        tables: vec![
            entry,
            order,
            table("wbd_shop", "customer", vec![id(), column("name", "varchar(60)", true)]),
            table("wbd_audit", "customer", vec![id()]),
        ],
        views: vec![
            view("wbd_audit", "busy", "SELECT customer_id FROM wbd_shop.per_customer WHERE n > 1"),
            view(
                "wbd_shop",
                "per_customer",
                "SELECT o.customer_id, count(*) AS n FROM wbd_shop.orders o GROUP BY o.customer_id;",
            ),
            view("wbd_shop", "names", "SELECT c.id, c.name FROM wbd_shop.customer c"),
        ],
    };
    // Where there are only kept ones, those.
    let kept = !rules.views.contains(&"view");
    plan.views.iter_mut().for_each(|v| v.materialized = kept);
    let guarded = !kept && matches!(kind, Kind::Postgres | Kind::Nucleus);
    if guarded {
        plan.views[2].head = "WITH (security_barrier)".into();
    }
    let look = |s: &mut dyn Session, plan: &Drawing, only: Option<&[String]>| {
        let there = drawing::read(s, kind, &schemas).unwrap();
        drawing::compare(kind, &syntax, plan, &there, &home, only).unwrap_or_else(|e| panic!("{kind:?}: {e}"))
    };
    let put = |s: &mut dyn Session, c: &Comparison| {
        let r = design::run(s, kind, &c.script.statements, true);
        assert!(r.error.is_none(), "{kind:?}: {r:?}\n{:#?}", c.script);
    };
    let c = look(s, &plan, None);
    assert!(c.tables.iter().all(|t| t.state == "new" && t.problem.is_empty()), "{c:#?}");
    put(s, &c);

    // As it is there now it is the plan, and says so.
    let there = drawing::read(s, kind, &schemas).unwrap();
    assert_eq!((there.tables.len(), there.views.len(), there.schemas.len()), (4, 3, 2), "{kind:?}");
    let c = look(s, &there, None);
    assert!(c.script.statements.is_empty() && c.tables.iter().all(|t| t.state == "same"), "{kind:?}: {c:#?}");
    assert_eq!(state(&look(s, &plan, None), "wbd_audit.entry"), "same", "{kind:?}");

    // The key goes to the right one of the two.
    exec(s, "INSERT INTO wbd_shop.customer (id, name) VALUES (1, 'Anna')");
    exec(s, "INSERT INTO wbd_audit.entry (id, customer_id) VALUES (1, 1)");
    exec(s, "INSERT INTO wbd_shop.orders (id, customer_id) VALUES (1, 1)");

    // A type changes under a view; a table goes over to the other schema
    // under a new name; a view has another query, and one is gone.
    let mut plan = there.clone();
    let own =
        |p: &Drawing, s: &str, n: &str| p.tables.iter().position(|t| t.schema == s && t.name == n).unwrap();
    let i = own(&plan, "wbd_shop", "customer");
    plan.tables[i].columns.iter_mut().find(|c| c.name == "name").unwrap().type_name = "varchar(90)".into();
    let i = own(&plan, "wbd_audit", "customer");
    (plan.tables[i].schema, plan.tables[i].name) = ("wbd_shop".into(), "old_customer".into());
    plan.views.retain(|v| v.name != "busy");
    let v = plan.views.iter_mut().find(|v| v.name == "per_customer").unwrap();
    v.sql = "SELECT o.customer_id, max(o.id) AS newest FROM wbd_shop.orders o GROUP BY o.customer_id".into();
    let c = look(s, &plan, None);
    assert_eq!(state(&c, "wbd_audit.busy"), "gone");
    assert_eq!(state(&c, "wbd_shop.old_customer"), "changed", "{c:#?}");
    assert_eq!(state(&c, "wbd_shop.per_customer"), "changed");
    assert_eq!(state(&c, "wbd_shop.names"), "same");
    // What is gone goes only when it is asked for.
    let all: Vec<String> = c.tables.iter().filter(|t| t.state != "same").map(|t| t.name.clone()).collect();
    let c = look(s, &plan, Some(&all));
    put(s, &c);
    // They keep a view's query in words of their own.
    let c = look(s, &plan, None);
    assert!(c.tables.iter().all(|t| t.state == "same" || t.view), "{kind:?}: {c:#?}");
    exec(s, "SELECT id FROM wbd_shop.old_customer");
    exec(s, "SELECT newest FROM wbd_shop.per_customer");
    exec(s, "SELECT name FROM wbd_shop.names");
    // It was made anew: whom it guards against is not forgotten with that.
    let there = drawing::read(s, kind, &schemas).unwrap();
    let names = there.views.iter().find(|v| v.name == "names").unwrap();
    assert_eq!(names.head.contains("security_barrier"), guarded, "{kind:?}: {names:?}");
    for n in ["wbd_audit", "wbd_shop"] {
        exec(s, &format!("DROP SCHEMA {n}{}", if mysql { "" } else { " CASCADE" }));
    }
}

/// In the schema in use, without its name: views only, and where there are
/// kept ones, one of those.
fn one(s: &mut dyn Session) {
    let rules = s.caps().design.unwrap();
    let (kind, syntax) = (rules.kind, s.caps().syntax);
    let kept = rules.views.contains(&"materialized");
    let what = if kept { "MATERIALIZED VIEW" } else { "VIEW" };
    for sql in [format!("DROP {what} wbd_sums"), "DROP TABLE wbd_item".into()] {
        let _ = s.run(&sql, &mut Nowhere);
    }
    let ours = |d: Drawing| Drawing {
        tables: d.tables.into_iter().filter(|t| t.name.to_lowercase().starts_with("wbd_")).collect(),
        views: d.views.into_iter().filter(|v| v.name.to_lowercase().starts_with("wbd_")).collect(),
        ..d
    };
    let int = rules.types[0];
    let mut sums = view("", "wbd_sums", "SELECT kind, count(*) AS n FROM wbd_item GROUP BY kind");
    sums.materialized = kept;
    let plan = Drawing {
        tables: vec![table("", "wbd_item", vec![column("id", int, false), column("kind", int, true)])],
        views: vec![sums],
        ..Drawing::default()
    };
    let there = ours(drawing::read(s, kind, &[]).unwrap());
    let c = drawing::compare(kind, &syntax, &plan, &there, "", None).unwrap();
    let r = design::run(s, kind, &c.script.statements, true);
    assert!(r.error.is_none(), "{kind:?}: {r:?}\n{:#?}", c.script);
    let there = ours(drawing::read(s, kind, &[]).unwrap());
    assert_eq!((there.tables.len(), there.views.len()), (1, 1), "{kind:?}");
    assert_eq!(there.views[0].materialized, kept);
    let c = drawing::compare(kind, &syntax, &there, &there, "", None).unwrap();
    assert!(c.script.statements.is_empty(), "{c:#?}");
    let shape = &drawing::shapes(&there, "", &syntax)[0];
    assert_eq!(shape.reads, [(String::new(), there.tables[0].name.clone())], "{kind:?}");
    let names: Vec<String> = shape.columns.iter().map(|c| c.0.to_lowercase()).collect();
    assert_eq!(names, ["kind", "n"], "{kind:?}");
    for sql in [format!("DROP {what} wbd_sums"), "DROP TABLE wbd_item".into()] {
        exec(s, &sql);
    }
}

#[test]
fn nucleus() {
    one(&mut Nucleus::local(":memory:", "cache=16MB").unwrap());
    // One newer than the engine in here: `host:port`.
    if let Ok(at) = std::env::var("WORKBENCH_TEST_NEWER") {
        let (host, port) = at.split_once(':').unwrap();
        let mut n = Nucleus::connect(
            host,
            port.parse().unwrap(),
            "nucleus",
            Some("nucleus".into()),
            "nucleus",
            Some(false),
            &Certificates::default(),
            None,
        )
        .unwrap();
        one(&mut n);
        several(&mut n);
    }
}

#[test]
fn others() {
    std::thread::scope(|scope| {
        for (n, one_of) in
            std::env::var("WORKBENCH_TEST_DESIGN").unwrap_or_default().split_whitespace().enumerate()
        {
            let p: Vec<String> = one_of.split('|').map(String::from).collect();
            scope.spawn(move || {
                let dir = std::env::temp_dir().join(format!("wb-drawing-{n}-{}", std::process::id()));
                let library = Library::open(&dir).unwrap();
                let driver = library.add(&[PathBuf::from(&p[0])], None).unwrap();
                let mut s = Jdbc::connect(&library, &driver.id, &p[1], &p[2], &p[3]).unwrap();
                one(&mut s);
                several(&mut s);
                let _ = std::fs::remove_dir_all(dir);
            });
        }
    });
}

#[test]
fn shapes_and_joins() {
    let mut orders = table(
        "",
        "orders",
        vec![
            column("id", "integer", false),
            column("customer_id", "integer", true),
            column("total", "numeric", true),
        ],
    );
    orders.foreign_keys.push(relation("customer_id", "", "customers"));
    let mut d = Drawing {
        tables: vec![
            orders,
            table("", "customers", vec![column("id", "integer", false), column("name", "text", true)]),
        ],
        ..Drawing::default()
    };
    let syntax = Syntax::default();
    let both = [(String::new(), "orders".to_string()), (String::new(), "customers".to_string())];
    let sql = drawing::joined(&d, "", &both, &syntax);
    assert_eq!(
        sql,
        "SELECT o.id, o.customer_id, o.total, c.id AS customers_id, c.name\n\
         FROM orders o\nJOIN customers c ON o.customer_id = c.id"
    );
    d.views = vec![
        view("", "outer_one", "SELECT x.*, 1 + 1, upper(name) FROM both_of x"),
        view("", "both_of", &sql),
        view(
            "",
            "with_one",
            "WITH a AS (SELECT id FROM orders) SELECT DISTINCT total t, sum(id) \"All\" FROM orders",
        ),
    ];
    let all = drawing::shapes(&d, "", &syntax);
    let named =
        |i: usize| all[i].columns.iter().map(|c| format!("{}:{}", c.0, c.1)).collect::<Vec<_>>().join(" ");
    let first = "id:integer customer_id:integer total:numeric customers_id:integer name:text";
    assert_eq!(named(1), first);
    assert_eq!(named(0), format!("{first} column 6: upper:"));
    assert_eq!(named(2), "t:numeric All:");
    assert_eq!(all[1].reads, both);
    assert_eq!(all[0].reads, [(String::new(), "both_of".to_string())]);
}
