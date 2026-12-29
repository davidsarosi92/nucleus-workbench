// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! What the workbench remembers, in a nucleus of its own: the saved
//! connections and queries, and the log. Passwords are not in it but in the system's
//! keychain ([`Vault`]). Calls may use the disk: not for the UI's thread.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex;

use nucleus_client::Value;
use serde::{Deserialize, Serialize};

use crate::driver::Failure;
use crate::known::Note;
use crate::nucleus::Nucleus;
use crate::params::Query;
use crate::store::lock;

/// Log entries kept.
const LOG: i64 = 5_000;

/// Where passwords are kept, by the connection's id.
pub trait Vault: Send + Sync {
    fn get(&self, key: &str) -> Result<Option<String>, String>;
    fn set(&self, key: &str, secret: &str) -> Result<(), String>;
    fn remove(&self, key: &str) -> Result<(), String>;
}

/// The system's keychain.
pub struct Keychain;

#[cfg(not(any(target_os = "android", target_os = "ios")))]
impl Vault for Keychain {
    fn get(&self, key: &str) -> Result<Option<String>, String> {
        match entry(key)?.get_password() {
            Ok(p) => Ok(Some(p)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(e.to_string()),
        }
    }
    fn set(&self, key: &str, secret: &str) -> Result<(), String> {
        entry(key)?.set_password(secret).map_err(|e| e.to_string())
    }
    fn remove(&self, key: &str) -> Result<(), String> {
        match entry(key)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(e.to_string()),
        }
    }
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn entry(key: &str) -> Result<keyring::Entry, String> {
    keyring::Entry::new("nucleus workbench", key).map_err(|e| e.to_string())
}

#[cfg(any(target_os = "android", target_os = "ios"))]
impl Vault for Keychain {
    fn get(&self, _: &str) -> Result<Option<String>, String> {
        Ok(None)
    }
    fn set(&self, _: &str, _: &str) -> Result<(), String> {
        Err("passwords cannot be kept on this device yet".into())
    }
    fn remove(&self, _: &str) -> Result<(), String> {
        Ok(())
    }
}

/// Passwords in memory only: for tests.
#[derive(Default)]
pub struct Forgetful(Mutex<HashMap<String, String>>);

impl Vault for Forgetful {
    fn get(&self, key: &str) -> Result<Option<String>, String> {
        Ok(lock(&self.0).get(key).cloned())
    }
    fn set(&self, key: &str, secret: &str) -> Result<(), String> {
        lock(&self.0).insert(key.into(), secret.into());
        Ok(())
    }
    fn remove(&self, key: &str) -> Result<(), String> {
        lock(&self.0).remove(key);
        Ok(())
    }
}

/// A connection the user keeps.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
pub struct Saved {
    /// Empty for a new one.
    #[serde(default)]
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub favourite: bool,
    /// What [`crate::driver::Target`] reads, without the password.
    pub target: serde_json::Value,
    #[serde(default)]
    pub last_used: Option<String>,
}

/// Something that happened, as the log shows it.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
pub struct Entry {
    #[serde(default)]
    pub at: String,
    pub connection: String,
    /// `done`, `failed`, `cancelled`; `connected`, `lost`, `closed`.
    pub outcome: String,
    #[serde(default)]
    pub sql: String,
    #[serde(default)]
    pub message: String,
    #[serde(default)]
    pub rows: i64,
    #[serde(default)]
    pub ms: i64,
}

pub struct Home {
    db: Mutex<Nucleus>,
    vault: Box<dyn Vault>,
}

fn why(e: nucleus_client::Error) -> String {
    e.to_string()
}

impl Home {
    pub fn open(data: &Path, vault: Box<dyn Vault>) -> Result<Self, String> {
        let path = data.join("home");
        crate::library::private_dir(data)
            .and_then(|()| crate::library::private_dir(&path))
            .map_err(|e| format!("{}: {e}", path.display()))?;
        let mut db =
            Nucleus::local(&path.to_string_lossy(), "cache=8MB,checkpoint=16MB").map_err(|e| e.message)?;
        for sql in [
            "CREATE TABLE IF NOT EXISTS connections (id text PRIMARY KEY, name text NOT NULL, \
             favourite boolean NOT NULL, target text NOT NULL, last_used timestamptz)",
            "CREATE TABLE IF NOT EXISTS log (seq bigint PRIMARY KEY, at timestamptz NOT NULL, \
             connection text NOT NULL, outcome text NOT NULL, sql text NOT NULL, message text NOT NULL, \
             row_count bigint NOT NULL, ms bigint NOT NULL)",
            "CREATE TABLE IF NOT EXISTS queries (id text PRIMARY KEY, name text NOT NULL, tags text NOT NULL, \
             connection text NOT NULL, sql text NOT NULL, params text NOT NULL)",
            "CREATE TABLE IF NOT EXISTS notes (place text NOT NULL, schema_name text NOT NULL, \
             table_name text NOT NULL, column_name text NOT NULL, note text NOT NULL, private boolean, \
             PRIMARY KEY (place, schema_name, table_name, column_name))",
            "CREATE TABLE IF NOT EXISTS settings (name text PRIMARY KEY, value text NOT NULL)",
        ] {
            db.client().execute(sql, &[]).map_err(why)?;
        }
        Ok(Self { db: Mutex::new(db), vault })
    }

    /// Favourites first, then by name.
    pub fn connections(&self) -> Result<Vec<Saved>, String> {
        let rows = lock(&self.db)
            .client()
            .rows(
                "SELECT id, name, favourite, target, last_used::text FROM connections \
                 ORDER BY favourite DESC, lower(name), id",
                &[],
            )
            .map_err(why)?;
        Ok(rows
            .into_iter()
            .map(|r| Saved {
                id: r[0].to_string(),
                name: r[1].to_string(),
                favourite: r[2] == Value::Bool(true),
                target: serde_json::from_str(&r[3].to_string()).unwrap_or_default(),
                last_used: (!r[4].is_null()).then(|| r[4].to_string()),
            })
            .collect())
    }

    /// Keeps `c`, new or changed; `password`: `None` leaves the one kept.
    /// Answers its id, and why the password could not be kept, if so.
    pub fn save(&self, mut c: Saved, password: Option<&str>) -> Result<(String, Option<String>), String> {
        if c.name.trim().is_empty() {
            return Err("give the connection a name".into());
        }
        let target = c.target.as_object_mut().ok_or("a connection's target is an object")?;
        target.remove("password");
        // `None`: the one kept stays; without SSH there is none.
        let secret = match target.get_mut("ssh").and_then(|s| s.as_object_mut()) {
            Some(s) => s.remove("secret").and_then(|s| s.as_str().map(str::to_string)),
            None => Some(String::new()),
        };
        if let Some(url) = target.get("url").and_then(|u| u.as_str()) {
            let low = url.to_lowercase();
            if ["password=", "pwd="].iter().any(|p| low.contains(p)) {
                return Err(
                    "take the password out of the address: its own field keeps it in the keychain".into()
                );
            }
        }
        // Refused now rather than when it is used.
        serde_json::from_value::<crate::driver::Target>(c.target.clone()).map_err(|e| e.to_string())?;
        if c.id.is_empty() {
            let r = lock(&self.db).client().rows("SELECT gen_random_uuid()::text", &[]).map_err(why)?;
            c.id = r[0][0].to_string();
        }
        lock(&self.db)
            .client()
            .execute(
                "INSERT INTO connections (id, name, favourite, target) VALUES ($1, $2, $3, $4) \
                 ON CONFLICT (id) DO UPDATE SET name = excluded.name, favourite = excluded.favourite, \
                 target = excluded.target",
                &[
                    Value::Text(c.id.clone()),
                    Value::Text(c.name.trim().into()),
                    Value::Bool(c.favourite),
                    Value::Text(c.target.to_string()),
                ],
            )
            .map_err(why)?;
        let kept = match password {
            None => Ok(()),
            Some("") => self.vault.remove(&c.id),
            Some(p) => self.vault.set(&c.id, p),
        };
        let place = format!("{}/ssh", c.id);
        let also = match secret.as_deref() {
            None => Ok(()),
            Some("") => self.vault.remove(&place),
            Some(s) => self.vault.set(&place, s),
        };
        Ok((c.id, kept.and(also).err()))
    }

    pub fn favourite(&self, id: &str, yes: bool) -> Result<(), String> {
        lock(&self.db)
            .client()
            .execute(
                "UPDATE connections SET favourite = $2 WHERE id = $1",
                &[Value::Text(id.into()), Value::Bool(yes)],
            )
            .map(|_| ())
            .map_err(why)
    }

    pub fn remove(&self, id: &str) -> Result<(), String> {
        lock(&self.db)
            .client()
            .execute("DELETE FROM connections WHERE id = $1", &[Value::Text(id.into())])
            .map_err(why)?;
        // Its queries stay, for any connection.
        lock(&self.db)
            .client()
            .execute("UPDATE queries SET connection = '' WHERE connection = $1", &[Value::Text(id.into())])
            .map_err(why)?;
        self.vault.remove(&format!("{id}/ssh"))?;
        self.vault.remove(id)
    }

    /// A secret of the app's own, in the keychain under `name`.
    pub fn secret(&self, name: &str) -> Result<Option<String>, String> {
        self.vault.get(&format!("app/{name}"))
    }

    /// Keeps it; an empty one is forgotten.
    pub fn set_secret(&self, name: &str, secret: &str) -> Result<(), String> {
        let place = format!("app/{name}");
        if secret.is_empty() { self.vault.remove(&place) } else { self.vault.set(&place, secret) }
    }

    /// What to connect to for a saved connection, its password with it.
    pub fn target(&self, id: &str) -> Result<crate::driver::Target, Failure> {
        let all = self.connections().map_err(Failure::lost)?;
        let c = all
            .into_iter()
            .find(|c| c.id == id)
            .ok_or_else(|| Failure::lost("this connection is not saved any more"))?;
        let mut t = c.target;
        self.complete(id, &mut t)?;
        let _ = lock(&self.db)
            .client()
            .execute("UPDATE connections SET last_used = now() WHERE id = $1", &[Value::Text(id.into())]);
        serde_json::from_value(t).map_err(|e| Failure::lost(e.to_string()))
    }

    /// Gives `t` the secrets kept for the connection, but for those it has.
    pub fn complete(&self, id: &str, t: &mut serde_json::Value) -> Result<(), Failure> {
        let kept = |place: &str| {
            let r = self.vault.get(place);
            r.map_err(|e| Failure::lost(format!("the keychain did not give the password: {e}")))
        };
        if let Some(ssh) = t.get_mut("ssh").and_then(|s| s.as_object_mut())
            && !ssh.contains_key("secret")
            && let Some(s) = kept(&format!("{id}/ssh"))?
        {
            ssh.insert("secret".into(), s.into());
        }
        if let Some(t) = t.as_object_mut()
            && !t.contains_key("password")
            && let Some(p) = kept(id)?
        {
            t.insert("password".into(), p.into());
        }
        Ok(())
    }

    /// The queries kept, by name.
    pub fn queries(&self) -> Result<Vec<Query>, String> {
        let rows = lock(&self.db)
            .client()
            .rows("SELECT id, name, tags, connection, sql, params FROM queries ORDER BY lower(name), id", &[])
            .map_err(why)?;
        Ok(rows
            .into_iter()
            .map(|r| Query {
                id: r[0].to_string(),
                name: r[1].to_string(),
                tags: serde_json::from_str(&r[2].to_string()).unwrap_or_default(),
                connection: r[3].to_string(),
                sql: r[4].to_string(),
                params: serde_json::from_str(&r[5].to_string()).unwrap_or_default(),
            })
            .collect())
    }

    /// Keeps `q`, new or changed; answers its id.
    pub fn save_query(&self, mut q: Query) -> Result<String, String> {
        if q.name.trim().is_empty() {
            return Err("give the query a name".into());
        }
        if q.sql.trim().is_empty() {
            return Err("there is no SQL to keep".into());
        }
        let mut db = lock(&self.db);
        if q.id.is_empty() {
            let r = db.client().rows("SELECT gen_random_uuid()::text", &[]).map_err(why)?;
            q.id = r[0][0].to_string();
        }
        let json = |v: serde_json::Result<String>| v.map(Value::Text).map_err(|e| e.to_string());
        db.client()
            .execute(
                "INSERT INTO queries (id, name, tags, connection, sql, params) VALUES ($1, $2, $3, $4, $5, $6) \
                 ON CONFLICT (id) DO UPDATE SET name = excluded.name, tags = excluded.tags, \
                 connection = excluded.connection, sql = excluded.sql, params = excluded.params",
                &[
                    Value::Text(q.id.clone()),
                    Value::Text(q.name.trim().into()),
                    json(serde_json::to_string(&q.tags))?,
                    Value::Text(q.connection),
                    Value::Text(q.sql),
                    json(serde_json::to_string(&q.params))?,
                ],
            )
            .map_err(why)?;
        Ok(q.id)
    }

    pub fn remove_query(&self, id: &str) -> Result<(), String> {
        lock(&self.db)
            .client()
            .execute("DELETE FROM queries WHERE id = $1", &[Value::Text(id.into())])
            .map(|_| ())
            .map_err(why)
    }

    /// What is noted of a database: see [`crate::known::place`].
    /// What was noted of a table or a column goes with its new name: first of
    /// all that it is about people.
    pub fn rename_notes(
        &self,
        place: &str,
        schema: &str,
        table: &str,
        column: &str,
        to: &str,
    ) -> Result<(), String> {
        let text = |s: &str| Value::Text(s.into());
        let (sql, mut with) = if column.is_empty() {
            (
                "UPDATE notes SET table_name = $4 WHERE place = $1 AND schema_name = $2 AND table_name = $3",
                vec![],
            )
        } else {
            (
                "UPDATE notes SET column_name = $4 WHERE place = $1 AND schema_name = $2 AND table_name = $3 \
                 AND column_name = $5",
                vec![text(column)],
            )
        };
        let mut all = vec![text(place), text(schema), text(table), text(to)];
        all.append(&mut with);
        lock(&self.db).client().execute(sql, &all).map(|_| ()).map_err(why)
    }

    pub fn notes(&self, place: &str) -> Result<Vec<Note>, String> {
        let rows = lock(&self.db)
            .client()
            .rows(
                "SELECT schema_name, table_name, column_name, note, private FROM notes WHERE place = $1 \
                 ORDER BY schema_name, table_name, column_name",
                &[Value::Text(place.into())],
            )
            .map_err(why)?;
        Ok(rows
            .into_iter()
            .map(|r| Note {
                schema: r[0].to_string(),
                table: r[1].to_string(),
                column: r[2].to_string(),
                text: r[3].to_string(),
                private: if let Value::Bool(b) = r[4] { Some(b) } else { None },
            })
            .collect())
    }

    /// Notes it, instead of what was; one that says nothing is taken away.
    pub fn note(&self, place: &str, n: &Note) -> Result<(), String> {
        let text = |s: &str| Value::Text(s.into());
        let key = [text(place), text(&n.schema), text(&n.table), text(&n.column)];
        let mut db = lock(&self.db);
        db.client()
            .execute(
                "DELETE FROM notes WHERE place = $1 AND schema_name = $2 AND table_name = $3 AND column_name = $4",
                &key,
            )
            .map_err(why)?;
        if n.text.trim().is_empty() && n.private.is_none() {
            return Ok(());
        }
        let [a, b, c, d] = key;
        let private = n.private.map_or(Value::Null, Value::Bool);
        db.client()
            .execute(
                "INSERT INTO notes VALUES ($1, $2, $3, $4, $5, $6)",
                &[a, b, c, d, text(n.text.trim()), private],
            )
            .map(|_| ())
            .map_err(why)
    }

    /// The statements that ended well, the latest first.
    pub fn ran(&self) -> Result<Vec<String>, String> {
        let rows = lock(&self.db)
            .client()
            .rows(
                "SELECT sql FROM log WHERE outcome = 'done' AND sql <> '' ORDER BY seq DESC LIMIT 2000",
                &[],
            )
            .map_err(why)?;
        Ok(rows.into_iter().map(|r| r[0].to_string()).collect())
    }

    /// Writes an entry; secrets in its statement are left out.
    pub fn log(&self, e: &Entry) -> Result<(), String> {
        let mut db = lock(&self.db);
        let text = |s: &str| Value::Text(s.into());
        db.client()
            .execute(
                "INSERT INTO log SELECT coalesce(max(seq), 0) + 1, now(), $1, $2, $3, $4, $5, $6 FROM log",
                &[
                    text(&e.connection),
                    text(&e.outcome),
                    text(&crate::sql::redacted(&e.sql)),
                    text(&e.message),
                    Value::Int(e.rows),
                    Value::Int(e.ms),
                ],
            )
            .map_err(why)?;
        db.client()
            .execute("DELETE FROM log WHERE seq <= (SELECT max(seq) FROM log) - $1", &[Value::Int(LOG)])
            .map(|_| ())
            .map_err(why)
    }

    /// The newest entries first; `search` in their statement, connection
    /// or message, whatever its case.
    pub fn entries(&self, search: &str, most: i64) -> Result<Vec<Entry>, String> {
        let rows = lock(&self.db)
            .client()
            .rows(
                "SELECT at::text, connection, outcome, sql, message, row_count, ms FROM log \
                 WHERE $1 = '' OR strpos(lower(sql || ' ' || connection || ' ' || message), $1) > 0 \
                 ORDER BY seq DESC LIMIT $2",
                &[Value::Text(search.to_lowercase()), Value::Int(most)],
            )
            .map_err(why)?;
        let number = |v: &Value| if let Value::Int(n) = v { *n } else { 0 };
        Ok(rows
            .into_iter()
            .map(|r| Entry {
                at: r[0].to_string(),
                connection: r[1].to_string(),
                outcome: r[2].to_string(),
                sql: r[3].to_string(),
                message: r[4].to_string(),
                rows: number(&r[5]),
                ms: number(&r[6]),
            })
            .collect())
    }

    /// A setting's value, as the UI wrote it.
    pub fn setting(&self, name: &str) -> Result<Option<serde_json::Value>, String> {
        let rows = lock(&self.db)
            .client()
            .rows("SELECT value FROM settings WHERE name = $1", &[Value::Text(name.into())])
            .map_err(why)?;
        Ok(rows.first().and_then(|r| serde_json::from_str(&r[0].to_string()).ok()))
    }

    pub fn set_setting(&self, name: &str, value: &serde_json::Value) -> Result<(), String> {
        lock(&self.db)
            .client()
            .execute(
                "INSERT INTO settings (name, value) VALUES ($1, $2) \
                 ON CONFLICT (name) DO UPDATE SET value = excluded.value",
                &[Value::Text(name.into()), Value::Text(value.to_string())],
            )
            .map(|_| ())
            .map_err(why)
    }

    pub fn clear_log(&self) -> Result<(), String> {
        lock(&self.db).client().execute("DELETE FROM log", &[]).map(|_| ()).map_err(why)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn connections_and_log_survive_a_restart() {
        let dir = std::env::temp_dir().join(format!("wb-home-{}", std::process::id()));
        let new = |name: &str, favourite| Saved {
            name: name.into(),
            favourite,
            target: json!({"driver": "nucleus", "host": "h", "port": 1, "user": "u", "password": "no"}),
            ..Saved::default()
        };
        let h = Home::open(&dir, Box::new(Forgetful::default())).unwrap();
        let (a, warning) = h.save(new("árvíz", false), Some("secret")).unwrap();
        assert!(warning.is_none());
        let (b, _) = h.save(new("zebra", true), None).unwrap();
        let all = h.connections().unwrap();
        assert_eq!(all.iter().map(|c| &*c.name).collect::<Vec<_>>(), ["zebra", "árvíz"]);
        assert!(!serde_json::to_string(&all).unwrap().contains("no\""), "no password is stored");
        assert!(
            matches!(h.target(&a).unwrap(), crate::driver::Target::Nucleus { password: Some(p), .. } if p == "secret")
        );
        assert!(h.save(new(" ", false), None).is_err());
        let mut url = new("url", false);
        url.target = json!({"driver": "jdbc", "id": "x", "url": "jdbc:x://h/d?user=a&Password=b"});
        assert!(h.save(url, None).unwrap_err().contains("password out"));
        let mut far = new("far", false);
        far.target["ssh"] = json!({"host": "s", "user": "u", "secret": "hidden"});
        let (id, _) = h.save(far.clone(), None).unwrap();
        far.id.clone_from(&id);
        far.target["ssh"]["secret"] = serde_json::Value::Null;
        h.save(far, None).unwrap();
        assert!(!serde_json::to_string(&h.connections().unwrap()).unwrap().contains("hidden"));
        assert!(matches!(h.target(&id).unwrap(),
            crate::driver::Target::Nucleus { ssh: Some(s), .. } if s.secret.as_deref() == Some("hidden")));
        h.remove(&id).unwrap();
        h.favourite(&a, true).unwrap();
        for i in 0..3 {
            let sql = format!("SELECT {i}");
            h.log(&Entry {
                connection: "árvíz".into(),
                outcome: "done".into(),
                sql,
                ms: i,
                ..Entry::default()
            })
            .unwrap();
        }
        let q = Query {
            name: " Rendelések ".into(),
            tags: vec!["napi".into()],
            connection: b.clone(),
            sql: "SELECT :id".into(),
            params: vec![crate::params::Param { name: "id".into(), ..Default::default() }],
            ..Query::default()
        };
        assert!(h.save_query(Query { name: " ".into(), ..q.clone() }).is_err());
        let id = h.save_query(q.clone()).unwrap();
        h.save_query(Query { id: id.clone(), sql: "SELECT 2, :id".into(), ..q.clone() }).unwrap();
        let other = h.save_query(q.clone()).unwrap();
        h.remove_query(&other).unwrap();
        assert_eq!(h.queries().unwrap()[0].connection, b);
        h.remove(&b).unwrap();
        assert_eq!(h.queries().unwrap()[0].connection, "");
        assert_eq!(h.ran().unwrap(), ["SELECT 2", "SELECT 1", "SELECT 0"]);
        h.log(&Entry { sql: "ALTER ROLE r PASSWORD 'x'".into(), ..Entry::default() }).unwrap();
        drop(h);

        let h = Home::open(&dir, Box::new(Forgetful::default())).unwrap();
        let all = h.connections().unwrap();
        assert_eq!((all.len(), &*all[0].name, all[0].favourite), (1, "árvíz", true));
        assert!(all[0].last_used.is_some());
        let kept = h.queries().unwrap();
        assert_eq!((kept.len(), &*kept[0].name, &*kept[0].sql), (1, "Rendelések", "SELECT 2, :id"));
        assert_eq!((&kept[0].id, &kept[0].params, &kept[0].tags), (&id, &q.params, &q.tags));
        let log = h.entries("", 10).unwrap();
        assert_eq!(log.len(), 4);
        assert_eq!(log[0].sql, "ALTER ROLE r PASSWORD '***'");
        assert_eq!(h.entries("select 1", 10).unwrap().len(), 1);
        assert_eq!(h.entries("ÁRVÍZ", 10).unwrap().len(), 3);
        h.clear_log().unwrap();
        assert!(h.entries("", 10).unwrap().is_empty());
        drop(h);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// The system's own keychain: run by hand (`-- --ignored`), as a
    /// machine for tests may have none, or ask.
    #[test]
    #[ignore = "uses this computer's keychain"]
    fn the_systems_keychain() {
        let key = format!("test-{}", std::process::id());
        assert_eq!(Keychain.get(&key).unwrap(), None);
        Keychain.set(&key, "titok é").unwrap();
        assert_eq!(Keychain.get(&key).unwrap().as_deref(), Some("titok é"));
        Keychain.remove(&key).unwrap();
        assert_eq!(Keychain.get(&key).unwrap(), None);
        Keychain.remove(&key).unwrap();
    }
}
