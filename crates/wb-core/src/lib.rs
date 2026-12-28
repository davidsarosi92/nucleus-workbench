// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! The workbench's core. The UI holds no logic of its own: it asks here,
//! and nothing it asks makes it wait.

pub mod admin;
pub mod colour;
pub mod compare;
pub mod complete;
pub mod databases;
pub mod design;
pub mod diagram;
pub mod drawing;
pub mod driver;
pub mod edit;
pub mod export;
pub mod filter;
pub mod format;
pub mod gate;
pub mod gather;
pub mod guard;
pub mod home;
pub mod import;
pub mod jdbc;
pub mod known;
pub mod library;
pub mod links;
pub mod migrate;
pub mod migrations;
pub mod nearby;
pub mod network;
pub mod nucleus;
pub mod objects;
pub mod params;
pub mod place;
pub mod pretty;
pub mod quality;
pub mod routines;
pub mod schedules;
pub mod script;
pub mod seed;
pub mod session;
pub mod sort;
pub mod sql;
pub mod stats;
pub mod store;
pub mod tunnel;
pub mod types;
pub mod update;
pub mod views;

use driver::{Failure, Session, Target};

/// The embedded engine's settings: small, it runs beside the UI.
const LOCAL: &str = "cache=32MB,history=1h";

/// Opens a session of `target`; `data` is the folder the added drivers are in.
pub fn connect(target: &Target, data: &std::path::Path) -> Result<Box<dyn Session>, Failure> {
    Ok(match target {
        Target::Nucleus { host, port, user, password, database, tls, files, ssh } => {
            let tunnel = ssh.as_ref().map(|s| tunnel::Tunnel::open(s, host, *port, data)).transpose()?;
            let password = password.clone();
            Box::new(nucleus::Nucleus::connect(host, *port, user, password, database, *tls, files, tunnel)?)
        }
        Target::Jdbc { id, url, user, password, ssh } => {
            let library = library::Library::open(data).map_err(Failure::lost)?;
            let Some(ssh) = ssh else {
                return Ok(Box::new(jdbc::Jdbc::connect(&library, id, url, user, password)?));
            };
            let (tunnel, url) = jdbc::through(ssh, url, data)?;
            let mut s = jdbc::Jdbc::connect(&library, id, &url, user, password)?;
            s.keep(tunnel);
            Box::new(s)
        }
        Target::Local { path, database } => {
            Box::new(nucleus::Nucleus::shared(path, LOCAL, database.as_deref())?)
        }
    })
}
