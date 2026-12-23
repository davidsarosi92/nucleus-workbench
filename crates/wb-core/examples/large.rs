// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! What the grid will feel: `cargo run --release --example large [rows]`.
//! Rows come from the embedded engine; windows are read as a UI at 120 Hz
//! would, while the result arrives and after.

use std::time::{Duration, Instant};

use wb_core::driver::Target;
use wb_core::session::{Conn, Limits};

fn rss_mb() -> u64 {
    let pid = std::process::id().to_string();
    let o = std::process::Command::new("ps").args(["-o", "rss=", "-p", &pid]).output().unwrap();
    String::from_utf8(o.stdout).unwrap().trim().parse::<u64>().unwrap() / 1024
}

fn report(what: &str, mut t: Vec<Duration>) {
    t.sort();
    let at = |p: f64| t[((t.len() - 1) as f64 * p) as usize].as_micros();
    println!("{what}: {} windows, µs p50 {} p99 {} max {}", t.len(), at(0.5), at(0.99), at(1.0));
}

fn main() {
    let rows: u64 = std::env::args().nth(1).map_or(10_000_000, |a| a.parse().unwrap());
    let t = Target::Local { path: ":memory:".into(), database: None };
    let limits = Limits { spill: std::env::temp_dir(), memory: 64 << 20 };
    let c = Conn::open(Box::new(move || wb_core::connect(&t, &std::env::temp_dir())), limits);
    let sql = format!(
        "SELECT i AS id, 'Customer ' || i::text AS name, i % 97 AS region, i * 1.5::float8 AS total, \
         TIMESTAMP '2024-01-01' + i * INTERVAL '1 second' AS placed, i % 3 = 0 AS paid \
         FROM generate_series(1, {rows}) AS g(i)"
    );
    let base = rss_mb();
    let run = c.run(&sql, 0);
    let columns = [0, 1, 2, 3, 4, 5];
    let (mut live, mut peak) = (Vec::new(), 0);
    while !run.status().phase.over() {
        if let Some(set) = run.result() {
            let from = Instant::now();
            let have = set.usage().rows;
            std::hint::black_box(set.window(have.saturating_sub(60), 60, &columns));
            live.push(from.elapsed());
            if live.len() % 64 == 0 {
                peak = peak.max(rss_mb());
            }
        }
        std::thread::sleep(Duration::from_millis(8));
    }
    let s = run.status();
    println!("{s:#?}");
    println!("memory: {base} MB before, {peak} MB at most, {} MB after", rss_mb());
    report("while it arrives", live);
    let set = run.result().unwrap();
    let (mut asked, mut loaded) = (Vec::new(), Vec::new());
    let mut at = 1u64;
    for _ in 0..500 {
        at = at.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        let first = at % (rows - 60);
        let from = Instant::now();
        let mut w = set.window(first, 60, &columns);
        asked.push(from.elapsed());
        while w[8..8 + 360].contains(&4) {
            std::thread::sleep(Duration::from_micros(200));
            w = set.window(first, 60, &columns);
        }
        loaded.push(from.elapsed());
    }
    report("random jumps, the call", asked);
    report("random jumps, until shown", loaded);
    println!("memory: {} MB after the jumps", rss_mb());

    let dir = std::env::temp_dir().join(format!("wb-large-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for (what, column) in [("a number", 2), ("a text", 1)] {
        let from = Instant::now();
        let s = wb_core::sort::sorted(&set, column, true, 96 << 20, dir.join("sort"), &Default::default())
            .unwrap();
        println!("sorted by {what} in {:?}, {} MB, {:?}", from.elapsed(), rss_mb(), s.usage());
    }
    for kind in [wb_core::export::Kind::Csv, wb_core::export::Kind::Json, wb_core::export::Kind::Xlsx] {
        let o = wb_core::export::Options { kind, ..Default::default() };
        let from = Instant::now();
        let w = wb_core::export::export(&set, &o, &dir.join("out"), &Default::default()).unwrap();
        println!("{kind:?} in {:?}, {} MB, {w:?}", from.elapsed(), rss_mb());
    }
    std::fs::remove_dir_all(&dir).unwrap();
}
