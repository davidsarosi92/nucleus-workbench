// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! The gate for agents, spoken to over HTTP as a client does: on nucleus,
//! and on the databases of `WORKBENCH_TEST_DESIGN` (see `design.rs`).

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use arrow_array::RecordBatch;
use arrow_schema::SchemaRef;
use serde_json::{Value, json};
use wb_core::driver::{Done, Failure, Flow, Session, Sink, Target};
use wb_core::gate::{Gate, Host};
use wb_core::home::{Entry, Saved};
use wb_core::jdbc::Jdbc;
use wb_core::known::Note;
use wb_core::library::Library;
use wb_core::params::Query;
use wb_core::session::Limits;
use wb_core::store::ColumnInfo;

#[derive(Default)]
struct App {
    notes: Mutex<Vec<Note>>,
    all: Mutex<Vec<Saved>>,
    /// Databases that are not opened by their target alone.
    others: HashMap<String, (PathBuf, [String; 4])>,
    log: Mutex<Vec<Entry>>,
    branches: Mutex<HashMap<String, Vec<String>>>,
}

impl Host for App {
    fn connections(&self) -> Result<Vec<Saved>, String> {
        Ok(self.all.lock().unwrap().clone())
    }
    fn open(&self, id: &str, branch: Option<&str>) -> Result<Box<dyn Session>, Failure> {
        if let Some((lib, [driver, url, user, password])) = self.others.get(id) {
            let lib = Library::open(lib).map_err(Failure::lost)?;
            return Ok(Box::new(Jdbc::connect(&lib, driver, url, user, password)?));
        }
        let c = self.connections().unwrap().into_iter().find(|c| c.id == id).unwrap();
        let mut t: Target = serde_json::from_value(c.target).unwrap();
        if let Target::Local { database, .. } = &mut t {
            *database = branch.map(str::to_string);
        }
        wb_core::connect(&t, &std::env::temp_dir())
    }
    fn queries(&self) -> Result<Vec<Query>, String> {
        let q = |n: &str, c: &str| Query {
            name: n.into(),
            connection: c.into(),
            sql: "SELECT 1".into(),
            ..Query::default()
        };
        Ok(vec![q("for all", ""), q("its own", "a"), q("another's", "b")])
    }
    fn notes(&self, _: &str) -> Vec<Note> {
        self.notes.lock().unwrap().clone()
    }
    fn log(&self, e: Entry) {
        self.log.lock().unwrap().push(e);
    }
    fn branches(&self) -> HashMap<String, Vec<String>> {
        self.branches.lock().unwrap().clone()
    }
    fn keep_branches(&self, all: &HashMap<String, Vec<String>>) {
        *self.branches.lock().unwrap() = all.clone();
    }
}

struct Nowhere;

impl Sink for Nowhere {
    fn columns(&mut self, _: SchemaRef, _: Vec<ColumnInfo>) -> Result<(), Failure> {
        Ok(())
    }
    fn batch(&mut self, _: RecordBatch) -> Result<Flow, Failure> {
        Ok(Flow::More)
    }
}

fn done(s: &mut dyn Session, sql: &str) -> Result<Done, Failure> {
    s.run(sql, &mut Nowhere)
}

fn saved(id: &str, name: &str, target: Value) -> Saved {
    Saved { id: id.into(), name: name.into(), target, ..Saved::default() }
}

fn folder(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("wb-gate-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn opened(app: &Arc<App>, name: &str) -> Gate {
    let d = folder(name);
    let limits = Limits { spill: d.clone(), memory: 1 << 20 };
    Gate::open(Arc::clone(app) as Arc<dyn Host>, &d, 0, limits).unwrap()
}

fn raw(port: u16, text: &str) -> (u16, String) {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.write_all(text.as_bytes()).unwrap();
    let mut out = String::new();
    let _ = s.read_to_string(&mut out);
    let code = out.split(' ').nth(1).and_then(|c| c.parse().ok()).unwrap_or(0);
    (code, out)
}

fn posted(token: &str, extra: &str, body: &str) -> String {
    format!(
        "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:1\r\nAuthorization: Bearer {token}\r\n{extra}\
         Content-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )
}

struct Agent {
    port: u16,
    token: String,
}

impl Agent {
    fn new(g: &Gate) -> Self {
        Self { port: g.port(), token: g.token() }
    }
    fn send(&self, extra: &str, body: &Value) -> (u16, Value) {
        let (code, out) = raw(self.port, &posted(&self.token, extra, &body.to_string()));
        let body = out.split_once("\r\n\r\n").map_or("", |b| b.1);
        (code, serde_json::from_str(body).unwrap_or_default())
    }
    /// The text a tool gives, or its error.
    fn tool(&self, name: &str, a: Value) -> Result<String, String> {
        let v = "2026-07-28";
        let meta = json!({"io.modelcontextprotocol/protocolVersion": v,
            "io.modelcontextprotocol/clientInfo": {"name": "Tester"}});
        let q = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": {"name": name, "arguments": a, "_meta": meta}});
        let head = format!("MCP-Protocol-Version: {v}\r\nMcp-Method: tools/call\r\nMcp-Name: {name}\r\n");
        let (code, r) = self.send(&head, &q);
        assert_eq!((code, &r["result"]["resultType"]), (200, &json!("complete")), "{r}");
        let text = r["result"]["content"][0]["text"].as_str().unwrap().to_string();
        if r["result"]["isError"] == true { Err(text) } else { Ok(text) }
    }
    fn rows(&self, a: Value) -> Value {
        serde_json::from_str::<Value>(&self.tool("query", a).unwrap()).unwrap()["rows"].clone()
    }
}

/// The request that waits, once there is one.
fn asked(g: &Gate) -> Value {
    let from = Instant::now();
    loop {
        let s = g.status();
        if let Some(r) = s["requests"].as_array().unwrap().iter().find(|r| r["stage"] == "waiting") {
            return r.clone();
        }
        assert!(from.elapsed() < Duration::from_secs(20), "{s}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Sends a change and decides on it as the user would.
fn decided(g: &Gate, agent: &Agent, a: Value, yes: bool, words: &str) -> (Value, Result<String, String>) {
    std::thread::scope(|s| {
        let t = s.spawn(|| agent.tool("execute", a));
        let r = asked(g);
        g.answer(r["id"].as_str().unwrap(), yes, words).unwrap();
        (r, t.join().unwrap())
    })
}

fn local(name: &str, more: Value) -> Value {
    let mut t = json!({"driver": "local", "path": format!(":memory:gate-{name}-{}", std::process::id())});
    for (k, v) in more.as_object().unwrap() {
        t[k] = v.clone();
    }
    t
}

#[test]
fn only_with_the_key_and_from_no_page() {
    let g = opened(&Arc::default(), "key");
    let (p, t) = (g.port(), g.token());
    let list = r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#;
    assert_eq!(raw(p, &posted(&t, "", list)).0, 200);
    assert_eq!(raw(p, &posted("", "", list)).0, 401);
    assert_eq!(raw(p, &posted(&t[..63], "", list)).0, 401);
    // A page in a browser; a name made to lead here.
    assert_eq!(raw(p, &posted(&t, "Origin: http://localhost:3000\r\n", list)).0, 403);
    assert_eq!(raw(p, &posted(&t, "", list).replace("127.0.0.1:1", "evil.example:1")).0, 403);
    assert_eq!(raw(p, &posted(&t, "Host: evil.example\r\n", list)).0, 400);
    assert_eq!(raw(p, &posted(&t, "", list).replace("POST", "GET")).0, 405);
    assert_eq!(raw(p, &posted(&t, "", list).replace("/mcp", "/")).0, 404);
    assert_eq!(raw(p, &posted(&t, "Transfer-Encoding: chunked\r\n", list)).0, 411);
    assert_eq!(
        raw(p, &posted(&t, "", list).replace(&format!("Length: {}", list.len()), "Length: 99999999")).0,
        413
    );
    assert_eq!(raw(p, &format!("GET / HTTP/1.1\r\nX: {}\r\n\r\n", "x".repeat(40_000))).0, 431);
    assert_eq!(raw(p, &posted(&t, "", "[1]")).0, 400);
    assert_eq!(raw(p, &posted(&t, "", "{")).0, 400);
    // The key is for this user alone, and stays; a new one shuts the old out.
    let file = wb_core::place::gate(&folder("key"));
    #[cfg(unix)]
    assert_eq!(
        std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(&file).unwrap().permissions()) & 0o777,
        0o600
    );
    assert!(std::fs::read_to_string(&file).unwrap().contains(&t));
    drop(g);
    assert!(TcpStream::connect(("127.0.0.1", p)).is_err());
    let g = opened(&Arc::default(), "key");
    assert_eq!(g.token(), t);
    g.renew().unwrap();
    assert_eq!(raw(g.port(), &posted(&t, "", list)).0, 401);
    assert_eq!(raw(g.port(), &posted(&g.token(), "", list)).0, 200);
}

#[test]
fn both_ways_to_speak() {
    let g = opened(&Arc::default(), "speak");
    let a = Agent::new(&g);
    // With a handshake; a version not known is answered with one that is.
    let hello = |v: &str| {
        json!({"jsonrpc": "2.0", "id": 0, "method": "initialize", "params": {"protocolVersion": v,
            "capabilities": {}, "clientInfo": {"name": "Older", "version": "1"}}})
    };
    let (code, r) = a.send("", &hello("2025-06-18"));
    assert_eq!((code, &r["result"]["protocolVersion"]), (200, &json!("2025-06-18")));
    assert_eq!(a.send("", &hello("1999-01-01")).1["result"]["protocolVersion"], "2025-11-25");
    let (_, out) = raw(a.port, &posted(&a.token, "", &hello("2025-11-25").to_string()));
    let session = out.lines().find_map(|l| l.strip_prefix("Mcp-Session-Id: ")).unwrap().to_string();
    assert_eq!(a.send("", &json!({"jsonrpc": "2.0", "method": "notifications/initialized"})).0, 202);
    let old = format!("MCP-Protocol-Version: 2025-11-25\r\nMcp-Session-Id: {session}\r\n");
    let (_, r) = a.send(&old, &json!({"jsonrpc": "2.0", "id": "x", "method": "tools/list"}));
    assert_eq!((&r["id"], r["result"]["tools"].as_array().unwrap().len()), (&json!("x"), 11));
    assert!(r["result"].get("resultType").is_none());
    assert_eq!(a.send(&old, &json!({"jsonrpc": "2.0", "id": 1, "method": "ping"})).1["result"], json!({}));
    let call = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": {"name": "list_tables", "arguments": {"connection": "x"}}});
    assert_eq!(a.send(&old, &call).1["result"]["isError"], true);
    assert_eq!(
        a.send("MCP-Protocol-Version: 2020-01-01\r\n", &json!({"jsonrpc": "2.0", "id": 1, "method": "ping"}))
            .0,
        400
    );

    // Without one, each request for itself.
    let ask = |method: &str, v: &str| {
        json!({"jsonrpc": "2.0", "id": 5, "method": method,
        "params": {"_meta": {"io.modelcontextprotocol/protocolVersion": v}}})
    };
    let head = |method: &str, v: &str| format!("MCP-Protocol-Version: {v}\r\nMcp-Method: {method}\r\n");
    let v = "2026-07-28";
    let (code, r) = a.send(&head("server/discover", v), &ask("server/discover", v));
    assert_eq!((code, &r["result"]["supportedVersions"][0]), (200, &json!(v)));
    let (_, r) = a.send(&head("tools/list", v), &ask("tools/list", v));
    assert_eq!((&r["result"]["resultType"], r["result"]["ttlMs"].is_u64()), (&json!("complete"), true));
    let (code, r) = a.send(&head("tools/list", "2030-01-01"), &ask("tools/list", "2030-01-01"));
    assert_eq!(
        (code, &r["error"]["code"], &r["error"]["data"]["supported"][0]),
        (400, &json!(-32022), &json!(v))
    );
    let (code, r) = a.send(&head("tools/call", v), &ask("tools/list", v));
    assert_eq!((code, &r["error"]["code"]), (400, &json!(-32020)));
    let (code, r) = a.send(&head("prompts/list", v), &ask("prompts/list", v));
    assert_eq!((code, &r["error"]["code"]), (404, &json!(-32601)));
}

#[test]
fn what_an_agent_may() {
    let app = Arc::new(App::default());
    *app.all.lock().unwrap() = vec![
        saved(
            "a",
            "Shop",
            local(
                "shop",
                json!({"agents": "ask", "mark": "production", "password": "hidden", "agents_private": true}),
            ),
        ),
        saved("b", "Books", local("shop", json!({"agents": "read", "agents_private": true}))),
        saved("c", "Private", local("shop", json!({}))),
    ];
    // One database for all three, there while this session is.
    let mut own = app.open("a", None).unwrap();
    for sql in [
        "CREATE TABLE customers (id integer PRIMARY KEY, name text NOT NULL)",
        "CREATE TABLE orders (id integer PRIMARY KEY, customer_id integer REFERENCES customers (id), total numeric)",
        "INSERT INTO customers SELECT i, 'Ügyfél ' || i FROM generate_series(1, 2000) AS g(i)",
        "INSERT INTO orders SELECT i, i, i * 1.5 FROM generate_series(1, 5) AS g(i)",
    ] {
        done(&mut *own, sql).unwrap();
    }
    let g = opened(&app, "may");
    let a = Agent::new(&g);

    let all = a.tool("list_connections", json!({})).unwrap();
    assert!(all.contains("Shop") && all.contains("Books") && !all.contains("Private"), "{all}");
    assert!(!all.contains("hidden") && !all.contains(":memory:"), "{all}");
    let e = a.tool("query", json!({"connection": "Private", "sql": "SELECT 1"})).unwrap_err();
    assert!(e.contains("no connection"), "{e}");
    assert!(
        a.tool("list_tables", json!({"connection": "shop"})).unwrap().contains("2 tables\ncustomers\norders")
    );
    let d = a.tool("describe_tables", json!({"connection": "a", "tables": ["orders", "nothing"]})).unwrap();
    assert!(
        d.contains("id: integer primary key") && d.contains("(customer_id) refers to customers (id)"),
        "{d}"
    );
    assert!(d.contains("nothing: there is no such table"), "{d}");

    // Reads, within limits.
    let r =
        a.tool("query", json!({"connection": "Shop", "sql": "SELECT id, name FROM customers ORDER BY id;"}));
    let r: Value = serde_json::from_str(&r.unwrap()).unwrap();
    assert_eq!((r["rows"].as_array().unwrap().len(), &r["rows"][1]), (100, &json!([2, "Ügyfél 2"])));
    assert!(r["more"].is_string(), "{r}");
    let r = a.tool("query", json!({"connection": "Shop", "sql": "SELECT 1 AS a, NULL AS b", "max_rows": 1}));
    assert_eq!(r.unwrap(), r#"{"columns":["a","b"],"rows":[[1,null]]}"#);
    let long =
        a.tool("query", json!({"connection": "Shop", "sql": "SELECT repeat('é', 5000) AS a"})).unwrap();
    assert!(long.len() < 4200 && long.contains("(5000 letters)"));
    for sql in [
        "DELETE FROM orders",
        "SELECT 1; DELETE FROM orders",
        "COMMIT",
        "SET default_transaction_read_only = off",
        "WITH x AS (DELETE FROM orders RETURNING *) SELECT * FROM x",
        "SELECT nextval('made_up')",
        "SELECT set_config('default_transaction_read_only', 'off', false)",
    ] {
        let _ = a.tool("query", json!({"connection": "Shop", "sql": sql}));
    }
    assert_eq!(a.rows(json!({"connection": "Shop", "sql": "SELECT count(*) FROM orders"})), json!([[5]]));
    let e = a.tool("query", json!({"connection": "Shop", "sql": "SELECT nam FROM customers"})).unwrap_err();
    assert!(e.contains("nam"), "{e}");
    assert!(
        !a.tool("explain", json!({"connection": "Shop", "sql": "SELECT * FROM orders"})).unwrap().is_empty()
    );

    // Changes: never where agents only read, else as the user decides.
    let change = json!({"connection": "Books", "sql": "DELETE FROM orders", "why": "x"});
    assert!(a.tool("execute", change).unwrap_err().contains("only read"));
    let change = |sql: &str| json!({"connection": "Shop", "sql": sql, "why": "Régi rendelések törlése"});
    assert!(
        a.tool("execute", json!({"connection": "Shop", "sql": "DELETE FROM orders"}))
            .unwrap_err()
            .contains("why")
    );
    assert!(
        a.tool("execute", change("BEGIN; DELETE FROM orders; COMMIT"))
            .unwrap_err()
            .contains("Leave BEGIN out")
    );
    let (r, got) =
        decided(&g, &a, change("DELETE FROM orders WHERE id > 3; DELETE FROM customers"), false, "Nem most.");
    assert_eq!(
        (&r["production"], &r["agent"], &r["why"]),
        (&json!(true), &json!("Tester"), &json!("Régi rendelések törlése"))
    );
    assert_eq!((&r["touches"][0]["rows"], &r["touches"][1]["rows"]), (&json!("2"), &json!("2000")), "{r}");
    assert_eq!(r["dangers"].as_array().unwrap().len(), 1);
    assert!(got.unwrap_err().contains("refused it: Nem most."));
    let (r, got) = decided(
        &g,
        &a,
        change("DELETE FROM orders WHERE id > 3; INSERT INTO orders VALUES (9, 9, 9)"),
        true,
        "",
    );
    assert!(got.unwrap().contains("approved"));
    assert!(g.answer(r["id"].as_str().unwrap(), true, "").is_err(), "twice");
    assert_eq!(
        a.rows(json!({"connection": "Shop", "sql": "SELECT id FROM orders ORDER BY id"})),
        json!([[1], [2], [3], [9]])
    );
    // Whole or not at all.
    let (_, got) =
        decided(&g, &a, change("DELETE FROM orders; INSERT INTO orders VALUES (1, 99999, 1)"), true, "");
    let e = got.unwrap_err();
    assert!(e.contains("In statement 2 of 2") && e.contains("Nothing was changed"), "{e}");
    assert_eq!(a.rows(json!({"connection": "Shop", "sql": "SELECT count(*) FROM orders"})), json!([[4]]));
    // What was approved for a connection closed to agents since is not run.
    let got = std::thread::scope(|s| {
        let t = s.spawn(|| a.tool("execute", change("DELETE FROM orders")));
        let r = asked(&g);
        let was = std::mem::replace(
            &mut app.all.lock().unwrap()[0].target,
            local("shop", json!({"agents": "read"})),
        );
        g.answer(r["id"].as_str().unwrap(), true, "").unwrap();
        let got = t.join().unwrap();
        app.all.lock().unwrap()[0].target = was;
        got
    });
    assert!(got.unwrap_err().contains("only read"));

    // An agent that leaves takes its request with it.
    let meta = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": {"name": "execute", "arguments": change("DELETE FROM orders")}});
    let mut s = TcpStream::connect(("127.0.0.1", a.port)).unwrap();
    s.write_all(posted(&a.token, "", &meta.to_string()).as_bytes()).unwrap();
    let r = asked(&g);
    assert_eq!(r["agent"], "An agent");
    drop(s);
    let from = Instant::now();
    while g.status()["requests"].as_array().unwrap().iter().any(|r| r["stage"] == "waiting") {
        assert!(from.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(g.answer(r["id"].as_str().unwrap(), true, "").is_err());
    assert!(a.tool("outcome", json!({"request": r["id"]})).unwrap_err().contains("withdrawn"));
    g.dismiss(r["id"].as_str().unwrap());
    assert!(a.tool("outcome", json!({"request": r["id"]})).unwrap_err().contains("no such request"));

    // On a branch of its own it is free.
    let b = a.tool("make_branch", json!({"connection": "Shop", "name": "try"})).unwrap();
    assert!(b.contains("agent-try"), "{b}");
    assert!(a.tool("make_branch", json!({"connection": "Books", "name": "try2"})).is_err());
    assert!(a.tool("make_branch", json!({"connection": "Shop", "name": "a\"b"})).is_err());
    let on = |sql: &str| json!({"connection": "Shop", "branch": "agent-try", "sql": sql});
    a.tool("execute", on("DROP TABLE orders; CREATE TABLE tried (id integer PRIMARY KEY)")).unwrap();
    let t = a.tool("list_tables", json!({"connection": "Shop", "branch": "agent-try"})).unwrap();
    assert!(t.contains("tried") && !t.contains("orders"), "{t}");
    assert_eq!(a.rows(json!({"connection": "Shop", "sql": "SELECT count(*) FROM orders"})), json!([[4]]));
    assert!(
        a.tool("execute", json!({"connection": "Shop", "branch": "main", "sql": "DELETE FROM orders"}))
            .is_err()
    );
    assert_eq!(g.status()["branches"]["a"], json!(["agent-try"]));
    a.tool("drop_branch", json!({"connection": "Shop", "branch": "agent-try"})).unwrap();
    assert_eq!(g.status()["branches"], json!({}));

    // Left for the user; what they keep; and all of it written down.
    a.tool("show", json!({"connection": "Shop", "sql": "SELECT 7", "title": "Look"})).unwrap();
    assert_eq!(g.status()["shown"][0]["sql"], "SELECT 7");
    let k = a.tool("kept_queries", json!({"connection": "Shop"})).unwrap();
    assert!(k.contains("for all") && k.contains("its own") && !k.contains("another's"), "{k}");
    let log = app.log.lock().unwrap();
    assert!(log.iter().any(|e| e.connection == "Shop · Tester"
        && e.sql.starts_with("DELETE FROM orders WHERE id > 3")
        && e.outcome == "done"));
    assert!(log.iter().any(|e| e.message == "refused by you"));
}

/// On databases behind a driver: reads that cannot write, changes approved.
#[test]
fn what_is_about_people() {
    let app = Arc::new(App::default());
    let t = local("people", json!({"agents": "ask"}));
    let mut own =
        wb_core::connect(&serde_json::from_value(t.clone()).unwrap(), &std::env::temp_dir()).unwrap();
    for sql in [
        "CREATE TABLE customers (id int PRIMARY KEY, name text, email text UNIQUE, city text, remark text)",
        "INSERT INTO customers VALUES (1, 'Anna Kiss', 'anna@example.com', 'Pécs', 'call +36 30 123 4567'), \
         (2, 'Béla Nagy', 'bela@example.com', 'Pécs', NULL)",
    ] {
        done(&mut *own, sql).unwrap();
    }
    *app.all.lock().unwrap() = vec![saved("a", "Shop", t.clone())];
    let note = |column: &str, text: &str, private| Note {
        table: "customers".into(),
        column: column.into(),
        text: text.into(),
        private,
        ..Note::default()
    };
    *app.notes.lock().unwrap() =
        vec![note("", "Whoever bought once", None), note("city", "where it is sent to", None)];
    let g = opened(&app, "people");
    let agent = Agent::new(&g);
    let told = agent.tool("describe_tables", json!({"connection": "a", "tables": ["customers"]})).unwrap();
    assert!(told.contains("customers -- Whoever bought once\n"), "{told}");
    assert!(told.contains("city: text -- where it is sent to\n"), "{told}");
    assert!(told.contains("email: text (hidden from you)\n"), "{told}");
    let query = |sql: &str| agent.tool("query", json!({"connection": "a", "sql": sql})).unwrap();
    for sql in [
        "SELECT * FROM customers ORDER BY id",
        "SELECT email AS city FROM customers",
        "WITH x AS (SELECT name AS n, email AS e FROM customers) SELECT n || e FROM x",
        "SELECT remark FROM customers",
    ] {
        let r = query(sql);
        assert!(!["Anna", "anna@", "Béla", "4567"].iter().any(|w| r.contains(w)), "{sql}: {r}");
        assert!(r.contains("‹hidden "), "{sql}: {r}");
    }
    let r = query("SELECT * FROM customers ORDER BY id");
    assert!(r.contains("Pécs") && r.contains("\"hidden\":\"name, email"), "{r}");
    // Equal ones are equal, from one question to the next.
    assert_eq!(
        query("SELECT name FROM customers WHERE id = 1"),
        query("SELECT name FROM customers WHERE city = 'Pécs' AND id < 2")
    );
    assert!(query("SELECT city, count(*) FROM customers GROUP BY city").contains("[\"Pécs\",2]"));
    // What a change gives back, and what an error says.
    let sql = "UPDATE customers SET city = 'Baja' WHERE id = 1 RETURNING *";
    let r = decided(&g, &agent, json!({"connection": "a", "sql": sql, "why": "x"}), true, "").1.unwrap();
    assert!(r.contains("Baja") && !r.contains("Anna"), "{r}");
    let sql = "INSERT INTO customers VALUES (3, 'C', 'anna@example.com', 'x', 'y')";
    let r = decided(&g, &agent, json!({"connection": "a", "sql": sql, "why": "x"}), true, "").1.unwrap_err();
    assert!(r.contains("duplicate"), "{r}");
    // The user's word on a column, and on all of them.
    app.notes.lock().unwrap().push(note("name", "", Some(false)));
    let r = query("SELECT * FROM customers WHERE id = 1");
    assert!(r.contains("Anna Kiss") && !r.contains("anna@"), "{r}");
    let mut open = t;
    open["agents_private"] = true.into();
    *app.all.lock().unwrap() = vec![saved("a", "Shop", open)];
    assert!(query("SELECT * FROM customers").contains("anna@example.com"));
}

#[test]
fn others() {
    let Ok(all) = std::env::var("WORKBENCH_TEST_DESIGN") else { return };
    for one in all.split_whitespace() {
        let [jar, url, user, password] = <[&str; 4]>::try_from(one.split('|').collect::<Vec<_>>()).unwrap();
        let lib = folder(&format!("lib-{}", url.split(':').nth(1).unwrap()));
        let driver = Library::open(&lib).unwrap().add(&[PathBuf::from(jar)], None).unwrap().id;
        let app = App {
            all: Mutex::new(vec![saved(
                "x",
                "Other",
                json!({"driver": "jdbc", "id": driver, "url": url, "agents": "ask"}),
            )]),
            others: HashMap::from([(
                "x".into(),
                (lib, [driver.clone(), url.into(), user.into(), password.into()]),
            )]),
            ..App::default()
        };
        let app = Arc::new(app);
        let mut own = app.open("x", None).unwrap();
        let _ = done(&mut *own, "DROP TABLE wb_gate");
        done(&mut *own, "CREATE TABLE wb_gate (id INTEGER NOT NULL PRIMARY KEY, a VARCHAR(20))").unwrap();
        for i in 1..4 {
            done(&mut *own, &format!("INSERT INTO wb_gate VALUES ({i}, 'é')")).unwrap();
        }
        let g = opened(&app, "others");
        let a = Agent::new(&g);
        let has = |n: u64| {
            let r = a.rows(json!({"connection": "Other", "sql": "SELECT count(*) FROM wb_gate"}));
            assert_eq!(r[0][0].to_string().trim_matches('"'), n.to_string(), "{url}");
        };
        has(3);
        assert!(
            a.tool("list_tables", json!({"connection": "Other"})).unwrap().to_lowercase().contains("wb_gate")
        );
        // Another query after one that fails.
        assert!(
            a.tool("query", json!({"connection": "Other", "sql": "SELECT nothing FROM wb_gate"})).is_err()
        );
        has(3);
        let change = |sql: &str| json!({"connection": "Other", "sql": sql, "why": "x"});
        let (r, got) =
            decided(&g, &a, change("DELETE FROM wb_gate WHERE id > 1; UPDATE wb_gate SET a = 'b'"), true, "");
        assert_eq!(r["touches"][0]["rows"], "2", "{url}: {r}");
        got.unwrap_or_else(|e| panic!("{url}: {e}"));
        has(1);
        let (_, got) =
            decided(&g, &a, change("DELETE FROM wb_gate; INSERT INTO wb_gate VALUES (NULL, 'x')"), true, "");
        assert!(
            got.unwrap_err().contains("Nothing was changed")
                || url.contains("mysql")
                || url.contains("mariadb")
                || url.contains("oracle")
        );
        has(1);
        assert!(
            a.tool("make_branch", json!({"connection": "Other", "name": "x"}))
                .unwrap_err()
                .contains("no branches")
        );
        drop(g);
        done(&mut *own, "DROP TABLE wb_gate").unwrap();
    }
}

/// Stands open a while for a real client, tried by hand:
/// `cargo test -p wb-core --test gate -- --ignored --nocapture`.
#[test]
#[ignore = "for trying a client by hand"]
fn stands_open() {
    let app = Arc::new(App::default());
    *app.all.lock().unwrap() = vec![saved("a", "Shop", local("open", json!({"agents": "ask"})))];
    let g = opened(&app, "open");
    println!("{} {}", g.port(), g.token());
    std::thread::sleep(Duration::from_secs(20));
    println!("{:#}", g.status());
}
