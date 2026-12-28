// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! Functions, procedures and triggers as what they are to whoever uses
//! them: what one is given and gives back, when it runs by itself, whether
//! it is switched on, and the SQL that calls it, switches it or makes it.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::design::{Kind, texts};
use crate::driver::{Failure, Session};
use crate::objects::{self, Object};
use crate::sql::Syntax;
use crate::{edit, script};

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct Arg {
    /// Empty: it is known by its place alone.
    pub name: String,
    pub type_name: String,
    /// `in`, `out`, `inout` or `variadic`.
    pub mode: String,
    /// It may be left out.
    pub optional: bool,
}

/// When a trigger runs.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct Fires {
    /// `before`, `after`, `instead of`, or the event of an event trigger.
    pub moment: String,
    /// `insert`, `update`, `update of a, b`, `delete`, `truncate`.
    pub events: Vec<String>,
    pub each_row: bool,
    /// Only for the rows this is true of.
    pub when: String,
    /// The function it calls, where it has no body of its own.
    pub calls: String,
    /// The texts it gives that function, as SQL.
    #[serde(default)]
    pub given: String,
    /// `REFERENCING …`: what a statement changed, as tables.
    #[serde(default)]
    pub tables: String,
    /// It is a constraint's: it can wait for the commit.
    #[serde(default)]
    pub constraint: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct Routine {
    #[serde(flatten)]
    pub object: Object,
    /// Of a function; of one that gives rows, `TABLE` or `SETOF …` first.
    pub returns: String,
    pub language: String,
    /// It runs with the rights of its owner, not of who calls it.
    pub definer: bool,
    pub comment: String,
    pub args: Vec<Arg>,
    /// None: it cannot be switched here.
    pub on: Option<bool>,
    pub fires: Option<Fires>,
    pub callable: bool,
    /// How far it may read, where that is less than anywhere: `database`,
    /// `server`.
    #[serde(default)]
    pub reach: String,
}

/// What the database can do with them.
#[derive(Clone, Debug, Serialize)]
pub struct Abilities {
    pub moments: &'static [&'static str],
    pub events: &'static [&'static str],
    /// A trigger may run at several events.
    pub many: bool,
    /// It may run once a statement; once a row.
    pub statement: bool,
    pub row: bool,
    /// It may ask for a condition.
    pub when: bool,
    /// It calls a function, instead of having a body.
    pub calls: bool,
}

pub fn abilities(kind: Kind) -> Option<Abilities> {
    let three: &[&str] = &["insert", "update", "delete"];
    Some(match kind {
        Kind::Nucleus | Kind::Postgres => Abilities {
            moments: &["before", "after", "instead of"],
            events: &["insert", "update", "delete", "truncate"],
            many: true,
            statement: true,
            row: true,
            when: true,
            calls: true,
        },
        Kind::Mysql | Kind::Mariadb => Abilities {
            moments: &["before", "after"],
            events: three,
            many: false,
            statement: false,
            row: true,
            when: false,
            calls: false,
        },
        Kind::Sqlserver => Abilities {
            moments: &["after", "instead of"],
            events: three,
            many: true,
            statement: true,
            row: false,
            when: false,
            calls: false,
        },
        Kind::Oracle => Abilities {
            moments: &["before", "after", "instead of"],
            events: three,
            many: true,
            statement: true,
            row: true,
            when: true,
            calls: false,
        },
    })
}

/// The key of what is found by word and id: MySQL has a function and a
/// procedure of one name.
type Key = (String, String);

const OWNER: &str = "SYS_CONTEXT('USERENV', 'CURRENT_SCHEMA')";

/// Those of the schema in use.
pub fn list(s: &mut dyn Session) -> Result<Vec<Routine>, Failure> {
    let kind = s
        .caps()
        .design
        .map(|d| d.kind)
        .ok_or_else(|| Failure::new("this database's routines are not known here"))?;
    let mut all: Vec<Routine> = objects::list(s)?
        .into_iter()
        .filter(|o| matches!(&*o.word, "FUNCTION" | "PROCEDURE" | "TRIGGER" | "EVENT TRIGGER"))
        .map(|object| Routine { object, ..Routine::default() })
        .collect();
    if all.is_empty() {
        return Ok(all);
    }
    let at: HashMap<Key, usize> =
        all.iter().enumerate().map(|(i, r)| ((r.object.word.clone(), r.object.id.clone()), i)).collect();
    let find = |word: &str, id: &str| at.get(&(word.to_string(), id.to_string())).copied();
    match kind {
        Kind::Nucleus => nucleus(s, &mut all, &find)?,
        Kind::Postgres => postgres(s, &mut all, &find)?,
        Kind::Mysql | Kind::Mariadb => mysql(s, &mut all, &find)?,
        Kind::Sqlserver => sqlserver(s, &mut all, &find)?,
        Kind::Oracle => oracle(s, &mut all, &find)?,
    }
    for r in &mut all {
        r.callable = match &*r.object.word {
            "FUNCTION" => !matches!(&*r.returns, "trigger" | "event_trigger" | "internal"),
            word => word == "PROCEDURE",
        };
    }
    Ok(all)
}

/// What else the SQL of a trigger says: what its function is given, the
/// tables it calls the changes, and whether it is a constraint's.
fn besides(made: &str, f: &mut Fires) {
    let up = made.to_ascii_uppercase();
    f.constraint = up.starts_with("CREATE CONSTRAINT");
    if let Some((_, call)) = made.rsplit_once(" EXECUTE FUNCTION ") {
        // The function's name may have brackets only in quotes.
        let mut quoted = false;
        let open = call.char_indices().find(|(_, c)| {
            quoted ^= *c == '"';
            *c == '(' && !quoted
        });
        if let Some((i, _)) = open {
            f.given = call[i + 1..].trim_end().trim_end_matches(')').into();
        }
    }
    if let Some(from) = up.find(" REFERENCING ")
        && let Some(to) = up[from..].find(" FOR EACH ")
    {
        f.tables = made[from + 1..from + to].into();
    }
}

fn nucleus(s: &mut dyn Session, all: &mut [Routine], find: Find) -> Result<(), Failure> {
    let here = "schema_name = current_schema()";
    for r in texts(
        s,
        &format!(
            "SELECT upper(kind), identity, coalesce(returns, ''), returns_set::text, language, is_security_definer::text, \
               coalesce(comment, ''), is_enabled::text, coalesce(reach, '') FROM nc_catalog.routines WHERE {here}"
        ),
    )? {
        let Some(i) = find(&r[0], &r[1]) else { continue };
        let several =
            r[3].starts_with('t') && !["SETOF", "TABLE"].iter().any(|w| r[2].to_uppercase().starts_with(w));
        all[i].returns = if several { format!("SETOF {}", r[2]) } else { r[2].clone() };
        all[i].language.clone_from(&r[4]);
        all[i].definer = r[5].starts_with('t');
        all[i].comment.clone_from(&r[6]);
        all[i].on = Some(r[7].starts_with('t'));
        all[i].reach = if r[8] == "remote" { String::new() } else { r[8].clone() };
    }
    for r in texts(
        s,
        &format!(
            "SELECT upper(r.kind), r.identity, coalesce(r.argument_names[a.n], ''), a.t, \
               coalesce(r.argument_modes[a.n], 'in'), (r.argument_defaults[a.n] IS NOT NULL)::text \
             FROM nc_catalog.routines r, LATERAL unnest(r.argument_types) WITH ORDINALITY AS a(t, n) \
             WHERE r.{here} ORDER BY r.identity, a.n"
        ),
    )? {
        let Some(i) = find(&r[0], &r[1]) else { continue };
        // A column of `RETURNS TABLE` is none.
        if r[4] != "table" {
            all[i].args.push(Arg {
                name: r[2].clone(),
                type_name: r[3].clone(),
                mode: r[4].clone(),
                optional: r[5].starts_with('t'),
            });
        }
    }
    for r in texts(
        s,
        &format!(
            "SELECT table_name, name, lower(timing), lower(array_to_string(events, ',')), \
               coalesce(array_to_string(columns, chr(10)), ''), level, coalesce(condition, ''), function, \
               is_enabled::text, coalesce(comment, ''), definition FROM nc_catalog.triggers WHERE {here}"
        ),
    )? {
        let Some(i) = all
            .iter()
            .position(|x| x.object.word == "TRIGGER" && x.object.table == r[0] && x.object.name == r[1])
        else {
            continue;
        };
        let syntax = Kind::Nucleus.syntax();
        let columns: Vec<String> = r[4].lines().map(|c| syntax.name(c)).collect();
        let of = if columns.is_empty() { String::new() } else { format!(" of {}", columns.join(", ")) };
        let mut fires = Fires {
            moment: r[2].clone(),
            events: r[3]
                .split(',')
                .map(|e| if e == "update" { format!("{e}{of}") } else { e.into() })
                .collect(),
            each_row: r[5] == "ROW",
            when: r[6].clone(),
            calls: syntax.name(&r[7]),
            ..Fires::default()
        };
        besides(&r[10], &mut fires);
        all[i].on = Some(r[8].starts_with('t'));
        all[i].comment.clone_from(&r[9]);
        all[i].fires = Some(fires);
    }
    for r in texts(
        s,
        "SELECT name, event, array_to_string(tags, ', '), function, is_enabled::text, coalesce(comment, '') \
         FROM nc_catalog.event_triggers",
    )? {
        let Some(i) = find("EVENT TRIGGER", &r[0]) else { continue };
        all[i].on = Some(r[4].starts_with('t'));
        all[i].comment.clone_from(&r[5]);
        all[i].fires = Some(Fires {
            moment: r[1].clone(),
            events: r[2].split(", ").filter(|e| !e.is_empty()).map(String::from).collect(),
            calls: r[3].clone(),
            ..Fires::default()
        });
    }
    Ok(())
}

type Find<'a> = &'a dyn Fn(&str, &str) -> Option<usize>;

fn postgres(s: &mut dyn Session, all: &mut [Routine], find: Find) -> Result<(), Failure> {
    let here = "pronamespace = quote_ident(current_schema())::regnamespace AND prokind <> 'a'";
    let mut optional = HashMap::new();
    for r in texts(
        s,
        &format!(
            "SELECT CASE prokind WHEN 'p' THEN 'PROCEDURE' ELSE 'FUNCTION' END, p.oid::text, \
               coalesce(pg_get_function_result(p.oid), ''), l.lanname::text, prosecdef::text, \
               coalesce(obj_description(p.oid, 'pg_proc'), ''), pronargs::text, pronargdefaults::text \
             FROM pg_proc p JOIN pg_language l ON l.oid = prolang WHERE {here}"
        ),
    )? {
        let Some(i) = find(&r[0], &r[1]) else { continue };
        all[i].returns.clone_from(&r[2]);
        all[i].language.clone_from(&r[3]);
        all[i].definer = r[4].starts_with('t');
        all[i].comment.clone_from(&r[5]);
        let number = |n: usize| r[n].parse::<usize>().unwrap_or(0);
        optional.insert(i, number(6).saturating_sub(number(7)));
    }
    for r in texts(
        s,
        &format!(
            "SELECT CASE prokind WHEN 'p' THEN 'PROCEDURE' ELSE 'FUNCTION' END, p.oid::text, \
               coalesce(proargnames[a.n], ''), format_type(a.t, NULL), coalesce(proargmodes[a.n]::text, 'i') \
             FROM pg_proc p, LATERAL unnest(coalesce(proallargtypes, proargtypes::oid[])) WITH ORDINALITY AS a(t, n) \
             WHERE {here} ORDER BY p.oid, a.n"
        ),
    )? {
        let Some(i) = find(&r[0], &r[1]) else { continue };
        let mode = match &*r[4] {
            "o" => "out",
            "b" => "inout",
            "v" => "variadic",
            // A column of `RETURNS TABLE`.
            "t" => continue,
            _ => "in",
        };
        let given = all[i].args.iter().filter(|a| a.mode != "out").count();
        all[i].args.push(Arg {
            name: r[2].clone(),
            type_name: r[3].clone(),
            mode: mode.into(),
            optional: mode != "out" && optional.get(&i).is_some_and(|n| given >= *n),
        });
    }
    for r in texts(
        s,
        "SELECT g.oid::text, tgenabled::text, tgtype::text, tgfoid::regproc::text, pg_get_triggerdef(g.oid, true), \
           coalesce((SELECT string_agg(quote_ident(attname), ', ' ORDER BY a.attnum) FROM pg_attribute a \
             WHERE a.attrelid = g.tgrelid AND a.attnum = ANY (g.tgattr)), ''), coalesce(obj_description(g.oid, 'pg_trigger'), '') \
         FROM pg_trigger g JOIN pg_class c ON c.oid = g.tgrelid \
         WHERE NOT g.tgisinternal AND c.relnamespace = quote_ident(current_schema())::regnamespace",
    )? {
        let Some(i) = find("TRIGGER", &r[0]) else { continue };
        let bits: u32 = r[2].parse().unwrap_or(0);
        let has = |b: u32| bits & b != 0;
        all[i].on = Some(r[1] != "D");
        all[i].comment.clone_from(&r[6]);
        let of = if r[5].is_empty() { String::new() } else { format!(" of {}", r[5]) };
        let mut fires = Fires {
            moment: if has(64) {
                "instead of"
            } else if has(2) {
                "before"
            } else {
                "after"
            }
            .into(),
            events: [(4, "insert"), (16, "update"), (8, "delete"), (32, "truncate")]
                .iter()
                .filter(|(b, _)| has(*b))
                .map(|(b, e)| if *b == 16 { format!("{e}{of}") } else { (*e).into() })
                .collect(),
            each_row: has(1),
            when: r[4]
                .split_once(" WHEN (")
                .and_then(|(_, t)| t.rsplit_once(") EXECUTE "))
                .map(|(w, _)| w.to_string())
                .unwrap_or_default(),
            calls: r[3].clone(),
            ..Fires::default()
        };
        besides(&r[4], &mut fires);
        all[i].fires = Some(fires);
    }
    for r in texts(
        s,
        "SELECT oid::text, evtenabled::text, evtevent::text, coalesce(array_to_string(evttags, ', '), ''), evtfoid::regproc::text \
         FROM pg_event_trigger",
    )? {
        let Some(i) = find("EVENT TRIGGER", &r[0]) else { continue };
        all[i].on = Some(r[1] != "D");
        all[i].fires = Some(Fires {
            moment: r[2].clone(),
            events: r[3].split(", ").filter(|e| !e.is_empty()).map(String::from).collect(),
            calls: r[4].clone(),
            ..Fires::default()
        });
    }
    Ok(())
}

fn mysql(s: &mut dyn Session, all: &mut [Routine], find: Find) -> Result<(), Failure> {
    for r in texts(
        s,
        "SELECT ROUTINE_TYPE, ROUTINE_NAME, COALESCE(DTD_IDENTIFIER, ''), ROUTINE_BODY, SECURITY_TYPE, ROUTINE_COMMENT \
         FROM information_schema.ROUTINES WHERE ROUTINE_SCHEMA = DATABASE()",
    )? {
        let Some(i) = find(&r[0], &r[1]) else { continue };
        all[i].returns.clone_from(&r[2]);
        all[i].language = r[3].to_lowercase();
        all[i].definer = r[4] == "DEFINER";
        all[i].comment.clone_from(&r[5]);
    }
    for r in texts(
        s,
        "SELECT ROUTINE_TYPE, SPECIFIC_NAME, COALESCE(PARAMETER_NAME, ''), DTD_IDENTIFIER, COALESCE(PARAMETER_MODE, 'IN') \
         FROM information_schema.PARAMETERS WHERE SPECIFIC_SCHEMA = DATABASE() AND ORDINAL_POSITION > 0 \
         ORDER BY ROUTINE_TYPE, SPECIFIC_NAME, ORDINAL_POSITION",
    )? {
        let Some(i) = find(&r[0], &r[1]) else { continue };
        all[i].args.push(Arg {
            name: r[2].clone(),
            type_name: r[3].clone(),
            mode: r[4].to_lowercase(),
            optional: false,
        });
    }
    for r in texts(
        s,
        "SELECT TRIGGER_NAME, ACTION_TIMING, EVENT_MANIPULATION FROM information_schema.TRIGGERS WHERE TRIGGER_SCHEMA = DATABASE()",
    )? {
        let Some(i) = find("TRIGGER", &r[0]) else { continue };
        all[i].fires = Some(Fires {
            moment: r[1].to_lowercase(),
            events: vec![r[2].to_lowercase()],
            each_row: true,
            ..Fires::default()
        });
    }
    Ok(())
}

fn sqlserver(s: &mut dyn Session, all: &mut [Routine], find: Find) -> Result<(), Failure> {
    let word = "CASE o.type WHEN 'P' THEN 'PROCEDURE' ELSE 'FUNCTION' END";
    let here = "o.schema_id = SCHEMA_ID() AND o.is_ms_shipped = 0 AND o.type IN ('P', 'FN', 'IF', 'TF')";
    let ty = "TYPE_NAME(p.user_type_id) + CASE \
        WHEN TYPE_NAME(p.system_type_id) IN ('varchar', 'char', 'varbinary', 'binary') \
          THEN CASE p.max_length WHEN -1 THEN '(max)' ELSE '(' + CAST(p.max_length AS varchar(9)) + ')' END \
        WHEN TYPE_NAME(p.system_type_id) IN ('nvarchar', 'nchar') \
          THEN CASE p.max_length WHEN -1 THEN '(max)' ELSE '(' + CAST(p.max_length / 2 AS varchar(9)) + ')' END \
        WHEN TYPE_NAME(p.system_type_id) IN ('decimal', 'numeric') \
          THEN '(' + CAST(p.precision AS varchar(9)) + ',' + CAST(p.scale AS varchar(9)) + ')' ELSE '' END";
    for r in texts(
        s,
        &format!(
            "SELECT {word}, CAST(o.object_id AS varchar(20)), o.type, \
               CASE WHEN m.execute_as_principal_id IS NULL THEN '' ELSE 'y' END \
             FROM sys.objects o LEFT JOIN sys.sql_modules m ON m.object_id = o.object_id WHERE {here}"
        ),
    )? {
        let Some(i) = find(&r[0], &r[1]) else { continue };
        all[i].language = "sql".into();
        all[i].definer = r[3] == "y";
        if matches!(r[2].trim(), "IF" | "TF") {
            all[i].returns = "TABLE".into();
        }
    }
    for r in texts(
        s,
        &format!(
            "SELECT {word}, CAST(o.object_id AS varchar(20)), p.name, {ty}, CASE WHEN p.is_output = 1 THEN 'y' ELSE '' END, \
               CAST(p.parameter_id AS varchar(9)) \
             FROM sys.parameters p JOIN sys.objects o ON o.object_id = p.object_id WHERE {here} \
             ORDER BY p.object_id, p.parameter_id"
        ),
    )? {
        let Some(i) = find(&r[0], &r[1]) else { continue };
        if r[5] == "0" {
            all[i].returns.clone_from(&r[3]);
            continue;
        }
        all[i].args.push(Arg {
            name: r[2].clone(),
            type_name: r[3].clone(),
            // An OUTPUT one may be given a value as well.
            mode: if r[4] == "y" { "inout" } else { "in" }.into(),
            // Whether it has a default is told by its text alone.
            optional: true,
        });
    }
    for r in texts(
        s,
        "SELECT CAST(t.object_id AS varchar(20)), CASE t.is_disabled WHEN 1 THEN '' ELSE 'y' END, \
           CASE t.is_instead_of_trigger WHEN 1 THEN 'instead of' ELSE 'after' END, LOWER(e.type_desc) \
         FROM sys.triggers t JOIN sys.trigger_events e ON e.object_id = t.object_id ORDER BY t.object_id, e.type",
    )? {
        let Some(i) = find("TRIGGER", &r[0]) else { continue };
        all[i].on = Some(r[1] == "y");
        let f = all[i].fires.get_or_insert_with(Fires::default);
        f.moment.clone_from(&r[2]);
        f.events.push(r[3].clone());
    }
    Ok(())
}

fn oracle(s: &mut dyn Session, all: &mut [Routine], find: Find) -> Result<(), Failure> {
    let word = "(SELECT MIN(o.object_type) FROM all_objects o WHERE o.object_id = a.object_id AND o.object_type IN ('FUNCTION', 'PROCEDURE'))";
    for r in texts(
        s,
        &format!(
            "SELECT object_type, object_name, authid FROM all_procedures WHERE owner = {OWNER} AND procedure_name IS NULL"
        ),
    )? {
        let Some(i) = find(&r[0], &r[1]) else { continue };
        all[i].language = "pl/sql".into();
        all[i].definer = r[2] == "DEFINER";
    }
    for r in texts(
        s,
        &format!(
            "SELECT {word}, a.object_name, COALESCE(a.argument_name, ' '), COALESCE(a.data_type, ' '), a.in_out, a.defaulted, \
               TO_CHAR(a.position) FROM all_arguments a \
             WHERE a.owner = {OWNER} AND a.package_name IS NULL AND a.data_level = 0 ORDER BY a.object_name, a.position"
        ),
    )? {
        let Some(i) = find(&r[0], &r[1]) else { continue };
        // One without arguments has a line of nothing.
        match &*r[6] {
            "0" => all[i].returns.clone_from(&r[3]),
            _ if r[3].trim().is_empty() => {}
            _ => all[i].args.push(Arg {
                name: r[2].trim().into(),
                type_name: r[3].clone(),
                mode: r[4].to_lowercase().replace('/', ""),
                optional: r[5] == "Y",
            }),
        }
    }
    for r in texts(
        s,
        &format!(
            "SELECT trigger_name, status, LOWER(trigger_type), LOWER(triggering_event), COALESCE(when_clause, ' ') \
             FROM all_triggers WHERE owner = {OWNER}"
        ),
    )? {
        let Some(i) = find("TRIGGER", &r[0]) else { continue };
        all[i].on = Some(r[1] == "ENABLED");
        all[i].fires = Some(Fires {
            moment: ["before", "instead of"]
                .iter()
                .find(|m| r[2].starts_with(**m))
                .unwrap_or(&"after")
                .to_string(),
            events: r[3].trim().split(" or ").map(String::from).collect(),
            each_row: r[2].contains("each row") || r[2].starts_with("instead"),
            when: r[4].trim().into(),
            ..Fires::default()
        });
    }
    Ok(())
}

/// What an argument is given.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Given {
    /// It is left out: its default is used.
    pub left: bool,
    /// None: `NULL`.
    pub value: Option<String>,
}

/// The name a call uses: without the types of its arguments.
fn called(path: &str) -> &str {
    let mut quoted = false;
    for (i, c) in path.char_indices() {
        match c {
            '"' => quoted = !quoted,
            '(' if !quoted => return &path[..i],
            _ => {}
        }
    }
    path
}

/// The script that calls `r`. What it gives back is shown as results.
pub fn call(kind: Kind, syntax: &Syntax, r: &Routine, given: &[Given]) -> Result<String, String> {
    if !r.callable {
        return Err(format!("{} is not called: the database runs it", r.object.name));
    }
    let function = r.object.word == "FUNCTION";
    let nothing = Given::default();
    let of = |i: usize| given.get(i).unwrap_or(&nothing);
    let value = |i: usize, a: &Arg| -> Result<String, String> {
        let v = edit::literal(kind, syntax, &a.type_name, of(i).value.as_deref())
            .map_err(|e| if a.name.is_empty() { e } else { format!("{}: {e}", a.name) })?;
        let ty = a.type_name.to_lowercase();
        // The database chooses by types; a bare `'…'` or number has another.
        Ok(match kind {
            Kind::Nucleus | Kind::Postgres
                if !matches!(&*ty, "integer" | "text" | "boolean")
                    && !ty.starts_with("any")
                    && ty != "\"any\"" =>
            {
                format!("{v}::{}", a.type_name)
            }
            _ => v,
        })
    };
    let name = called(&r.object.path);
    let mut args = Vec::new();
    Ok(match kind {
        Kind::Nucleus | Kind::Postgres => {
            let mut named = false;
            for (i, a) in r.args.iter().enumerate() {
                if a.mode == "out" {
                    // A procedure wants something in its place.
                    if !function {
                        args.push(if named {
                            format!("{} => NULL", syntax.name(&a.name))
                        } else {
                            "NULL".into()
                        });
                    }
                    continue;
                }
                if of(i).left && a.optional {
                    named = true;
                    continue;
                }
                let v = value(i, a)?;
                let v = if a.mode == "variadic" { format!("VARIADIC {v}") } else { v };
                if named && a.name.is_empty() {
                    return Err("an argument without a name cannot follow one that is left out".into());
                }
                args.push(if named {
                    v.strip_prefix("VARIADIC ").map_or_else(
                        || format!("{} => {v}", syntax.name(&a.name)),
                        |v| format!("VARIADIC {} => {v}", syntax.name(&a.name)),
                    )
                } else {
                    v
                });
            }
            let args = args.join(", ");
            match (function, &*r.returns) {
                (false, _) => format!("CALL {name}({args});\n"),
                (_, "void") => format!("SELECT {name}({args});\n"),
                _ => format!("SELECT * FROM {name}({args});\n"),
            }
        }
        Kind::Mysql | Kind::Mariadb => {
            let (mut before, mut after) = (String::new(), Vec::new());
            for (i, a) in r.args.iter().enumerate() {
                if matches!(&*a.mode, "out" | "inout") {
                    let held = format!("@{}", syntax.quoted(&a.name));
                    if a.mode == "inout" {
                        before += &format!("SET {held} = {};\n", value(i, a)?);
                    }
                    after.push(format!("{held} AS {}", syntax.quoted(&a.name)));
                    args.push(held);
                } else {
                    args.push(value(i, a)?);
                }
            }
            let args = args.join(", ");
            if function {
                format!("SELECT {name}({args}) AS {};\n", syntax.quoted(&r.object.name))
            } else {
                let after =
                    if after.is_empty() { String::new() } else { format!("SELECT {};\n", after.join(", ")) };
                format!("{before}CALL {name}({args});\n{after}")
            }
        }
        Kind::Sqlserver if function => {
            for (i, a) in r.args.iter().enumerate() {
                args.push(if of(i).left { "DEFAULT".into() } else { value(i, a)? });
            }
            let args = args.join(", ");
            if r.returns == "TABLE" {
                format!("SELECT * FROM {name}({args});\n")
            } else {
                format!("SELECT {name}({args}) AS {};\n", syntax.quoted(&r.object.name))
            }
        }
        Kind::Sqlserver => {
            // One batch: what is declared is known in it alone.
            let (mut before, mut after) = (String::new(), Vec::new());
            for (i, a) in r.args.iter().enumerate() {
                if a.mode == "in" {
                    if !of(i).left {
                        args.push(format!("{} = {}", a.name, value(i, a)?));
                    }
                    continue;
                }
                let first = if of(i).left { "NULL".into() } else { value(i, a)? };
                before += &format!("DECLARE {} {} = {first}\n", a.name, a.type_name);
                after.push(format!("{} AS {}", a.name, syntax.quoted(a.name.trim_start_matches('@'))));
                args.push(format!("{0} = {0} OUTPUT", a.name));
            }
            let args = if args.is_empty() { String::new() } else { format!(" {}", args.join(", ")) };
            let after =
                if after.is_empty() { String::new() } else { format!("SELECT {}\n", after.join(", ")) };
            format!("{before}EXEC {name}{args}\n{after}GO\n")
        }
        Kind::Oracle => {
            let (mut before, mut after) = (String::new(), String::new());
            for (i, a) in r.args.iter().enumerate() {
                if a.mode == "in" {
                    if !of(i).left || !a.optional {
                        args.push(format!("{} => {}", syntax.name(&a.name), value(i, a)?));
                    }
                    continue;
                }
                let ty = match &*a.type_name {
                    t @ ("VARCHAR2" | "NVARCHAR2" | "RAW" | "CHAR" | "NCHAR") => format!("{t}(2000)"),
                    t => t.into(),
                };
                let first = if a.mode == "inout" { format!(" := {}", value(i, a)?) } else { String::new() };
                before += &format!("  o{i} {ty}{first};\n");
                let mut said = String::new();
                script::text(&mut said, Kind::Oracle, &format!("{} = ", a.name));
                after += &format!("  DBMS_OUTPUT.PUT_LINE({said} || o{i});\n");
                args.push(format!("{} => o{i}", syntax.name(&a.name)));
            }
            let args = if args.is_empty() { String::new() } else { format!("({})", args.join(", ")) };
            if function && before.is_empty() {
                format!("SELECT {name}{args} AS result FROM dual;\n")
            } else if function {
                return Err("a function with OUT arguments is called from PL/SQL only".into());
            } else {
                let before = if before.is_empty() { before } else { format!("DECLARE\n{before}") };
                format!("{before}BEGIN\n  {name}{args};\n{after}END;\n/\n")
            }
        }
    })
}

/// The statement that switches a trigger on or off.
pub fn switched(kind: Kind, syntax: &Syntax, o: &Object, on: bool) -> Result<String, String> {
    let how = if on { "ENABLE" } else { "DISABLE" };
    Ok(match (kind, &*o.word) {
        // A function too: a call says then that it is off.
        (Kind::Nucleus, "FUNCTION" | "PROCEDURE") => format!("ALTER {} {} {how}", o.word, o.path),
        (Kind::Nucleus | Kind::Postgres, "TRIGGER") => {
            format!("ALTER TABLE {} {how} TRIGGER {}", syntax.name(&o.table), syntax.name(&o.name))
        }
        (Kind::Nucleus | Kind::Postgres, "EVENT TRIGGER") => format!("ALTER EVENT TRIGGER {} {how}", o.path),
        (Kind::Sqlserver, "TRIGGER") => {
            // It is in its table's schema.
            let schema = o.path.split_once("].[").map(|(s, _)| format!("{s}].")).unwrap_or_default();
            format!("{how} TRIGGER {} ON {schema}{}", o.path, syntax.quoted(&o.table))
        }
        (Kind::Oracle, "TRIGGER") => format!("ALTER TRIGGER {} {how}", o.path),
        _ => return Err(format!("{} cannot be switched off here", o.name)),
    })
}

/// A trigger as somebody chose it.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Wanted {
    pub name: String,
    pub table: String,
    pub fires: Fires,
    /// It is there already.
    pub again: bool,
}

/// The script that makes it; what it does is left to be written where it
/// has a body.
pub fn trigger(kind: Kind, syntax: &Syntax, w: &Wanted) -> Result<String, String> {
    let can = abilities(kind).ok_or("triggers are not made here")?;
    let f = &w.fires;
    if w.name.trim().is_empty() || w.table.is_empty() {
        return Err("it needs a name and a table".into());
    }
    let known = |e: &String| can.events.contains(&e.split(' ').next().unwrap_or(""));
    if f.events.is_empty() || !f.events.iter().all(known) || (!can.many && f.events.len() > 1) {
        return Err("choose what it runs at".into());
    }
    if !can.moments.contains(&&*f.moment) {
        return Err("choose whether it runs before or after".into());
    }
    if can.calls && f.calls.trim().is_empty() {
        return Err("choose the function it calls".into());
    }
    if f.constraint {
        return Err("it is a constraint's trigger: change it in its SQL".into());
    }
    let (name, table) = (syntax.name(w.name.trim()), syntax.name(&w.table));
    let events = |by: &str| {
        let one = |e: &String| match e.split_once(' ') {
            Some((what, of)) => format!("{} OF {}", what.to_uppercase(), of.trim_start_matches("of ")),
            None => e.to_uppercase(),
        };
        f.events.iter().map(one).collect::<Vec<_>>().join(by)
    };
    let moment = f.moment.to_uppercase();
    let when = if can.when && !f.when.trim().is_empty() {
        format!("WHEN ({})\n", f.when.trim())
    } else {
        String::new()
    };
    let replace = if w.again { "OR REPLACE " } else { "" };
    Ok(match kind {
        Kind::Nucleus | Kind::Postgres => format!(
            "CREATE {replace}TRIGGER {name}\n{moment} {} ON {table}\n{}FOR EACH {}\n{when}EXECUTE FUNCTION {}({});\n",
            events(" OR "),
            if f.tables.is_empty() { String::new() } else { format!("{}\n", f.tables) },
            if f.each_row { "ROW" } else { "STATEMENT" },
            f.calls.trim(),
            f.given
        ),
        Kind::Mysql | Kind::Mariadb => format!(
            "CREATE TRIGGER {name}\n{moment} {} ON {table}\nFOR EACH ROW\nBEGIN\n  …;\nEND\n/\n",
            events("")
        ),
        Kind::Sqlserver => format!(
            "CREATE TRIGGER {name} ON {table}\n{moment} {}\nAS\nBEGIN\n  SET NOCOUNT ON;\n  …;\nEND\nGO\n",
            events(", ")
        ),
        Kind::Oracle => format!(
            "CREATE TRIGGER {name}\n{moment} {} ON {table}\n{}{when}BEGIN\n  …;\nEND;\n/\n",
            events(" OR "),
            if f.each_row { "FOR EACH ROW\n" } else { "" }
        ),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_trigger_keeps_what_the_form_does_not_ask() {
        let mut f = Fires {
            moment: "after".into(),
            events: vec!["update of a".into()],
            calls: "note".into(),
            ..Fires::default()
        };
        besides(
            "CREATE TRIGGER t AFTER UPDATE OF a ON x REFERENCING OLD TABLE AS o NEW TABLE AS n FOR EACH STATEMENT \
             EXECUTE FUNCTION \"no(te\"('a)', 'b')",
            &mut f,
        );
        assert_eq!((&*f.given, &*f.tables), ("'a)', 'b'", "REFERENCING OLD TABLE AS o NEW TABLE AS n"));
        let mut w = Wanted { name: "t".into(), table: "x".into(), fires: f, again: true };
        for kind in [Kind::Nucleus, Kind::Postgres] {
            assert_eq!(
                trigger(kind, &kind.syntax(), &w).unwrap(),
                "CREATE OR REPLACE TRIGGER t\nAFTER UPDATE OF a ON x\nREFERENCING OLD TABLE AS o NEW TABLE AS n\n\
                 FOR EACH STATEMENT\nEXECUTE FUNCTION note('a)', 'b');\n"
            );
        }
        w.fires = Fires { calls: "note".into(), ..w.fires };
        besides(
            "CREATE CONSTRAINT TRIGGER t AFTER INSERT ON x FOR EACH ROW EXECUTE FUNCTION note()",
            &mut w.fires,
        );
        assert!(w.fires.constraint && w.fires.given.is_empty());
        assert!(trigger(Kind::Postgres, &Kind::Postgres.syntax(), &w).is_err());
    }
}
