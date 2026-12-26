// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! The same tables made, read back, changed and dropped in each database.
//! `WORKBENCH_TEST_DESIGN` has `jar|address|user|password` of each, parted
//! by spaces; nucleus is here anyway.

use std::path::PathBuf;

use wb_core::design::*;
use wb_core::driver::*;
use wb_core::jdbc::Jdbc;
use wb_core::library::Library;
use wb_core::nucleus::Nucleus;

#[test]
fn everywhere() {
    let all = std::env::var("WORKBENCH_TEST_DESIGN").unwrap_or_default();
    std::thread::scope(|s| {
        s.spawn(|| works(&mut Nucleus::shared(":memory:design", "cache=16MB", None).unwrap()));
        // One newer than the engine in here: `host:port`.
        if let Ok(at) = std::env::var("WORKBENCH_TEST_NEWER") {
            s.spawn(move || {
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
                works(&mut n);
            });
        }
        for (i, one) in all.split_whitespace().enumerate() {
            let p: Vec<String> = one.split('|').map(Into::into).collect();
            s.spawn(move || {
                let data = std::env::temp_dir().join(format!("wb-design-{}-{i}", std::process::id()));
                let library = Library::open(&data).unwrap();
                let id = library.add(&[PathBuf::from(&p[0])], None).unwrap().id;
                works(&mut Jdbc::connect(&library, &id, &p[1], &p[2], &p[3]).unwrap());
            });
        }
    });
}

fn column(name: &str, type_name: &str) -> Column {
    Column { name: name.into(), type_name: type_name.into(), nullable: true, ..Column::default() }
}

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

/// A text with a quote and a backslash in a check comes back as it was.
fn quoted_check(s: &mut dyn Session, kind: Kind) {
    let made = TableDesign {
        name: "wbd_quoted".into(),
        columns: vec![
            column("k", "varchar(9)"),
            column("n", if kind == Kind::Mysql { "int" } else { "int(11)" }),
        ],
        checks: vec![Check {
            was: None,
            name: "wbd_q".into(),
            expression: r"k not in ('it''s', 'a\\b')".into(),
            ..Check::default()
        }],
        ..TableDesign::default()
    };
    to(s, kind, None, Some(&made));
    let read = find(s, kind, "wbd_quoted");
    let mut again = read.clone();
    again.checks[0].expression += " and n > 1";
    to(s, kind, Some(&read), Some(&again));
    let e = find(s, kind, "wbd_quoted").checks[0].expression.clone();
    assert!(e.contains(r"it\'s") && e.contains(r"a\\b"), "{kind:?}: {e}");
    let last = find(s, kind, "wbd_quoted");
    to(s, kind, Some(&last), None);
}

/// A check written beside a column goes with the column there: it is said
/// again when that is changed, also under another name.
fn keeps_its_check(s: &mut dyn Session) {
    let mut run = |sql: &str| s.run(sql, &mut Nowhere).unwrap_or_else(|e| panic!("{sql}: {e:?}"));
    run("DROP TABLE IF EXISTS wbd_own");
    run(
        "CREATE TABLE wbd_own (id int PRIMARY KEY, kind varchar(9) NOT NULL CHECK (kind IN ('a', 'it''s')), d json)",
    );
    let made = find(s, Kind::Mariadb, "wbd_own");
    assert!(made.columns[1].check.contains(r"it\'s"), "{made:?}");
    let mut new = made.clone();
    new.columns[1].name = "sort".into();
    new.columns[1].type_name = "varchar(20)".into();
    new.columns[2].comment = "it is JSON".into();
    to(s, Kind::Mariadb, Some(&made), Some(&new));
    let changed = find(s, Kind::Mariadb, "wbd_own");
    assert_eq!(changed.columns[1].check, made.columns[1].check.replace("`kind`", "`sort`"));
    assert_eq!(changed.columns[2].check, made.columns[2].check);
    assert!(changed.columns[2].check.contains("json_valid"), "{changed:?}");
    to(s, Kind::Mariadb, Some(&changed), None);
}

/// As the database says it: by what a table is, not by how it was written.
fn find(s: &mut dyn Session, kind: Kind, name: &str) -> TableDesign {
    let all = read(s, kind).unwrap_or_else(|e| panic!("{kind:?}: {e:?}"));
    let names: Vec<_> = all.iter().map(|t| t.name.clone()).collect();
    all.into_iter().find(|t| t.name == name).unwrap_or_else(|| panic!("{kind:?}: no {name} in {names:?}"))
}

fn to(s: &mut dyn Session, kind: Kind, before: Option<&TableDesign>, after: Option<&TableDesign>) {
    let syntax = s.caps().syntax;
    let all = read(s, kind).unwrap();
    let plan = script(kind, &syntax, &all, before, after).unwrap();
    let out = apply(s, kind, before, after).unwrap_or_else(|e| panic!("{kind:?}: {e:?}"));
    assert!(out.error.is_none(), "{kind:?}: {out:?}\n{}", plan.statements.join(";\n"));
    assert_eq!(out.done, plan.statements.len());
    assert_eq!(s.txn(), Txn::Idle, "{kind:?}");
}

/// A relation that waits for the transaction's end, and one and a check that
/// were not asked of the rows there are: told so, changed, and looked at.
fn late(s: &mut dyn Session, kind: Kind) {
    let mut run = |sql: &str| s.run(sql, &mut Nowhere).map(|_| ());
    for t in ["wbd_late", "wbd_early"] {
        _ = run(&format!("DROP TABLE {t}"));
    }
    run("CREATE TABLE wbd_early (id int PRIMARY KEY)").unwrap();
    run("CREATE TABLE wbd_late (id int PRIMARY KEY, a int, b int)").unwrap();
    run("INSERT INTO wbd_late VALUES (1, 7, 7)").unwrap();
    let made = find(s, kind, "wbd_late");
    let relation = |name: &str, column: &str| Reference {
        name: name.into(),
        columns: vec![column.into()],
        to: "wbd_early".into(),
        to_columns: vec!["id".into()],
        ..Reference::default()
    };
    let mut new = made.clone();
    new.foreign_keys = vec![
        Reference { late: "deferred".into(), unchecked: true, ..relation("wbd_a", "a") },
        Reference { unchecked: true, ..relation("wbd_b", "b") },
    ];
    new.checks = vec![Check { was: None, name: "wbd_c".into(), expression: "b < 5".into(), unchecked: true }];
    to(s, kind, Some(&made), Some(&new));
    let there = find(s, kind, "wbd_late");
    let told = |t: &TableDesign| -> Vec<(String, bool)> {
        t.foreign_keys.iter().map(|k| (k.late.clone(), k.unchecked)).collect()
    };
    assert_eq!(told(&there), [("deferred".into(), true), (String::new(), true)], "{kind:?}");
    assert!(there.checks[0].unchecked && !there.checks[0].expression.contains("VALID"), "{there:?}");
    // As it is there it is no change.
    let plan = |s: &mut dyn Session, a: &TableDesign, b: &TableDesign| {
        let all = read(s, kind).unwrap();
        script(kind, &s.caps().syntax, &all, Some(a), Some(b)).unwrap().statements
    };
    assert!(plan(s, &there, &there).is_empty(), "{kind:?}");

    // It waits: the row it refers to comes after it.
    for sql in
        ["BEGIN", "INSERT INTO wbd_late VALUES (2, 1, NULL)", "INSERT INTO wbd_early VALUES (1)", "COMMIT"]
    {
        s.run(sql, &mut Nowhere).unwrap_or_else(|e| panic!("{kind:?} {sql}: {e:?}"));
    }
    // The other way round for both; nothing is dropped for that.
    let mut turned = there.clone();
    turned.foreign_keys[0].late.clear();
    turned.foreign_keys[1].late = "deferrable".into();
    let sql = plan(s, &there, &turned);
    assert!(sql.len() == 2 && sql.iter().all(|s| s.contains("ALTER CONSTRAINT")), "{sql:?}");
    to(s, kind, Some(&there), Some(&turned));
    let there = find(s, kind, "wbd_late");
    assert_eq!(told(&there), [(String::new(), true), ("deferrable".into(), true)], "{kind:?}");

    // Looked at, a row stops it, and all stays as it was; mended it goes.
    let mut all = there.clone();
    all.foreign_keys.iter_mut().for_each(|k| k.unchecked = false);
    all.checks[0].unchecked = false;
    let sql = plan(s, &there, &all);
    assert!(sql.len() == 3 && sql.iter().all(|s| s.contains("VALIDATE CONSTRAINT")), "{sql:?}");
    let out = apply(s, kind, Some(&there), Some(&all)).unwrap();
    assert!(out.error.is_some() && find(s, kind, "wbd_late") == there, "{kind:?}: {out:?}");
    s.run("UPDATE wbd_late SET a = 1, b = 1", &mut Nowhere).unwrap();
    to(s, kind, Some(&there), Some(&all));
    let there = find(s, kind, "wbd_late");
    assert!(there.foreign_keys.iter().all(|k| !k.unchecked) && !there.checks[0].unchecked, "{there:?}");
    for t in ["wbd_late", "wbd_early"] {
        s.run(&format!("DROP TABLE {t}"), &mut Nowhere).unwrap();
    }
}

/// An index of some of the rows, as an ordinary one: made, read back,
/// changed; unique among those alone.
fn partial(s: &mut dyn Session, kind: Kind) {
    _ = s.run("DROP TABLE wbd_some", &mut Nowhere);
    s.run("CREATE TABLE wbd_some (id int PRIMARY KEY, a int, gone bool)", &mut Nowhere).unwrap();
    let made = find(s, kind, "wbd_some");
    let mut new = made.clone();
    new.indexes = vec![Index {
        name: "wbd_some_a".into(),
        columns: vec!["a".into()],
        unique: true,
        condition: "gone IS NULL".into(),
        ..Index::default()
    }];
    to(s, kind, Some(&made), Some(&new));
    let there = find(s, kind, "wbd_some");
    let i = &there.indexes[0];
    assert!(
        i.unique && !i.special && i.condition.contains("gone") && !i.condition.contains("WHERE"),
        "{i:?}"
    );
    s.run("INSERT INTO wbd_some VALUES (1, 1, NULL), (2, 1, true), (3, 1, true)", &mut Nowhere).unwrap();
    assert!(s.run("INSERT INTO wbd_some VALUES (4, 1, NULL)", &mut Nowhere).is_err(), "{kind:?}");
    let plan = |s: &mut dyn Session, b: &TableDesign| {
        let all = read(s, kind).unwrap();
        script(kind, &s.caps().syntax, &all, Some(&there), Some(b)).unwrap().statements
    };
    assert!(plan(s, &there).is_empty(), "{kind:?}");
    let mut named = there.clone();
    named.indexes[0].name = "wbd_some_b".into();
    let sql = plan(s, &named);
    assert!(sql.len() == 1 && sql[0].contains("RENAME"), "{sql:?}");
    let mut other = there.clone();
    other.indexes[0].condition = "a > 1".into();
    to(s, kind, Some(&there), Some(&other));
    assert!(find(s, kind, "wbd_some").indexes[0].condition.contains("a > 1"), "{kind:?}");
    s.run("DROP TABLE wbd_some", &mut Nowhere).unwrap();
}

fn works(s: &mut dyn Session) {
    let rules = s.caps().design.expect("it has a designer");
    let kind = rules.kind;
    if rules.late {
        late(s, kind);
    }
    if rules.partial {
        partial(s, kind);
    }
    // Typed in small letters, there in capitals: written so to compare.
    let f = |n: &str| if kind == Kind::Oracle { n.to_uppercase() } else { n.to_string() };
    let ty = |i: usize| match kind {
        Kind::Nucleus | Kind::Postgres => ["integer", "text", "numeric(10,2)", "numeric(12,3)"][i],
        Kind::Mysql => ["int", "varchar(50)", "decimal(10,2)", "decimal(12,3)"][i],
        Kind::Mariadb => ["int(11)", "varchar(50)", "decimal(10,2)", "decimal(12,3)"][i],
        Kind::Sqlserver => ["int", "nvarchar(50)", "decimal(10,2)", "decimal(12,3)"][i],
        Kind::Oracle => ["NUMBER(10)", "VARCHAR2(50 CHAR)", "NUMBER(10,2)", "NUMBER(12,3)"][i],
    };
    // From an earlier run that was cut short; "Ügyfél" and "order" need quotes.
    let left: Vec<TableDesign> = read(s, kind).unwrap_or_else(|e| panic!("{kind:?}: {e:?}"));
    for name in [&f("group")[..], "groups 2", "Ügyfél"] {
        if let Some(t) = left.iter().find(|t| t.name == name) {
            to(s, kind, Some(t), None);
        }
    }

    let who = TableDesign {
        name: "Ügyfél".into(),
        comment: if rules.comments { "who's who".into() } else { String::new() },
        columns: vec![
            Column { nullable: false, identity: rules.identity, ..column(&f("id"), ty(0)) },
            Column {
                nullable: false,
                default: "'it''s'".into(),
                comment: if rules.comments { "a \\ in it".into() } else { String::new() },
                ..column(&f("name"), ty(1))
            },
        ],
        key: vec![f("id")],
        ..TableDesign::default()
    };
    to(s, kind, None, Some(&who));
    let read_back = find(s, kind, "Ügyfél");
    assert_eq!(read_back.comment, who.comment, "{kind:?}");
    assert_eq!(read_back.key, [f("id")], "{kind:?}");
    for (a, b) in read_back.columns.iter().zip(&who.columns) {
        let b = Column { was: Some(b.name.clone()), extra: a.extra.clone(), ..b.clone() };
        // PostgreSQL says the default's type too.
        let a = Column { default: a.default.replace("::text", ""), ..a.clone() };
        assert_eq!(a, b, "{kind:?}");
    }

    let order = TableDesign {
        name: f("group"),
        columns: vec![
            Column { nullable: false, ..column(&f("id"), ty(0)) },
            column(&f("who"), ty(0)),
            Column { default: "1".into(), ..column(&f("total"), ty(2)) },
            column(&f("note"), ty(1)),
            Column { generated: "id * 2".into(), ..column(&f("twice"), ty(0)) },
        ],
        key: vec![f("id")],
        indexes: vec![
            Index { name: f("by_note"), columns: vec![f("note"), f("who")], ..Index::default() },
            Index { name: f("one_total"), columns: vec![f("total")], unique: true, ..Index::default() },
        ],
        checks: vec![Check {
            was: None,
            name: f("positive"),
            expression: "total > 0".into(),
            ..Check::default()
        }],
        foreign_keys: vec![Reference {
            name: f("order_who"),
            columns: vec![f("who")],
            to: "Ügyfél".into(),
            to_columns: vec![f("id")],
            on_delete: "cascade".into(),
            ..Reference::default()
        }],
        ..TableDesign::default()
    };
    to(s, kind, None, Some(&order));
    let made = find(s, kind, &f("group"));
    assert_eq!(made.columns.len(), 5, "{kind:?}");
    assert!(made.columns[4].generated.contains('2'), "{kind:?}: {:?}", made.columns[4]);
    assert_eq!(made.checks.len(), 1, "{kind:?}: {:?}", made.checks);
    let k = &made.foreign_keys[0];
    assert_eq!((&*k.to, &*k.on_delete, k.to_columns.len()), ("Ügyfél", "cascade", 1), "{kind:?}: {k:?}");
    let index = |t: &TableDesign, n: &str| t.indexes.iter().find(|i| i.name == n).cloned();
    let i = index(&made, &f("by_note")).unwrap_or_else(|| panic!("{kind:?}: {:?}", made.indexes));
    assert_eq!((i.columns.len(), i.unique, i.special), (2, false, false), "{kind:?}: {i:?}");
    assert!(index(&made, &f("one_total")).unwrap().unique);

    // Read and written back: nothing to do.
    let all = read(s, kind).unwrap();
    let same = script(kind, &s.caps().syntax, &all, Some(&made), Some(&made)).unwrap();
    assert!(same.statements.is_empty(), "{kind:?}: {same:?}");

    // A bit of everything at once.
    let mut new = made.clone();
    new.name = "groups 2".into();
    new.comment = if rules.comments { "changed".into() } else { String::new() };
    let at = |t: &TableDesign, n: &str| t.columns.iter().position(|c| c.name == n).unwrap();
    let total = at(&new, &f("total"));
    new.columns[total].type_name = ty(3).into();
    new.columns[total].default = "2".into();
    new.columns[total].nullable = false;
    let who = at(&new, &f("who"));
    new.columns[who].name = f("customer");
    let twice = at(&new, &f("twice"));
    new.columns.remove(twice);
    new.columns.push(Column { default: "'new'".into(), nullable: false, ..column(&f("state"), ty(1)) });
    new.foreign_keys[0].columns = vec![f("customer")];
    new.foreign_keys[0].on_delete = "set null".into();
    for i in &mut new.indexes {
        for c in &mut i.columns {
            if *c == f("who") {
                *c = f("customer");
            }
        }
        if i.name == f("by_note") {
            i.name = f("by_note_too");
        }
    }
    new.indexes.retain(|i| i.name != f("one_total"));
    new.indexes.push(Index { name: f("by_state"), columns: vec![f("state")], ..Index::default() });
    new.checks[0].expression = "total > -1".into();
    to(s, kind, Some(&made), Some(&new));
    let changed = find(s, kind, "groups 2");
    let c = |n: &str| changed.columns[at(&changed, n)].clone();
    assert_eq!(c(&f("total")).type_name, ty(3), "{kind:?}");
    assert!(
        !c(&f("total")).nullable && c(&f("total")).default.starts_with('2'),
        "{kind:?}: {:?}",
        c(&f("total"))
    );
    assert!(c(&f("state")).default.contains("new"), "{kind:?}: {:?}", c(&f("state")));
    assert!(c(&f("customer")).nullable);
    assert_eq!(changed.columns.len(), 5, "{kind:?}");
    assert_eq!(changed.foreign_keys[0].on_delete, "set null", "{kind:?}");
    assert_eq!(changed.foreign_keys[0].columns, [f("customer")], "{kind:?}");
    assert!(changed.checks[0].expression.contains('1'), "{kind:?}: {:?}", changed.checks);
    assert_eq!(changed.comment, new.comment, "{kind:?}");
    assert!(
        index(&changed, &f("one_total")).is_none() && index(&changed, &f("by_state")).is_some(),
        "{kind:?}"
    );
    assert_eq!(index(&changed, &f("by_note_too")).unwrap().columns, [f("note"), f("customer")], "{kind:?}");

    // Someone else's change is not run over.
    let why = apply(s, kind, Some(&made), Some(&new)).unwrap_err();
    assert!(why.message.contains("meanwhile"), "{kind:?}: {why:?}");

    // A failure in the middle: all or none, where the database can.
    let mut bad = changed.clone();
    bad.columns.push(column(&f("fine"), ty(0)));
    bad.checks.push(Check {
        was: None,
        name: f("wrong"),
        expression: "nothing_like_this > 0".into(),
        ..Check::default()
    });
    let out = apply(s, kind, Some(&changed), Some(&bad)).unwrap();
    assert!(out.error.is_some() && out.at.is_some(), "{kind:?}: {out:?}");
    let fine = find(s, kind, "groups 2").columns.iter().any(|c| c.name == f("fine"));
    assert_eq!((fine, out.done), if rules.together { (false, 0) } else { (true, 1) }, "{kind:?}: {out:?}");

    // The key, where it can be changed.
    let now = find(s, kind, "groups 2");
    let mut keyed = now.clone();
    keyed.key = vec![f("id"), f("total")];
    if rules.alter_key {
        to(s, kind, Some(&now), Some(&keyed));
        assert_eq!(find(s, kind, "groups 2").key, [f("id"), f("total")], "{kind:?}");
    } else {
        assert!(script(kind, &s.caps().syntax, &[], Some(&now), Some(&keyed)).is_err());
    }

    if matches!(kind, Kind::Mysql | Kind::Mariadb) {
        quoted_check(s, kind);
    }
    if kind == Kind::Mariadb {
        keeps_its_check(s);
    }

    // What refers to it lets it go first.
    let who = find(s, kind, "Ügyfél");
    to(s, kind, Some(&who), None);
    let rest = find(s, kind, "groups 2");
    assert!(rest.foreign_keys.is_empty(), "{kind:?}");
    to(s, kind, Some(&rest), None);
    eprintln!("{kind:?}: all of it works");
}
