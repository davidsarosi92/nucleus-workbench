// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! The bridge as a client starts it, before a gate that only listens.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

fn request(l: &TcpListener) -> (String, TcpStream) {
    let (mut s, _) = l.accept().unwrap();
    let mut buf = Vec::new();
    let mut b = [0u8; 1];
    while !buf.ends_with(b"\r\n\r\n") {
        s.read_exact(&mut b).unwrap();
        buf.push(b[0]);
    }
    let head = String::from_utf8(buf).unwrap();
    let n = head.lines().find_map(|l| l.strip_prefix("Content-Length: ")).unwrap().parse().unwrap();
    let mut body = vec![0; n];
    s.read_exact(&mut body).unwrap();
    (head + std::str::from_utf8(&body).unwrap(), s)
}

fn reply(mut s: TcpStream, extra: &str, body: &str) {
    write!(s, "HTTP/1.1 200 OK\r\n{extra}Content-Length: {}\r\n\r\n{body}", body.len()).unwrap();
}

fn start(data: &std::path::Path) -> (Child, ChildStdin, BufReader<ChildStdout>) {
    let mut c = Command::new(env!("CARGO_BIN_EXE_workbench-mcp"))
        .env("WORKBENCH_DATA", data)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let (i, o) = (c.stdin.take().unwrap(), BufReader::new(c.stdout.take().unwrap()));
    (c, i, o)
}

#[test]
fn hands_over_and_back() {
    let data = std::env::temp_dir().join(format!("wb-bridge-{}", std::process::id()));
    std::fs::create_dir_all(&data).unwrap();
    let (mut c, mut i, mut o) = start(&data);
    let mut line = || {
        let mut l = String::new();
        o.read_line(&mut l).unwrap();
        l
    };
    // Nothing is open.
    writeln!(i, r#"{{"jsonrpc":"2.0","id":1,"method":"ping"}}"#).unwrap();
    assert!(line().contains("is not open"));

    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    std::fs::write(data.join("agents.json"), format!(r#"{{"port":{port},"token":"key"}}"#)).unwrap();
    writeln!(i, r#"{{"jsonrpc":"2.0","id":2,"method":"initialize","params":{{}}}}"#).unwrap();
    let (q, s) = request(&l);
    assert!(q.contains("Authorization: Bearer key\r\n") && !q.contains("MCP-Protocol-Version"), "{q}");
    reply(
        s,
        "Mcp-Session-Id: 41\r\n",
        r#"{"jsonrpc":"2.0","id":2,"result":{"protocolVersion":"2025-11-25"}}"#,
    );
    assert!(line().contains("2025-11-25"));

    // The second is answered while the first waits; the first is called off.
    writeln!(i, r#"{{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{{"name":"a"}}}}"#).unwrap();
    let (q, mut first) = request(&l);
    assert!(q.contains("MCP-Protocol-Version: 2025-11-25\r\nMcp-Session-Id: 41\r\n"), "{q}");
    writeln!(i, r#"{{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{{"name":"b\r\nX: y","_meta":{{"io.modelcontextprotocol/protocolVersion":"2026-07-28"}}}}}}"#).unwrap();
    let (q, s) = request(&l);
    assert!(q.contains("Mcp-Method: tools/call\r\nMcp-Name: bX: y\r\n") && !q.contains("Session"), "{q}");
    reply(s, "", r#"{"jsonrpc":"2.0","id":4,"result":{}}"#);
    assert!(line().contains(r#""id":4"#));
    writeln!(i, r#"{{"jsonrpc":"2.0","method":"notifications/cancelled","params":{{"requestId":3}}}}"#)
        .unwrap();
    assert_eq!(first.read(&mut [0; 1]).unwrap_or(0), 0);
    // Refused by the gate itself.
    writeln!(i, r#"{{"jsonrpc":"2.0","id":5,"method":"ping"}}"#).unwrap();
    let (_, s) = request(&l);
    reply(s, "", r#"{"error":"the workbench's key is needed"}"#);
    let e = line();
    assert!(e.contains("key is needed") && e.contains(r#""id":5"#), "{e}");
    drop(i);
    assert!(c.wait().unwrap().success());
    let _ = std::fs::remove_dir_all(data);
}
