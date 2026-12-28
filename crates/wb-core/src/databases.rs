// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! A server's databases: which there are, whose, who may enter them; made,
//! changed and dropped. Where a database is what others call a schema (MySQL)
//! there is no owner and nobody to let in here: that is a role's grants.

use serde::{Deserialize, Serialize};

use crate::admin::Step;
use crate::design::{Kind, texts};
use crate::driver::{Failure, Session};

/// What can be told and done; a form shows no more than this.
#[derive(Clone, Copy, Debug, Serialize)]
pub struct Abilities {
    pub owner: bool,
    /// How many may be connected at once.
    pub limit: bool,
    pub rename: bool,
    /// Who may enter is said by database.
    pub enter: bool,
    /// Everybody may enter a new one unless it is said otherwise.
    pub open: bool,
    /// It is another connection; else another schema of the same one.
    pub apart: bool,
    /// Those connected can be sent away when it is dropped.
    pub force: bool,
    /// Who may make temporary tables is said by database.
    pub temporary: bool,
    /// One that may not be entered is not told of.
    pub hidden: bool,
}

pub fn abilities(kind: Kind) -> Option<Abilities> {
    match kind {
        // Since 0.5.0; see [`crate::admin::Admin::several`].
        Kind::Nucleus => Some(Abilities {
            owner: true,
            limit: true,
            rename: true,
            enter: true,
            open: false,
            apart: true,
            force: true,
            temporary: false,
            hidden: true,
        }),
        Kind::Postgres => Some(Abilities {
            owner: true,
            limit: true,
            rename: true,
            enter: true,
            open: true,
            apart: true,
            force: true,
            temporary: true,
            hidden: false,
        }),
        Kind::Mysql | Kind::Mariadb => Some(Abilities {
            owner: false,
            limit: false,
            rename: false,
            enter: false,
            open: false,
            apart: false,
            force: false,
            temporary: false,
            hidden: false,
        }),
        _ => None,
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Database {
    pub name: String,
    pub owner: String,
    /// The one this session is in.
    pub current: bool,
    /// This session's user may enter it.
    pub enter: bool,
    /// None: it may not be asked.
    pub bytes: Option<u64>,
    pub connections: Option<u32>,
    /// None: as many as the server takes.
    pub limit: Option<u32>,
    /// The server's own: neither renamed, given away nor dropped.
    pub main: bool,
}

fn question(kind: Kind) -> Option<&'static str> {
    Some(match kind {
        // Its main one is nobody's.
        Kind::Nucleus => {
            "SELECT name, coalesce(owner, ''), CASE WHEN current THEN 'y' ELSE '' END, 'y', '', '', \
               coalesce(CAST(connection_limit AS text), ''), CASE WHEN owner IS NULL THEN 'y' ELSE '' END \
             FROM nc_catalog.databases ORDER BY 1"
        }
        // The size of one that may not be entered is an error.
        Kind::Postgres => {
            "SELECT d.datname::text, pg_get_userbyid(d.datdba)::text, \
               CASE WHEN d.datname = current_database() THEN 'y' ELSE '' END, \
               CASE WHEN d.datallowconn AND has_database_privilege(d.oid, 'CONNECT') THEN 'y' ELSE '' END, \
               CASE WHEN has_database_privilege(d.oid, 'CONNECT') THEN pg_database_size(d.oid)::text ELSE '' END, \
               (SELECT count(*) FROM pg_stat_activity a WHERE a.datid = d.oid)::text, \
               CASE WHEN d.datconnlimit < 0 THEN '' ELSE d.datconnlimit::text END \
             FROM pg_database d WHERE NOT d.datistemplate ORDER BY 1"
        }
        Kind::Mysql | Kind::Mariadb => {
            "SELECT s.SCHEMA_NAME, '', IF(s.SCHEMA_NAME = DATABASE(), 'y', ''), 'y', \
               COALESCE((SELECT CAST(SUM(t.DATA_LENGTH + t.INDEX_LENGTH) AS CHAR) FROM information_schema.TABLES t \
                         WHERE t.TABLE_SCHEMA = s.SCHEMA_NAME), '0'), '', '' \
             FROM information_schema.SCHEMATA s \
             WHERE s.SCHEMA_NAME NOT IN ('mysql', 'information_schema', 'performance_schema', 'sys') ORDER BY 1"
        }
        _ => return None,
    })
}

pub fn list(s: &mut dyn Session, kind: Kind) -> Result<Vec<Database>, Failure> {
    let sql = question(kind).ok_or_else(|| Failure::new("this server's databases cannot be listed"))?;
    Ok(texts(s, sql)?
        .into_iter()
        .map(|r| Database {
            name: r[0].clone(),
            owner: r[1].clone(),
            current: r[2] == "y",
            enter: r[3] == "y",
            // MySQL counts in decimals.
            bytes: r[4].split('.').next().and_then(|n| n.parse().ok()),
            connections: r[5].parse().ok(),
            limit: r[6].parse().ok(),
            main: r.get(7).is_some_and(|m| m == "y"),
        })
        .collect())
}

/// Who may do what in one of them.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Entry {
    /// Empty: everybody.
    pub role: String,
    pub connect: bool,
    /// Make schemas in it.
    pub create: bool,
    pub temporary: bool,
}

/// Its owner and the server's administrators may without being told here.
pub fn entries(s: &mut dyn Session, kind: Kind, database: &str) -> Result<Vec<Entry>, Failure> {
    if !matches!(kind, Kind::Postgres | Kind::Nucleus) {
        return Ok(Vec::new());
    }
    let mut literal = String::new();
    crate::script::text(&mut literal, kind, database);
    // The rights on the databases are kept in the main one.
    let sql = if kind == Kind::Nucleus {
        format!(
            "SELECT CASE WHEN g.grantee = 'public' THEN '' ELSE g.grantee END, g.privilege \
             FROM nucleus.nc_catalog.grants g WHERE g.kind = 'database' AND g.object = {literal} \
               AND g.grantee NOT IN (SELECT d.owner FROM nc_catalog.databases d \
                                     WHERE d.name = {literal} AND d.owner IS NOT NULL) ORDER BY 1"
        )
    } else {
        format!(
            "SELECT CASE WHEN x.grantee = 0 THEN '' ELSE pg_get_userbyid(x.grantee)::text END, x.privilege_type \
         FROM pg_database d CROSS JOIN LATERAL aclexplode(coalesce(d.datacl, acldefault('d', d.datdba))) x \
         WHERE d.datname = {literal} AND x.grantee <> d.datdba ORDER BY 1"
        )
    };
    let mut out: Vec<Entry> = Vec::new();
    for r in texts(s, &sql)? {
        if out.last().is_none_or(|e| e.role != r[0]) {
            out.push(Entry { role: r[0].clone(), ..Entry::default() });
        }
        let e = out.last_mut().expect("just made");
        match &*r[1] {
            "CONNECT" => e.connect = true,
            "CREATE" => e.create = true,
            _ => e.temporary = true,
        }
    }
    Ok(out)
}

#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "what", rename_all = "lowercase")]
pub enum Change {
    Make {
        name: String,
        #[serde(default)]
        owner: String,
        #[serde(default)]
        limit: Option<u32>,
        /// Who may enter, where that is said; none: everybody.
        #[serde(default)]
        only: Option<Vec<String>>,
    },
    Alter {
        name: String,
        /// Those that stay are not said.
        #[serde(default)]
        rename: Option<String>,
        #[serde(default)]
        owner: Option<String>,
        /// Within: none is without a limit.
        #[serde(default)]
        limit: Option<Limit>,
    },
    /// What a role may in it, or everybody (an empty name).
    Enter {
        name: String,
        role: String,
        #[serde(default)]
        give: Vec<Right>,
        #[serde(default)]
        take: Vec<Right>,
    },
    Drop {
        name: String,
        #[serde(default)]
        force: bool,
    },
}

#[derive(Clone, Copy, Debug, Deserialize)]
pub struct Limit {
    pub most: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Right {
    Connect,
    Create,
    Temporary,
}

impl Right {
    fn word(self) -> &'static str {
        match self {
            Self::Connect => "CONNECT",
            Self::Create => "CREATE",
            Self::Temporary => "TEMPORARY",
        }
    }
}

/// One after the other, each by itself: a database is not made in a
/// transaction.
pub fn statements(kind: Kind, change: &Change) -> Result<Vec<Step>, String> {
    let can = abilities(kind).ok_or("this server's databases cannot be changed here")?;
    let syntax = kind.syntax();
    let q = |n: &str| syntax.quoted(n);
    let named = |n: &str| match n.trim() {
        "" => Err("it needs a name".to_string()),
        n => Ok(q(n)),
    };
    let most = |n: Option<u32>| n.map_or("-1".to_string(), |n| n.to_string());
    let who = |r: &str| if r.is_empty() { "PUBLIC".to_string() } else { q(r) };
    let mut out: Vec<String> = Vec::new();
    match change {
        Change::Make { name, owner, limit, only } => {
            let n = named(name)?;
            let mut sql = format!("CREATE DATABASE {n}");
            if can.owner && !owner.is_empty() {
                sql += &format!(" OWNER {}", q(owner));
            }
            if can.limit && limit.is_some() {
                sql += &format!(" CONNECTION LIMIT {}", most(*limit));
            }
            out.push(sql);
            let rights = if can.temporary { "CONNECT, TEMPORARY" } else { "CONNECT" };
            match only.as_ref().filter(|_| can.enter) {
                Some(only) => {
                    // Closed by itself too, unless its administrator set that otherwise.
                    out.push(format!("REVOKE {rights} ON DATABASE {n} FROM PUBLIC"));
                    for r in only.iter().filter(|r| *r != owner) {
                        out.push(format!("GRANT {rights} ON DATABASE {n} TO {}", who(r)));
                    }
                }
                None if can.enter && !can.open => {
                    out.push(format!("GRANT CONNECT ON DATABASE {n} TO PUBLIC"))
                }
                None => {}
            }
        }
        Change::Alter { name, rename, owner, limit } => {
            let n = named(name)?;
            if let Some(o) = owner {
                if !can.owner {
                    return Err("a database has no owner here".into());
                }
                out.push(format!("ALTER DATABASE {n} OWNER TO {}", named(o)?));
            }
            if let Some(l) = limit {
                if !can.limit {
                    return Err("a database has no limit of its own here".into());
                }
                out.push(format!("ALTER DATABASE {n} CONNECTION LIMIT {}", most(l.most)));
            }
            // Last: the others are said by its old name.
            if let Some(to) = rename.as_ref().filter(|to| *to != name) {
                if !can.rename {
                    return Err("a database cannot be renamed here".into());
                }
                out.push(format!("ALTER DATABASE {n} RENAME TO {}", named(to)?));
            }
        }
        Change::Enter { name, role, give, take } => {
            if !can.enter {
                return Err("who may enter is not said by database here".into());
            }
            let n = named(name)?;
            let words = |r: &[Right]| r.iter().map(|r| r.word()).collect::<Vec<_>>().join(", ");
            if !take.is_empty() {
                out.push(format!("REVOKE {} ON DATABASE {n} FROM {}", words(take), who(role)));
            }
            if !give.is_empty() {
                out.push(format!("GRANT {} ON DATABASE {n} TO {}", words(give), who(role)));
            }
        }
        Change::Drop { name, force } => {
            let n = named(name)?;
            out.push(format!("DROP DATABASE {n}{}", if *force && can.force { " WITH (FORCE)" } else { "" }));
        }
    }
    Ok(out.into_iter().map(|sql| Step { shown: sql.clone(), sql }).collect())
}

/// Where another database of the same server is: the URL with its name in
/// place of this one's.
pub fn beside(url: &str, database: &str) -> Option<String> {
    let start = url.find("://")? + 3;
    let end = url[start..].find(['?', ';']).map_or(url.len(), |i| start + i);
    let host = url[start..end].find('/').map_or(end, |i| start + i);
    let mut name = String::new();
    for b in database.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            name.push(b as char);
        } else {
            name += &format!("%{b:02X}");
        }
    }
    Some(format!("{}/{name}{}", &url[..host], &url[end..]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn beside_this_one() {
        let to = |u: &str, d: &str| beside(u, d).unwrap();
        assert_eq!(to("jdbc:postgresql://h:5432/a?ssl=true", "b"), "jdbc:postgresql://h:5432/b?ssl=true");
        assert_eq!(to("jdbc:postgresql://h", "b c/d"), "jdbc:postgresql://h/b%20c%2Fd");
        assert_eq!(to("jdbc:postgresql://[::1]:1/a", "ő"), "jdbc:postgresql://[::1]:1/%C5%91");
        assert_eq!(beside("jdbc:sqlite:/a/b", "x"), None);
    }

    #[test]
    fn who_may_enter_a_new_one() {
        let say = |kind, c: &str| -> Vec<String> {
            let c = serde_json::from_str(c).unwrap();
            statements(kind, &c).unwrap().into_iter().map(|s| s.sql).collect()
        };
        let made = r#"{"what":"make","name":"Shop 2","owner":"anna","limit":5,"only":["anna","bob"]}"#;
        assert_eq!(
            say(Kind::Postgres, made),
            [
                r#"CREATE DATABASE "Shop 2" OWNER "anna" CONNECTION LIMIT 5"#,
                r#"REVOKE CONNECT, TEMPORARY ON DATABASE "Shop 2" FROM PUBLIC"#,
                r#"GRANT CONNECT, TEMPORARY ON DATABASE "Shop 2" TO "bob""#,
            ]
        );
        assert_eq!(say(Kind::Mysql, made), ["CREATE DATABASE `Shop 2`"]);
        assert_eq!(
            say(Kind::Nucleus, made)[1..],
            [
                r#"REVOKE CONNECT ON DATABASE "Shop 2" FROM PUBLIC"#,
                r#"GRANT CONNECT ON DATABASE "Shop 2" TO "bob""#,
            ]
        );
        assert_eq!(
            say(Kind::Nucleus, r#"{"what":"make","name":"a"}"#),
            [r#"CREATE DATABASE "a""#, r#"GRANT CONNECT ON DATABASE "a" TO PUBLIC"#]
        );
        assert_eq!(
            say(Kind::Postgres, r#"{"what":"enter","name":"a","role":"","take":["connect"]}"#),
            [r#"REVOKE CONNECT ON DATABASE "a" FROM PUBLIC"#]
        );
    }
}
