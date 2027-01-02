// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! The workbench's core. The UI holds no logic of its own: it asks here,
//! and nothing it asks makes it wait.

pub mod admin;
pub mod building;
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
#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub mod fetch;
pub mod filter;
pub mod find;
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
#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub mod maven;
pub mod migrate;
pub mod migrations;
pub mod nearby;
pub mod network;
pub mod nucleus;
pub mod objects;
pub mod params;
pub mod place;
pub mod places;
pub mod pretty;
pub mod quality;
pub mod renaming;
pub mod routines;
pub mod rows;
pub mod schedules;
pub mod script;
pub mod seed;
pub mod session;
pub mod simulate;
pub mod sort;
pub mod sql;
pub mod stats;
pub mod stepping;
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

/// What a nucleus is asked for to be on a branch, or in another database: the
/// next is tried where the one before is not there. Up to 0.4.9 a branch was
/// named alone, as one of the main database still is.
fn named(own: &str, database: Option<&str>, branch: Option<&str>) -> Vec<String> {
    let base = database.unwrap_or(own);
    let Some(b) = branch else { return vec![base.into()] };
    let base = base.split('@').next().unwrap_or_default();
    match base {
        "" | "nucleus" => vec![b.into()],
        _ if database.is_some() => vec![format!("{base}@{b}")],
        // What was connected to may be a branch itself.
        _ => vec![format!("{base}@{b}"), b.into()],
    }
}

/// Opens it on a branch, or in another database of the same server with the
/// same login.
pub fn connect_in(
    t: Target,
    branch: Option<&str>,
    to: Option<&str>,
    data: &std::path::Path,
) -> Result<Box<dyn Session>, Failure> {
    let mut t = t;
    match &mut t {
        Target::Nucleus { database: own, .. } => {
            let mut last = Err(Failure::new("no database is named"));
            for name in named(&own.clone(), to, branch) {
                let mut t = t.clone();
                if let Target::Nucleus { database, .. } = &mut t {
                    *database = name;
                }
                last = connect(&t, data);
                if !last.as_ref().is_err_and(|e| e.code == "3D000") {
                    break;
                }
            }
            return last;
        }
        Target::Local { database, .. } => {
            if let Some(b) = branch {
                *database = Some(b.into());
            }
        }
        Target::Jdbc { url, .. } => {
            if let Some(d) = to {
                *url = databases::beside(url, d)
                    .ok_or_else(|| Failure::new("another database cannot be told in this address"))?;
            }
        }
    }
    connect(&t, data)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_branch_of_another_database() {
        assert_eq!(named("nucleus", None, None), ["nucleus"]);
        assert_eq!(named("nucleus", None, Some("dev")), ["dev"]);
        assert_eq!(named("shop", None, Some("dev")), ["shop@dev", "dev"]);
        assert_eq!(named("shop@old", None, Some("dev")), ["shop@dev", "dev"]);
        assert_eq!(named("nucleus", Some("shop"), Some("dev")), ["shop@dev"]);
        assert_eq!(named("dev", Some("nucleus"), Some("x")), ["x"]);
    }
}
