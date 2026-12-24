// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! For agents that start an MCP server as a program: what comes on the
//! standard input is handed to the running workbench's gate, and its answers
//! are given back. It keeps nothing and decides nothing.

use std::collections::HashMap;
use std::io::{BufRead, Read, Write};
use std::net::{Shutdown, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};

#[path = "../../wb-core/src/place.rs"]
mod place;

const META: &str = "io.modelcontextprotocol/protocolVersion";

#[derive(Default)]
struct Bridge {
    /// What the gate gave the client at its handshake.
    session: Mutex<Option<(String, String)>>,
    /// Requests under way, by their ids.
    open: Mutex<HashMap<String, TcpStream>>,
    busy: AtomicUsize,
}

/// The gate's port and key: read each time, as they may be new.
fn gate() -> Result<(u16, String), String> {
    let closed = "The nucleus workbench is not open, or does not let agents in: its page Agents.";
    let text = std::fs::read(place::gate(&place::data_dir()?)).map_err(|_| closed)?;
    let v: Value = serde_json::from_slice(&text).map_err(|e| e.to_string())?;
    let port = v["port"].as_u64().and_then(|p| u16::try_from(p).ok());
    port.zip(v["token"].as_str().map(str::to_string)).ok_or_else(|| closed.into())
}

/// Nothing that could end a header's line.
fn plain(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).collect()
}

impl Bridge {
    fn send(&self, line: &str, q: &Value) -> Result<Option<Value>, String> {
        let (port, token) = gate()?;
        let method = q["method"].as_str().unwrap_or("");
        let mut head = format!(
            "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {token}\r\n\
             Content-Type: application/json\r\nAccept: application/json, text/event-stream\r\nContent-Length: {}\r\n",
            line.len()
        );
        let mut add = |k: &str, v: &str| head += &format!("{k}: {}\r\n", plain(v));
        if let Some(v) = q["params"]["_meta"][META].as_str() {
            add("MCP-Protocol-Version", v);
            add("Mcp-Method", method);
            if let Some(n) = q["params"]["name"].as_str() {
                add("Mcp-Name", n);
            }
        } else if let Some((version, session)) = &*self.session.lock().unwrap() {
            add("MCP-Protocol-Version", version);
            add("Mcp-Session-Id", session);
        }
        let mut s = TcpStream::connect(("127.0.0.1", port))
            .map_err(|_| "The nucleus workbench is not open, or does not let agents in: its page Agents.")?;
        let key = q["id"].to_string();
        if let Ok(other) = s.try_clone() {
            self.open.lock().unwrap().insert(key.clone(), other);
        }
        let mut out = Vec::new();
        let r = s
            .write_all(format!("{head}\r\n{line}").as_bytes())
            .and_then(|()| s.read_to_end(&mut out))
            .map_err(|e| e.to_string());
        let cancelled = self.open.lock().unwrap().remove(&key).is_none();
        if cancelled {
            return Ok(None);
        }
        r?;
        let out = String::from_utf8_lossy(&out);
        let (head, body) = out.split_once("\r\n\r\n").ok_or("The workbench closed while it was asked.")?;
        if body.is_empty() {
            return Ok(None);
        }
        let v: Value = serde_json::from_str(body).map_err(|e| e.to_string())?;
        if let Some(why) = v["error"].as_str() {
            return Err(why.into());
        }
        if method == "initialize"
            && let Some(version) = v["result"]["protocolVersion"].as_str()
        {
            let id = head.lines().find_map(|l| l.strip_prefix("Mcp-Session-Id: ")).unwrap_or("");
            *self.session.lock().unwrap() = Some((version.into(), id.into()));
        }
        Ok(Some(v))
    }

    fn take(&self, line: &str) {
        let q: Value = match serde_json::from_str(line) {
            Ok(q) => q,
            Err(_) => {
                return tell(
                    &json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": "not JSON"}}),
                );
            }
        };
        if q["method"] == "notifications/cancelled" {
            if let Some(s) = self.open.lock().unwrap().remove(&q["params"]["requestId"].to_string()) {
                let _ = s.shutdown(Shutdown::Both);
            }
            return;
        }
        let id = &q["id"];
        match self.send(line, &q) {
            Ok(Some(v)) if !id.is_null() => tell(&v),
            Ok(_) => {}
            Err(_) if id.is_null() => {}
            Err(why) => tell(&json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32000, "message": why}})),
        }
    }
}

fn tell(v: &Value) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{v}").and_then(|()| out.flush());
}

fn main() {
    let b = Arc::<Bridge>::default();
    for line in std::io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        // The handshake's end is waited for: what follows needs it.
        if line.contains("\"initialize\"") {
            b.take(&line);
            continue;
        }
        b.busy.fetch_add(1, Ordering::Relaxed);
        let own = Arc::clone(&b);
        std::thread::spawn(move || {
            own.take(&line);
            own.busy.fetch_sub(1, Ordering::Relaxed);
        });
    }
    // The client is gone; what is nearly done may end.
    for _ in 0..20 {
        if b.busy.load(Ordering::Relaxed) == 0 {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}
