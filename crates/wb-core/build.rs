// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! Compiles the JDBC host into the core, on desktops. Without a JDK the
//! core is built all the same, and says so when a JDBC driver is used.

use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    println!("cargo::rerun-if-changed=java");
    println!("cargo::rerun-if-env-changed=JAVA_HOME");
    let out = PathBuf::from(std::env::var_os("OUT_DIR").expect("cargo's"));
    let jar = out.join("host.jar");
    let os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let desktop = matches!(&*os, "macos" | "linux" | "windows");
    if !(desktop && compile(&out, &jar)) {
        if desktop {
            println!("cargo::warning=no JDK 17 found: built without JDBC drivers");
        }
        std::fs::write(&jar, b"").expect("OUT_DIR is writable");
    }
}

fn compile(out: &Path, jar: &Path) -> bool {
    let mut homes: Vec<PathBuf> =
        std::env::var_os("JAVA_HOME").map(|h| PathBuf::from(h).join("bin")).into_iter().collect();
    homes.push(PathBuf::new());
    for h in ["/opt/homebrew/opt", "/usr/local/opt"] {
        homes.extend(["openjdk", "openjdk@21", "openjdk@17"].map(|v| Path::new(h).join(v).join("bin")));
    }
    let classes = out.join("classes");
    homes.iter().any(|bin| {
        let ran = |tool: &str, args: &[&std::ffi::OsStr]| {
            Command::new(bin.join(tool)).args(args).output().is_ok_and(|o| {
                let good = o.status.success();
                if !good {
                    for l in String::from_utf8_lossy(&o.stderr).lines().take(20) {
                        println!("cargo::warning={l}");
                    }
                }
                good
            })
        };
        ran(
            "javac",
            &[
                "--release".as_ref(),
                "17".as_ref(),
                "-d".as_ref(),
                classes.as_ref(),
                "java/wb/Host.java".as_ref(),
            ],
        ) && ran("jar", &["cf".as_ref(), jar.as_ref(), "-C".as_ref(), classes.as_ref(), ".".as_ref()])
    })
}
