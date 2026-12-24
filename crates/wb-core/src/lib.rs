// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! The workbench's core. The UI holds no logic of its own: it asks here,
//! and nothing it asks makes it wait.

pub mod admin;
pub mod complete;
pub mod design;
pub mod diagram;
pub mod driver;
pub mod export;
pub mod format;
pub mod home;
pub mod jdbc;
pub mod library;
pub mod migrate;
pub mod nucleus;
pub mod params;
pub mod script;
pub mod session;
pub mod sort;
pub mod sql;
pub mod store;

use driver::{Failure, Session, Target};

/// The embedded engine's settings: small, it runs beside the UI.
const LOCAL: &str = "cache=32MB,history=1h";

/// Opens a session of `target`; `data` is the folder the added drivers are in.
pub fn connect(target: &Target, data: &std::path::Path) -> Result<Box<dyn Session>, Failure> {
    Ok(match target {
        Target::Nucleus { host, port, user, password, database, tls, files } => {
            Box::new(nucleus::Nucleus::connect(host, *port, user, password.clone(), database, *tls, files)?)
        }
        Target::Jdbc { id, url, user, password } => {
            let library = library::Library::open(data).map_err(Failure::lost)?;
            Box::new(jdbc::Jdbc::connect(&library, id, url, user, password)?)
        }
        Target::Local { path, database } => {
            Box::new(nucleus::Nucleus::shared(path, LOCAL, database.as_deref())?)
        }
    })
}
