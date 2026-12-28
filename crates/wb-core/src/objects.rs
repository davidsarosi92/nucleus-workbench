// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! What a schema has beside its tables: views, functions, procedures,
//! triggers. Each is told as the script that makes it again, to be changed
//! in the editor and run.

use serde::{Deserialize, Serialize};

use crate::design::{Kind, texts};
use crate::driver::{Failure, Session};
use crate::sql::{self, Syntax, tokens_in};

/// A kind of object a database has.
#[derive(Clone, Copy, Debug, Serialize)]
pub struct Sort {
    /// As SQL calls it: `MATERIALIZED VIEW`.
    pub word: &'static str,
    pub label: &'static str,
    /// To begin a new one with.
    pub template: &'static str,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct Object {
    pub word: String,
    pub name: String,
    /// The table a trigger belongs to.
    #[serde(default)]
    pub table: String,
    /// As `DROP` wants it.
    pub path: String,
    /// How the catalog finds it.
    pub id: String,
    /// It does not work as it is now.
    #[serde(default)]
    pub broken: bool,
}

const fn sort(word: &'static str, label: &'static str, template: &'static str) -> Sort {
    Sort { word, label, template }
}

const VIEW: Sort = sort("VIEW", "Views", "CREATE VIEW new_view AS\nSELECT …\nFROM …;\n");
const MATERIALIZED: Sort = sort(
    "MATERIALIZED VIEW",
    "Materialized views",
    "CREATE MATERIALIZED VIEW new_view AS\nSELECT …\nFROM …;\n",
);

pub fn sorts(kind: Kind) -> &'static [Sort] {
    match kind {
        Kind::Nucleus => {
            const {
                &[
                    VIEW,
                    MATERIALIZED,
                    sort("SEQUENCE", "Sequences", "CREATE SEQUENCE new_sequence;\n"),
                    sort("TYPE", "Types", "CREATE TYPE new_type AS ENUM ('one', 'two');\n"),
                    // From 0.5.0.
                    sort(
                        "FUNCTION",
                        "Functions",
                        "CREATE FUNCTION new_function(a integer) RETURNS integer\nLANGUAGE sql\nAS $$\n  SELECT a * 2\n$$;\n",
                    ),
                    sort(
                        "PROCEDURE",
                        "Procedures",
                        "CREATE PROCEDURE new_procedure(a integer)\nLANGUAGE plpgsql\nAS $$\nBEGIN\n  …\nEND\n$$;\n",
                    ),
                    sort(
                        "TRIGGER",
                        "Triggers",
                        "-- The function it calls returns trigger.\nCREATE TRIGGER new_trigger\nBEFORE INSERT OR UPDATE ON …\nFOR EACH ROW EXECUTE FUNCTION …();\n",
                    ),
                    sort(
                        "EVENT TRIGGER",
                        "Event triggers",
                        "-- The function it calls returns event_trigger.\nCREATE EVENT TRIGGER new_event_trigger\nON ddl_command_end\nEXECUTE FUNCTION …();\n",
                    ),
                ]
            }
        }
        Kind::Postgres => {
            const {
                &[
                    VIEW,
                    MATERIALIZED,
                    sort(
                        "FUNCTION",
                        "Functions",
                        "CREATE FUNCTION new_function(a integer) RETURNS integer\nLANGUAGE sql\nAS $$\n  SELECT a * 2\n$$;\n",
                    ),
                    sort(
                        "PROCEDURE",
                        "Procedures",
                        "CREATE PROCEDURE new_procedure(a integer)\nLANGUAGE plpgsql\nAS $$\nBEGIN\n  …\nEND\n$$;\n",
                    ),
                    sort(
                        "TRIGGER",
                        "Triggers",
                        "-- The function it calls returns trigger.\nCREATE TRIGGER new_trigger\nBEFORE INSERT OR UPDATE ON …\nFOR EACH ROW EXECUTE FUNCTION …();\n",
                    ),
                    sort(
                        "EVENT TRIGGER",
                        "Event triggers",
                        "-- The function it calls returns event_trigger.\nCREATE EVENT TRIGGER new_event_trigger\nON ddl_command_end\nEXECUTE FUNCTION …();\n",
                    ),
                ]
            }
        }
        Kind::Mysql | Kind::Mariadb => {
            const {
                &[
                    VIEW,
                    sort(
                        "FUNCTION",
                        "Functions",
                        "CREATE FUNCTION new_function(a int) RETURNS int\nDETERMINISTIC\nBEGIN\n  RETURN a * 2;\nEND\n/\n",
                    ),
                    sort(
                        "PROCEDURE",
                        "Procedures",
                        "CREATE PROCEDURE new_procedure(IN a int)\nBEGIN\n  …;\nEND\n/\n",
                    ),
                    sort(
                        "TRIGGER",
                        "Triggers",
                        "CREATE TRIGGER new_trigger\nBEFORE INSERT ON …\nFOR EACH ROW\nBEGIN\n  SET NEW.… = …;\nEND\n/\n",
                    ),
                    sort(
                        "EVENT",
                        "Events",
                        "CREATE EVENT new_event\nON SCHEDULE EVERY 1 DAY\nDO\nBEGIN\n  …;\nEND\n/\n",
                    ),
                ]
            }
        }
        Kind::Sqlserver => {
            const {
                &[
                    VIEW,
                    sort(
                        "FUNCTION",
                        "Functions",
                        "CREATE FUNCTION new_function(@a int) RETURNS int\nAS\nBEGIN\n  RETURN @a * 2;\nEND\nGO\n",
                    ),
                    sort(
                        "PROCEDURE",
                        "Procedures",
                        "CREATE PROCEDURE new_procedure @a int\nAS\nBEGIN\n  SET NOCOUNT ON;\n  …;\nEND\nGO\n",
                    ),
                    sort(
                        "TRIGGER",
                        "Triggers",
                        "CREATE TRIGGER new_trigger ON …\nAFTER INSERT, UPDATE\nAS\nBEGIN\n  SET NOCOUNT ON;\n  …;\nEND\nGO\n",
                    ),
                ]
            }
        }
        Kind::Oracle => {
            const {
                &[
                    VIEW,
                    MATERIALIZED,
                    sort(
                        "FUNCTION",
                        "Functions",
                        "CREATE FUNCTION new_function(a NUMBER) RETURN NUMBER IS\nBEGIN\n  RETURN a * 2;\nEND;\n/\n",
                    ),
                    sort(
                        "PROCEDURE",
                        "Procedures",
                        "CREATE PROCEDURE new_procedure(a NUMBER) IS\nBEGIN\n  …;\nEND;\n/\n",
                    ),
                    sort(
                        "PACKAGE",
                        "Packages",
                        "CREATE PACKAGE new_package IS\n  PROCEDURE one(a NUMBER);\nEND;\n/\n",
                    ),
                    sort(
                        "PACKAGE BODY",
                        "Package bodies",
                        "CREATE PACKAGE BODY new_package IS\n  PROCEDURE one(a NUMBER) IS\n  BEGIN\n    …;\n  END;\nEND;\n/\n",
                    ),
                    sort(
                        "TRIGGER",
                        "Triggers",
                        "CREATE TRIGGER new_trigger\nBEFORE INSERT ON …\nFOR EACH ROW\nBEGIN\n  :NEW.… := …;\nEND;\n/\n",
                    ),
                ]
            }
        }
    }
}

/// Word, name, table, path, id, broken.
fn question(kind: Kind, several: bool, programs: bool) -> &'static str {
    match kind {
        Kind::Nucleus if programs => {
            "SELECT upper(kind), name, '', '', name, '' FROM nc_catalog.definitions \
             WHERE kind IN ('view', 'materialized view', 'sequence', 'type') AND schema_name = current_schema() \
             UNION ALL SELECT upper(kind), identity, '', identity, identity, '' FROM nc_catalog.routines \
             WHERE schema_name = current_schema() \
             UNION ALL SELECT 'TRIGGER', name, table_name, '', table_name || '.' || name, '' FROM nc_catalog.triggers \
             WHERE schema_name = current_schema() \
             UNION ALL SELECT 'EVENT TRIGGER', name, '', '', name, '' FROM nc_catalog.event_triggers"
        }
        Kind::Nucleus if several => {
            "SELECT upper(kind), name, '', '', name, '' FROM nc_catalog.definitions \
             WHERE kind IN ('view', 'materialized view', 'sequence', 'type') AND schema_name = current_schema()"
        }
        Kind::Nucleus => {
            "SELECT upper(kind), name, '', '', name, '' FROM nc_catalog.definitions \
             WHERE kind IN ('view', 'materialized view', 'sequence', 'type')"
        }
        Kind::Postgres => {
            "SELECT CASE relkind WHEN 'm' THEN 'MATERIALIZED VIEW' ELSE 'VIEW' END, relname::text, '', quote_ident(relname), c.oid::text, '' \
             FROM pg_class c WHERE relkind IN ('v', 'm') AND relnamespace = quote_ident(current_schema())::regnamespace \
               AND NOT EXISTS (SELECT 1 FROM pg_depend d WHERE d.classid = 'pg_class'::regclass AND d.objid = c.oid AND d.deptype = 'e') \
             UNION ALL SELECT CASE prokind WHEN 'p' THEN 'PROCEDURE' ELSE 'FUNCTION' END, \
               proname || '(' || pg_get_function_identity_arguments(p.oid) || ')', '', p.oid::regprocedure::text, p.oid::text, '' \
             FROM pg_proc p WHERE prokind <> 'a' AND pronamespace = quote_ident(current_schema())::regnamespace \
               AND NOT EXISTS (SELECT 1 FROM pg_depend d WHERE d.classid = 'pg_proc'::regclass AND d.objid = p.oid AND d.deptype = 'e') \
             UNION ALL SELECT 'TRIGGER', tgname::text, c.relname::text, quote_ident(tgname) || ' ON ' || quote_ident(c.relname), g.oid::text, '' \
             FROM pg_trigger g JOIN pg_class c ON c.oid = g.tgrelid \
             WHERE NOT g.tgisinternal AND c.relnamespace = quote_ident(current_schema())::regnamespace \
             UNION ALL SELECT 'EVENT TRIGGER', evtname::text, '', quote_ident(evtname), e.oid::text, '' FROM pg_event_trigger e \
             WHERE NOT EXISTS (SELECT 1 FROM pg_depend d WHERE d.classid = 'pg_event_trigger'::regclass AND d.objid = e.oid AND d.deptype = 'e')"
        }
        Kind::Mysql | Kind::Mariadb => {
            "SELECT 'VIEW', TABLE_NAME, '', '', TABLE_NAME, '' FROM information_schema.VIEWS WHERE TABLE_SCHEMA = DATABASE() \
             UNION ALL SELECT ROUTINE_TYPE, ROUTINE_NAME, '', '', ROUTINE_NAME, '' FROM information_schema.ROUTINES \
               WHERE ROUTINE_SCHEMA = DATABASE() AND ROUTINE_TYPE IN ('FUNCTION', 'PROCEDURE') \
             UNION ALL SELECT 'TRIGGER', TRIGGER_NAME, EVENT_OBJECT_TABLE, '', TRIGGER_NAME, '' FROM information_schema.TRIGGERS \
               WHERE TRIGGER_SCHEMA = DATABASE() \
             UNION ALL SELECT 'EVENT', EVENT_NAME, '', '', EVENT_NAME, '' FROM information_schema.EVENTS WHERE EVENT_SCHEMA = DATABASE()"
        }
        Kind::Sqlserver => {
            "SELECT CASE o.type WHEN 'V' THEN 'VIEW' WHEN 'P' THEN 'PROCEDURE' WHEN 'TR' THEN 'TRIGGER' ELSE 'FUNCTION' END, \
               o.name, COALESCE(t.name, ''), QUOTENAME(SCHEMA_NAME(o.schema_id)) + '.' + QUOTENAME(o.name), \
               CAST(o.object_id AS varchar(20)), '' \
             FROM sys.objects o LEFT JOIN sys.objects t ON t.object_id = o.parent_object_id \
             WHERE o.schema_id = SCHEMA_ID() AND o.is_ms_shipped = 0 AND o.type IN ('V', 'P', 'FN', 'IF', 'TF', 'TR')"
        }
        Kind::Oracle => {
            "SELECT o.object_type, o.object_name, COALESCE(t.table_name, ' '), ' ', o.object_name, \
               CASE o.status WHEN 'INVALID' THEN 'y' ELSE ' ' END \
             FROM all_objects o LEFT JOIN all_triggers t ON t.owner = o.owner AND t.trigger_name = o.object_name AND o.object_type = 'TRIGGER' \
             WHERE o.owner = SYS_CONTEXT('USERENV', 'CURRENT_SCHEMA') AND o.generated = 'N' \
               AND o.object_type IN ('VIEW', 'MATERIALIZED VIEW', 'FUNCTION', 'PROCEDURE', 'PACKAGE', 'PACKAGE BODY', 'TRIGGER')"
        }
    }
}

fn kind_of(s: &dyn Session) -> Result<Kind, Failure> {
    s.caps().design.map(|d| d.kind).ok_or_else(|| Failure::new("this database's objects are not known here"))
}

/// Whether it has functions and triggers: a nucleus before 0.5.0 has not.
fn programs(s: &dyn Session) -> bool {
    s.caps().design.is_some_and(|d| d.routines.is_some())
}

/// Those of the schema in use, by kind and name.
pub fn list(s: &mut dyn Session) -> Result<Vec<Object>, Failure> {
    let kind = kind_of(s)?;
    let syntax = s.caps().syntax;
    let several = crate::design::several(s);
    let programs = programs(s);
    let mut all: Vec<Object> =
        crate::design::steady(s, kind, |s| texts(s, question(kind, several, programs)))?
            .into_iter()
            .map(|r| {
                let mut r = r.into_iter();
                let mut next = || r.next().unwrap_or_default();
                let (word, name, table) = (next(), next(), next().trim().to_string());
                let path = Some(next()).filter(|p| !p.trim().is_empty()).unwrap_or_else(|| match &*word {
                    "TRIGGER" if kind == Kind::Nucleus => {
                        format!("{} ON {}", syntax.name(&name), syntax.name(&table))
                    }
                    _ => syntax.name(&name),
                });
                Object { word, name, table, path, id: next(), broken: next() == "y" }
            })
            .collect();
    let at = |o: &Object| sorts(kind).iter().position(|s| s.word == o.word);
    all.retain(|o| at(o).is_some());
    all.sort_by_cached_key(|o| (at(o), o.table.to_lowercase(), o.name.to_lowercase()));
    Ok(all)
}

/// `text` with its first word `CREATE` made to replace what is there.
fn replacing(text: &str, syntax: &Syntax, how: &str) -> String {
    let all = tokens_in(text, syntax);
    let mut words = all.iter().filter(|t| t.kind == sql::Kind::Word);
    match (words.next(), words.next()) {
        (Some(a), Some(b))
            if text[a.span.clone()].eq_ignore_ascii_case("create")
                && !text[b.span.clone()].eq_ignore_ascii_case("or") =>
        {
            format!("{}CREATE {how} {}", &text[..a.span.start], &text[b.span.start..])
        }
        _ => text.into(),
    }
}

/// The end of a program in a script.
fn ended(text: &str, kind: Kind, word: &str) -> String {
    let text = text.trim_end();
    let mark = match kind {
        _ if word.ends_with("VIEW") || matches!(kind, Kind::Nucleus | Kind::Postgres) => {
            return format!("{};\n", text.trim_end_matches(';'));
        }
        Kind::Sqlserver => "GO",
        _ => "/",
    };
    format!("{text}\n{mark}\n")
}

/// The script that makes it as it is, instead of the one there.
pub fn definition(s: &mut dyn Session, o: &Object) -> Result<String, Failure> {
    let kind = kind_of(s)?;
    let syntax = s.caps().syntax;
    let word = sorts(kind)
        .iter()
        .find(|x| x.word == o.word)
        .map(|x| x.word)
        .ok_or_else(|| Failure::new(format!("{}: no such kind of object here", o.word)))?;
    let literal = format!("'{}'", o.id.replace('\'', "''"));
    let number = || o.id.parse::<u64>().map_err(|_| Failure::new("not an object's number"));
    let gone = || Failure::new(format!("{} is not there any more, or its text may not be read", o.name));
    let several = crate::design::several(s);
    let mut one = |sql: &str, column: usize| -> Result<String, Failure> {
        let r = texts(s, sql)?.into_iter().next().and_then(|r| r.into_iter().nth(column));
        r.filter(|t| !t.trim().is_empty()).ok_or_else(gone)
    };
    let again = |text: &str| {
        format!(
            "-- It cannot be replaced: it is dropped, then made again.\nDROP {word} {};\n\n{}",
            o.path,
            ended(text, kind, word)
        )
    };
    Ok(match kind {
        Kind::Nucleus => {
            let from = match word {
                "FUNCTION" | "PROCEDURE" => Some(format!("routines WHERE identity = {literal} AND ")),
                "TRIGGER" => {
                    let [n, t] = [&o.name, &o.table].map(|x| x.replace('\'', "''"));
                    Some(format!("triggers WHERE name = '{n}' AND table_name = '{t}' AND "))
                }
                "EVENT TRIGGER" => {
                    let sql =
                        format!("SELECT definition FROM nc_catalog.event_triggers WHERE name = {literal}");
                    return Ok(again(&one(&sql, 0)?));
                }
                _ => None,
            };
            if let Some(from) = from {
                let sql = format!("SELECT definition FROM nc_catalog.{from}schema_name = current_schema()");
                let text = one(&sql, 0)?;
                // A constraint's trigger cannot be replaced.
                let replaced = replacing(&text, &syntax, "OR REPLACE");
                return Ok(if text.starts_with("CREATE CONSTRAINT") {
                    again(&text)
                } else {
                    ended(&replaced, kind, word)
                });
            }
            let of = if several { " AND schema_name = current_schema()" } else { "" };
            let sql = format!(
                "SELECT definition FROM nc_catalog.definitions WHERE kind = '{}' AND name = {literal}{of}",
                word.to_lowercase()
            );
            let text = one(&sql, 0)?;
            if word == "VIEW" {
                ended(&replacing(&text, &syntax, "OR REPLACE"), kind, word)
            } else {
                again(&text)
            }
        }
        Kind::Postgres => {
            let id = number()?;
            match word {
                "VIEW" => {
                    let sql = format!(
                        "SELECT coalesce(' WITH (' || array_to_string(reloptions, ', ') || ')', '') || E' AS\\n' || \
                         pg_get_viewdef(oid, true) FROM pg_class WHERE oid = {id}"
                    );
                    ended(&format!("CREATE OR REPLACE VIEW {}{}", o.path, one(&sql, 0)?), kind, word)
                }
                "MATERIALIZED VIEW" => {
                    let sql = format!(
                        "SELECT rtrim(pg_get_viewdef({id}::oid, true), ';') || coalesce((SELECT string_agg(E';\\n\\n' || \
                         pg_get_indexdef(indexrelid), '') FROM pg_index WHERE indrelid = {id}), '')"
                    );
                    again(&format!("CREATE MATERIALIZED VIEW {} AS\n{}", o.path, one(&sql, 0)?))
                }
                "TRIGGER" => {
                    let sql = format!("SELECT pg_get_triggerdef({id}, true)");
                    ended(&replacing(&one(&sql, 0)?, &syntax, "OR REPLACE"), kind, word)
                }
                "EVENT TRIGGER" => {
                    let sql = format!(
                        "SELECT 'CREATE EVENT TRIGGER ' || quote_ident(evtname) || E'\\nON ' || evtevent || \
                         coalesce(E'\\nWHEN TAG IN (' || (SELECT string_agg(quote_literal(t), ', ') FROM unnest(evttags) t) || ')', '') || \
                         E'\\nEXECUTE FUNCTION ' || evtfoid::regproc || '()' FROM pg_event_trigger WHERE oid = {id}"
                    );
                    again(&one(&sql, 0)?)
                }
                _ => ended(&one(&format!("SELECT pg_get_functiondef({id})"), 0)?, kind, word),
            }
        }
        Kind::Mysql | Kind::Mariadb => {
            let column = match word {
                "VIEW" => 1,
                "EVENT" => 3,
                _ => 2,
            };
            let text = one(&format!("SHOW CREATE {word} {}", syntax.quoted(&o.id)), column)?;
            if kind == Kind::Mariadb || word == "VIEW" {
                ended(&replacing(&text, &syntax, "OR REPLACE"), kind, word)
            } else {
                again(&text)
            }
        }
        Kind::Sqlserver => {
            let sql = format!("SELECT OBJECT_DEFINITION({})", number()?);
            ended(&replacing(&one(&sql, 0)?, &syntax, "OR ALTER"), kind, word)
        }
        Kind::Oracle => {
            let owner = "SYS_CONTEXT('USERENV', 'CURRENT_SCHEMA')";
            if word.ends_with("VIEW") {
                let (from, name) = if word == "VIEW" {
                    ("text FROM all_views", "view_name")
                } else {
                    ("query FROM all_mviews", "mview_name")
                };
                let text = one(&format!("SELECT {from} WHERE owner = {owner} AND {name} = {literal}"), 0)?;
                if word != "VIEW" {
                    return Ok(again(&format!("CREATE MATERIALIZED VIEW {} AS\n{text}", o.path)));
                }
                // Its columns may have names of their own.
                let columns = texts(
                    s,
                    &format!(
                        "SELECT column_name FROM all_tab_columns WHERE owner = {owner} AND table_name = {literal} ORDER BY column_id"
                    ),
                )?;
                let columns: Vec<String> = columns.iter().map(|c| syntax.name(&c[0])).collect();
                let text = format!("CREATE OR REPLACE VIEW {} ({}) AS\n{text}", o.path, columns.join(", "));
                return Ok(ended(&text, kind, word));
            }
            let lines = texts(
                s,
                &format!(
                    "SELECT text FROM all_source WHERE owner = {owner} AND type = '{word}' AND name = {literal} ORDER BY line"
                ),
            )?;
            if lines.is_empty() {
                return Err(gone());
            }
            let errors = texts(
                s,
                &format!(
                    "SELECT line, position, text FROM all_errors WHERE owner = {owner} AND type = '{word}' AND name = {literal} \
                     AND attribute = 'ERROR' ORDER BY sequence"
                ),
            )?;
            let mut out = String::new();
            for e in errors {
                out += &format!("-- line {}, {}: {}\n", e[0], e[1], e[2].trim().replace('\n', "\n--   "));
            }
            let text: String = lines.into_iter().map(|mut l| l.swap_remove(0)).collect();
            out + &ended(&format!("CREATE OR REPLACE {}", text.trim_start()), kind, word)
        }
    })
}

/// The statement that drops it.
pub fn dropped(kind: Kind, o: &Object) -> Result<String, String> {
    let word = sorts(kind).iter().find(|x| x.word == o.word).ok_or("no such kind of object here")?.word;
    Ok(format!("DROP {word} {}", o.path))
}
