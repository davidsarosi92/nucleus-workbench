// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! A database reached through an SSH server: a port of this computer leads
//! there for as long as the session lives. The server must be one the user
//! knows: by their own `known_hosts`, or by the workbench's, into which
//! they put it ([`trust`]).

use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use russh::client::{self, AuthResult, Handle, KeyboardInteractiveAuthResponse};
use russh::keys::{self, HashAlg, PrivateKeyWithHashAlg, PublicKey, PublicKeyOrCertificate};
use russh::{Disconnect, Preferred};
use serde::Deserialize;
use tokio::net::TcpListener;
use tokio::runtime::Runtime;
use tokio::task::JoinHandle;

use crate::driver::Failure;

const PATIENCE: Duration = Duration::from_secs(20);

/// The code of the failure that [`trust`] can end.
pub const UNKNOWN: &str = "ssh_unknown_server";

#[derive(Clone, Default, Deserialize)]
pub struct Ssh {
    pub host: String,
    #[serde(default = "usual")]
    pub port: u16,
    pub user: String,
    /// A private key's file; without it the agent's keys are offered, then
    /// the password.
    #[serde(default)]
    pub key: Option<String>,
    /// The password; of the key's file, if there is one.
    #[serde(default)]
    pub secret: Option<String>,
}

fn usual() -> u16 {
    22
}

// The secret never reaches a log.
impl std::fmt::Debug for Ssh {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}@{}:{}", self.user, self.host, self.port)
    }
}

fn runtime() -> &'static Runtime {
    static R: OnceLock<Runtime> = OnceLock::new();
    R.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("ssh")
            .enable_all()
            .build()
            .expect("threads can be started")
    })
}

type Seen = Mutex<HashMap<(String, u16), PublicKey>>;

/// The keys of the servers that were not known, for [`trust`].
fn seen() -> &'static Seen {
    static S: OnceLock<Seen> = OnceLock::new();
    S.get_or_init(Mutex::default)
}

fn own_list(data: &Path) -> PathBuf {
    data.join("known_hosts")
}

/// The user's own, and the workbench's.
fn lists(data: &Path) -> Vec<PathBuf> {
    let home = std::env::home_dir().map(|h| h.join(".ssh").join("known_hosts"));
    home.into_iter().chain([own_list(data)]).collect()
}

/// From now on the server at `host` is the one with this key, which it
/// showed when last connected to.
pub fn trust(data: &Path, host: &str, port: u16, fingerprint: &str) -> Result<(), String> {
    let at = (host.to_string(), port);
    let mut seen = seen().lock().unwrap_or_else(|e| e.into_inner());
    let key = seen.get(&at).filter(|k| k.fingerprint(HashAlg::Sha256).to_string() == fingerprint);
    let key = key.ok_or("the server showed another key meanwhile: connect again")?;
    keys::known_hosts::learn_known_hosts_path(host, port, key, own_list(data)).map_err(|e| e.to_string())?;
    seen.remove(&at);
    Ok(())
}

/// Compares the server's key with those known.
struct Check {
    lists: Vec<PathBuf>,
    host: String,
    port: u16,
    /// Why it was refused.
    why: Arc<Mutex<Option<Failure>>>,
}

impl Check {
    fn judge(&self, key: &PublicKey) -> Result<(), Failure> {
        let at = format!("{}:{}", self.host, self.port);
        let print = key.fingerprint(HashAlg::Sha256).to_string();
        let whole = key.to_openssh().unwrap_or_default();
        let body = whole.split(' ').nth(1).unwrap_or("?");
        let mut others = false;
        for l in &self.lists {
            let text = std::fs::read_to_string(l).unwrap_or_default();
            if text.lines().any(|t| t.starts_with("@revoked") && t.contains(body)) {
                return Err(Failure::lost(format!("The key of {at} is revoked in {}.", l.display())));
            }
            let known = keys::known_hosts::known_host_keys_path(&self.host, self.port, l)
                .map_err(|e| Failure::lost(format!("{}: {e}", l.display())))?;
            if known.iter().any(|(_, k)| k.key_data() == key.key_data()) {
                return Ok(());
            }
            if let Some((line, _)) = known.iter().find(|(_, k)| k.algorithm() == key.algorithm()) {
                return Err(Failure::lost(format!(
                    "The SSH server at {at} has another key than before ({print}). Someone may be in between, \
                     or the server was set up anew. Ask who runs it; if it is right, remove line {line} of {} \
                     and connect again.",
                    l.display()
                )));
            }
            others |= !known.is_empty();
        }
        let more = if others { " It is known by a key of another kind only." } else { "" };
        seen().lock().unwrap_or_else(|e| e.into_inner()).insert((self.host.clone(), self.port), key.clone());
        Err(Failure {
            code: UNKNOWN.into(),
            message: format!("The SSH server at {at} is not known yet.{more} Its key is {print}"),
            hint: Some(print),
            lost: true,
        })
    }
}

impl client::Handler for Check {
    type Error = russh::Error;

    async fn check_server_key(&mut self, key: &PublicKeyOrCertificate) -> Result<bool, Self::Error> {
        let r = match key {
            PublicKeyOrCertificate::PublicKey { key, .. } => self.judge(key),
            PublicKeyOrCertificate::Certificate(_) => {
                Err(Failure::lost("SSH servers with certificates are not supported"))
            }
        };
        let fine = r.is_ok();
        *self.why.lock().unwrap_or_else(|e| e.into_inner()) = r.err();
        Ok(fine)
    }
}

/// Leads to the database until it is dropped.
pub struct Tunnel {
    pub at: SocketAddr,
    session: Arc<Handle<Check>>,
    listening: JoinHandle<()>,
}

impl std::fmt::Debug for Tunnel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "through {}", self.at)
    }
}

impl Drop for Tunnel {
    fn drop(&mut self) {
        self.listening.abort();
        let session = Arc::clone(&self.session);
        runtime().spawn(async move {
            let _ = session.disconnect(Disconnect::ByApplication, "", "").await;
        });
    }
}

impl Tunnel {
    /// `host` and `port` as the SSH server sees them; `data`: the
    /// workbench's own folder.
    pub fn open(ssh: &Ssh, host: &str, port: u16, data: &Path) -> Result<Self, Failure> {
        runtime().block_on(async {
            tokio::time::timeout(PATIENCE, Self::start(ssh, host, port, data)).await.unwrap_or_else(|_| {
                Err(Failure::lost(format!("The SSH server {}:{} does not answer.", ssh.host, ssh.port)))
            })
        })
    }

    async fn start(ssh: &Ssh, host: &str, port: u16, data: &Path) -> Result<Self, Failure> {
        let at = format!("{}:{}", ssh.host, ssh.port);
        let bad = |e: &dyn std::fmt::Display| Failure::lost(format!("SSH to {at}: {e}"));
        let lists = lists(data);
        // The kinds of key it is known by first, so that it shows that one.
        let known: Vec<_> = lists
            .iter()
            .filter_map(|l| keys::known_hosts::known_host_keys_path(&ssh.host, ssh.port, l).ok())
            .flatten()
            .map(|(_, k)| k.algorithm())
            .collect();
        let mut preferred = Preferred::default();
        let mut kinds = preferred.key.to_vec();
        kinds.sort_by_key(|a| {
            let rsa = matches!(a, keys::Algorithm::Rsa { .. });
            !known.iter().any(|k| k == a || rsa && matches!(k, keys::Algorithm::Rsa { .. }))
        });
        preferred.key = kinds.into();
        let mut config = client::Config::default();
        config.nodelay = true;
        config.preferred = preferred;
        // One gone without a word is noticed.
        config.keepalive_interval = Some(Duration::from_secs(15));
        let why = Arc::default();
        let check = Check { lists, host: ssh.host.clone(), port: ssh.port, why: Arc::clone(&why) };
        let mut session = match client::connect(Arc::new(config), (ssh.host.as_str(), ssh.port), check).await
        {
            Ok(s) => s,
            Err(e) => {
                let refused = why.lock().unwrap_or_else(|e| e.into_inner()).take();
                return Err(refused.unwrap_or_else(|| bad(&e)));
            }
        };
        log_in(&mut session, ssh).await.map_err(|e| bad(&e))?;
        // Told now, not by a database that seems to hang up.
        let probe = session.channel_open_direct_tcpip(host, port.into(), "127.0.0.1", 0).await;
        let probe = probe.map_err(|e| {
            Failure::lost(format!("The SSH server {at} cannot reach {host}:{port} from where it is: {e}"))
        })?;
        let _ = probe.close().await;
        let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
        let here = listener.local_addr()?;
        let session = Arc::new(session);
        let (through, host) = (Arc::clone(&session), host.to_string());
        let listening = tokio::spawn(async move {
            while let Ok((mut tcp, from)) = listener.accept().await {
                let _ = tcp.set_nodelay(true);
                let (through, host) = (Arc::clone(&through), host.clone());
                tokio::spawn(async move {
                    let from_port = from.port().into();
                    let c =
                        through.channel_open_direct_tcpip(host, port.into(), "127.0.0.1", from_port).await;
                    if let Ok(c) = c {
                        let _ = tokio::io::copy_bidirectional(&mut tcp, &mut c.into_stream()).await;
                    }
                });
            }
        });
        Ok(Self { at: here, session, listening })
    }
}

type Agent =
    keys::agent::client::AgentClient<Box<dyn keys::agent::client::AgentStream + Send + Unpin + 'static>>;

async fn agent() -> Option<Agent> {
    use keys::agent::client::AgentClient;
    #[cfg(unix)]
    return AgentClient::connect_env().await.ok().map(AgentClient::dynamic);
    #[cfg(windows)]
    return AgentClient::connect_named_pipe(r"\\.\pipe\openssh-ssh-agent")
        .await
        .ok()
        .map(AgentClient::dynamic);
}

async fn log_in(s: &mut Handle<Check>, ssh: &Ssh) -> Result<(), String> {
    let wrong = |e: russh::Error| e.to_string();
    let secret = ssh.secret.as_deref().filter(|s| !s.is_empty());
    if let Some(file) = ssh.key.as_deref().filter(|k| !k.is_empty()) {
        let key = keys::load_secret_key(file, secret).map_err(|e| match (&e, secret) {
            (keys::Error::KeyIsEncrypted, _) => format!("{file} needs its password"),
            (_, Some(_)) => format!("{file} cannot be opened: is its password right? ({e})"),
            _ => format!("{file}: {e}"),
        })?;
        let hash = s.best_supported_rsa_hash().await.map_err(wrong)?.flatten();
        let key = PrivateKeyWithHashAlg::new(Arc::new(key), hash);
        return match s.authenticate_publickey(&ssh.user, key).await.map_err(wrong)? {
            AuthResult::Success => Ok(()),
            AuthResult::Failure { .. } => Err(format!("{} may not log in with the key in {file}", ssh.user)),
        };
    }
    let mut offered = 0;
    // A password given is meant to be used; servers end it after some tries.
    if secret.is_none()
        && let Some(mut agent) = agent().await
    {
        let hash = s.best_supported_rsa_hash().await.map_err(wrong)?.flatten();
        for id in agent.request_identities().await.unwrap_or_default().into_iter().take(5) {
            let keys::agent::AgentIdentity::PublicKey { key, .. } = id else { continue };
            offered += 1;
            let hash = hash.filter(|_| matches!(key.algorithm(), keys::Algorithm::Rsa { .. }));
            match s.authenticate_publickey_with(&ssh.user, key, hash, &mut agent).await {
                Ok(AuthResult::Success) => return Ok(()),
                Ok(_) => {}
                Err(e) => return Err(format!("the SSH agent: {e}")),
            }
        }
    }
    let Some(secret) = secret else {
        return Err(match offered {
            0 => "a password or a key is needed: the SSH agent has none".into(),
            n => format!("{} may not log in with the {n} keys of the SSH agent", ssh.user),
        });
    };
    if s.authenticate_password(&ssh.user, secret).await.map_err(wrong)?.success() {
        return Ok(());
    }
    // The same password, where the server asks for it in its own words.
    let mut r = s.authenticate_keyboard_interactive_start(&ssh.user, None).await.map_err(wrong)?;
    for _ in 0..3 {
        let KeyboardInteractiveAuthResponse::InfoRequest { prompts, .. } = &r else { break };
        if prompts.len() > 1 || prompts.iter().any(|p| p.echo) {
            return Err("the server asks for more than a password: use a key or the SSH agent".into());
        }
        let answers = prompts.iter().map(|_| secret.to_string()).collect();
        r = s.authenticate_keyboard_interactive_respond(answers).await.map_err(wrong)?;
    }
    match r {
        KeyboardInteractiveAuthResponse::Success => Ok(()),
        _ => Err(format!("the user or the password is wrong ({})", ssh.user)),
    }
}

/// The server in a JDBC address, and where it stands there; `example`: an
/// address with the usual port.
pub fn server_in(url: &str, example: &str) -> Result<(std::ops::Range<usize>, String, u16), String> {
    let none = || "The address names no server that could be reached through SSH.".to_string();
    let start = match (url.find("//"), url.find('@')) {
        (Some(i), _) => i + 2,
        // Oracle's older form.
        (None, Some(i)) if !url[i..].starts_with("@(") => i + 1,
        _ => return Err(none()),
    };
    let rest = &url[start..];
    let end = rest.find(['/', ';', '?']).unwrap_or(rest.len());
    let whole = &rest[..end];
    let from = whole.rfind('@').map_or(0, |i| i + 1);
    let server = &whole[from..];
    if server.contains(',') {
        return Err("Through SSH one server can be reached: name only that in the address.".into());
    }
    let (host, port) = match server.strip_prefix('[').and_then(|s| s.split_once(']')) {
        Some((v6, after)) => (v6, after.strip_prefix(':')),
        None => {
            // `host:port:sid`
            let mut p = server.splitn(3, ':');
            (p.next().unwrap_or(""), p.next())
        }
    };
    let given = port.filter(|p| !p.is_empty());
    let length = match (server.starts_with('['), given) {
        (true, Some(p)) => host.len() + 3 + p.len(),
        (true, None) => host.len() + 2,
        (false, Some(p)) => host.len() + 1 + p.len(),
        (false, None) => server.len(),
    };
    let port = match given {
        Some(p) => p.parse().map_err(|_| format!("{p} is not a port"))?,
        None if example.is_empty() || example == url => {
            return Err("Through SSH the port is needed in the address too.".into());
        }
        None => server_in(example, "")?.2,
    };
    // SQL Server's named instance: its port is what counts.
    let host = host.split('\\').next().unwrap_or("");
    if host.is_empty() {
        return Err(none());
    }
    let at = start + from;
    Ok((at..at + length, host.into(), port))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn servers_in_addresses() {
        let on = |url: &str, example: &str| {
            server_in(url, example)
                .map(|(r, h, p)| format!("{}127.0.0.1:1{} {h} {p}", &url[..r.start], &url[r.end..]))
        };
        let pg = "jdbc:postgresql://host:5432/database";
        assert_eq!(
            on("jdbc:postgresql://db.x:5433/a?b=//c", pg).unwrap(),
            "jdbc:postgresql://127.0.0.1:1/a?b=//c db.x 5433"
        );
        assert_eq!(on("jdbc:postgresql://db/a", pg).unwrap(), "jdbc:postgresql://127.0.0.1:1/a db 5432");
        assert_eq!(on("jdbc:postgresql://[::1]:5/a", pg).unwrap(), "jdbc:postgresql://127.0.0.1:1/a ::1 5");
        assert_eq!(
            on(r"jdbc:sqlserver://h\i:1433;databaseName=x", "").unwrap(),
            "jdbc:sqlserver://127.0.0.1:1;databaseName=x h 1433"
        );
        assert_eq!(
            on("jdbc:oracle:thin:@//h:1521/s", "").unwrap(),
            "jdbc:oracle:thin:@//127.0.0.1:1/s h 1521"
        );
        assert_eq!(on("jdbc:oracle:thin:@h:1521:s", "").unwrap(), "jdbc:oracle:thin:@127.0.0.1:1:s h 1521");
        assert_eq!(on("jdbc:x://u@h:9", "").unwrap(), "jdbc:x://u@127.0.0.1:1 h 9");
        assert!(on("jdbc:mysql://a:1,b:2/x", "").unwrap_err().contains("one server"));
        assert!(on("jdbc:x://h/a", "").unwrap_err().contains("port"));
        assert!(on("jdbc:sqlite:/a/b", "").unwrap_err().contains("no server"));
        assert!(on("jdbc:oracle:thin:@(DESCRIPTION=x)", "").is_err());
    }
}
