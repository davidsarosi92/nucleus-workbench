// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! Where the app keeps what is its own. The bridge for agents is built with
//! this file too: it needs nothing else of the core.

use std::path::{Path, PathBuf};

/// The workbench's own folder on this system.
pub fn data_dir() -> Result<PathBuf, String> {
    let var = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    if let Some(d) = var("WORKBENCH_DATA") {
        return Ok(d);
    }
    let base = if cfg!(target_os = "macos") {
        var("HOME").map(|h| h.join("Library/Application Support"))
    } else if cfg!(windows) {
        var("LOCALAPPDATA")
    } else {
        var("XDG_DATA_HOME").or_else(|| var("HOME").map(|h| h.join(".local/share")))
    };
    base.map(|b| b.join("nucleus-workbench")).ok_or_else(|| "no folder for the app's data".into())
}

/// Where the gate for agents writes its port and key, while it is open.
pub fn gate(data: &Path) -> PathBuf {
    data.join("agents.json")
}
