// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! What a database runs by itself, by the clock: MySQL's and MariaDB's
//! events, and PostgreSQL's jobs where its `pg_cron` is there. When each
//! runs, what it runs, whether it is on, how it went, and the SQL that
//! makes, changes, switches or drops one.

use serde::{Deserialize, Serialize};

use crate::design::{Kind, texts};
use crate::driver::{Failure, Session};
use crate::script;
use crate::sql::Syntax;

/// When one runs.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(tag = "how", rename_all = "snake_case")]
pub enum When {
    Cron {
        line: String,
    },
    /// `unit` is one of [`Abilities::units`]; `from` may be empty: from now.
    Every {
        count: u32,
        unit: String,
        #[serde(default)]
        from: String,
    },
    Once {
        at: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub struct Schedule {
    pub name: String,
    /// What the database finds it by.
    pub id: String,
    pub when: When,
    pub sql: String,
    pub on: bool,
    /// The database's word for being off, where it has more than one.
    pub state: String,
    pub comment: String,
    /// The zone its times are in.
    pub zone: String,
    pub last: String,
    pub next: String,
    /// How it went the last time, where that is kept.
    pub result: String,
}

/// One that was run.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Ran {
    pub name: String,
    pub started: String,
    pub ended: String,
    pub result: String,
    pub failed: bool,
    pub message: String,
}

/// What the database can do with them.
#[derive(Clone, Debug, Serialize)]
pub struct Abilities {
    pub cron: bool,
    pub once: bool,
    /// For `every`; the first is offered.
    pub units: &'static [&'static str],
    /// It may start at a moment.
    pub from: bool,
    pub comment: bool,
    /// What was run is kept.
    pub history: bool,
}

/// Those there are, or why there can be none.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Listing {
    pub schedules: Vec<Schedule>,
    /// `missing`: what makes them is not installed; `asleep`: it is
    /// switched off, and none runs.
    pub trouble: Option<&'static str>,
    /// The zone a new one's times are in, where it is told.
    pub zone: String,
}

pub fn abilities(kind: Kind) -> Option<Abilities> {
    Some(match kind {
        Kind::Postgres => Abilities {
            cron: true,
            once: false,
            units: &["second"],
            from: false,
            comment: false,
            history: true,
        },
        Kind::Mysql | Kind::Mariadb => Abilities {
            cron: false,
            once: true,
            units: &["day", "hour", "minute", "week", "month", "quarter", "year", "second"],
            from: true,
            comment: true,
            history: false,
        },
        _ => return None,
    })
}

fn kind_of(s: &dyn Session) -> Result<Kind, Failure> {
    let kind = s.caps().design.map(|d| d.kind);
    kind.filter(|k| abilities(*k).is_some())
        .ok_or_else(|| Failure::new("this database's schedules are not known here"))
}

/// The schedule `30 seconds` of `pg_cron`, or a cron line.
fn cron_or_seconds(text: &str) -> When {
    let mut words = text.split_whitespace();
    if let (Some(n), Some("second" | "seconds"), None) = (words.next(), words.next(), words.next())
        && let Ok(count) = n.parse()
    {
        return When::Every { count, unit: "second".into(), from: String::new() };
    }
    When::Cron { line: text.into() }
}

fn installed(s: &mut dyn Session) -> Result<bool, Failure> {
    Ok(texts(s, "SELECT count(*)::text FROM pg_extension WHERE extname = 'pg_cron'")?.concat() == ["1"])
}

/// Of the schema in use, or of the whole database where they have none.
pub fn list(s: &mut dyn Session) -> Result<Listing, Failure> {
    let kind = kind_of(s)?;
    if kind == Kind::Postgres {
        if !installed(s)? {
            return Ok(Listing { trouble: Some("missing"), ..Listing::default() });
        }
        let rows = texts(
            s,
            "SELECT j.jobid::text, coalesce(j.jobname, ''), j.schedule, j.command, j.active::text, \
               coalesce(r.start_time::text, ''), coalesce(r.status, ''), \
               coalesce(current_setting('cron.timezone', true), 'GMT') \
             FROM cron.job j LEFT JOIN LATERAL (SELECT d.start_time, d.status FROM cron.job_run_details d \
               WHERE d.jobid = j.jobid ORDER BY d.runid DESC LIMIT 1) r ON true \
             WHERE j.database = current_database() ORDER BY coalesce(j.jobname, ''), j.jobid",
        )?;
        let zone =
            texts(s, "SELECT coalesce(current_setting('cron.timezone', true), 'GMT')")?.concat().concat();
        let all = rows.into_iter().map(|r| {
            let [id, name, when, sql, on, last, result, zone] = r.try_into().unwrap_or_default();
            Schedule {
                name: if name.is_empty() { id.clone() } else { name },
                id,
                when: cron_or_seconds(&when),
                sql,
                on: on.starts_with('t'),
                state: String::new(),
                comment: String::new(),
                zone,
                last,
                next: String::new(),
                result,
            }
        });
        return Ok(Listing { schedules: all.collect(), trouble: None, zone });
    }
    // By months, or by seconds: of the units with two parts none is told.
    let next = "CASE WHEN STATUS <> 'ENABLED' THEN NULL WHEN EVENT_TYPE = 'ONE TIME' THEN EXECUTE_AT \
         WHEN STARTS > NOW() THEN STARTS \
         WHEN INTERVAL_FIELD IN ('MONTH', 'QUARTER', 'YEAR') THEN \
           STARTS + INTERVAL ((FLOOR(TIMESTAMPDIFF(MONTH, STARTS, NOW()) / (INTERVAL_VALUE * m)) + 1) * INTERVAL_VALUE * m) MONTH \
         WHEN n > 0 THEN STARTS + INTERVAL ((FLOOR(TIMESTAMPDIFF(SECOND, STARTS, NOW()) / (INTERVAL_VALUE * n)) + 1) * INTERVAL_VALUE * n) SECOND END";
    let rows = texts(
        s,
        &format!(
            "SELECT EVENT_NAME, EVENT_TYPE, COALESCE(INTERVAL_VALUE, ''), LOWER(COALESCE(INTERVAL_FIELD, '')), \
               COALESCE(CAST(STARTS AS CHAR), ''), COALESCE(CAST(EXECUTE_AT AS CHAR), ''), EVENT_DEFINITION, STATUS, \
               EVENT_COMMENT, TIME_ZONE, COALESCE(CAST(LAST_EXECUTED AS CHAR), ''), COALESCE(CAST(CAST({next} AS DATETIME) AS CHAR), '') \
             FROM (SELECT e.*, CASE INTERVAL_FIELD WHEN 'QUARTER' THEN 3 WHEN 'YEAR' THEN 12 ELSE 1 END m, \
                 CASE INTERVAL_FIELD WHEN 'SECOND' THEN 1 WHEN 'MINUTE' THEN 60 WHEN 'HOUR' THEN 3600 \
                   WHEN 'DAY' THEN 86400 WHEN 'WEEK' THEN 604800 ELSE 0 END n \
               FROM information_schema.EVENTS e WHERE EVENT_SCHEMA = DATABASE()) e ORDER BY EVENT_NAME"
        ),
    )?;
    let all = rows.into_iter().map(|r| {
        let [name, how, count, unit, from, at, sql, state, comment, zone, last, next] =
            r.try_into().unwrap_or_default();
        Schedule {
            id: name.clone(),
            name,
            when: if how == "ONE TIME" {
                When::Once { at }
            } else {
                When::Every { count: count.trim_matches('\'').parse().unwrap_or(0), unit, from }
            },
            sql,
            on: state == "ENABLED",
            state: if matches!(&*state, "ENABLED" | "DISABLED") { String::new() } else { state },
            comment,
            zone,
            last,
            next,
            result: String::new(),
        }
    });
    let mut schedules: Vec<Schedule> = all.collect();
    // MySQL tells the statement with its quotes and backslashes undone; as
    // it was written it stands only here.
    let syntax = s.caps().syntax;
    for e in schedules.iter_mut().filter(|e| e.sql.contains(['\'', '"', '\\'])) {
        let made = texts(s, &format!("SHOW CREATE EVENT {}", syntax.quoted(&e.id)))?;
        if let Some(body) = made.first().and_then(|r| r.get(3)).and_then(|t| body(t)) {
            e.sql = body.into();
        }
    }
    let awake = texts(s, "SELECT CAST(@@global.event_scheduler AS CHAR)")?.concat().concat();
    let trouble = (!matches!(&*awake, "ON" | "1")).then_some("asleep");
    Ok(Listing { schedules, trouble, zone: String::new() })
}

/// What stands after the `DO` of a `CREATE EVENT`: the first one that is not
/// in a name or a text.
fn body(made: &str) -> Option<&str> {
    let (mut quote, mut skip, mut before) = (None, false, ' ');
    for (i, c) in made.char_indices() {
        match quote {
            _ if skip => skip = false,
            Some(q) if c == '\\' && q != '`' => skip = true,
            Some(q) if c == q => quote = None,
            Some(_) => {}
            None if matches!(c, '\'' | '"' | '`') => quote = Some(c),
            None if before.is_whitespace() && made[i..].starts_with("DO ") => return Some(&made[i + 3..]),
            None => {}
        }
        before = c;
    }
    None
}

/// The newest first; of `id`, or of all.
pub fn history(s: &mut dyn Session, id: Option<&str>) -> Result<Vec<Ran>, Failure> {
    if kind_of(s)? != Kind::Postgres {
        return Err(Failure::new("this database keeps no list of what its schedules did"));
    }
    let one = match id {
        Some(id) => {
            format!("AND d.jobid = {}", id.parse::<i64>().map_err(|_| Failure::new("no such schedule"))?)
        }
        None => String::new(),
    };
    let rows = texts(
        s,
        &format!(
            "SELECT coalesce(j.jobname, d.jobid::text), coalesce(d.start_time::text, ''), coalesce(d.end_time::text, ''), \
               coalesce(d.status, ''), coalesce(d.return_message, '') \
             FROM cron.job_run_details d LEFT JOIN cron.job j ON j.jobid = d.jobid \
             WHERE d.database = current_database() {one} ORDER BY d.runid DESC LIMIT 200"
        ),
    )?;
    Ok(rows
        .into_iter()
        .map(|r| {
            let [name, started, ended, result, message] = r.try_into().unwrap_or_default();
            Ran { failed: result == "failed", name, started, ended, result, message }
        })
        .collect())
}

/// One as somebody wants it.
#[derive(Clone, Debug, Deserialize)]
pub struct Wanted {
    pub name: String,
    pub when: When,
    pub sql: String,
    pub on: bool,
    #[serde(default)]
    pub comment: String,
    /// The one there, to be changed.
    #[serde(default)]
    pub was: Option<Schedule>,
}

fn lit(kind: Kind, s: &str) -> String {
    let mut o = String::new();
    script::text(&mut o, kind, s);
    o
}

fn number(id: &str) -> Result<i64, String> {
    id.parse().map_err(|_| "no such schedule".into())
}

/// The statements that make it, or change the one that was.
pub fn made(kind: Kind, syntax: &Syntax, w: &Wanted) -> Result<Vec<String>, String> {
    let can = abilities(kind).ok_or("schedules are not made here")?;
    let name = w.name.trim();
    // A statement of its own, without the end that the client writes.
    let sql = w.sql.trim().trim_end_matches(';').trim_end();
    if name.is_empty() {
        return Err("it needs a name".into());
    }
    if sql.is_empty() {
        return Err("it needs a statement to run".into());
    }
    if let When::Every { count, unit, .. } = &w.when {
        if *count == 0 {
            return Err("it needs to be every one or more".into());
        }
        if !can.units.contains(&&**unit) {
            return Err(format!("{unit} is not known here"));
        }
    }
    if kind == Kind::Postgres {
        let when = match &w.when {
            When::Cron { line } => {
                next(line, "2000-01-01 00:00", 1)?;
                line.trim().to_owned()
            }
            When::Every { count: 1..=59, unit, .. } if unit == "second" => {
                let When::Every { count, .. } = w.when else { unreachable!() };
                format!("{count} seconds")
            }
            When::Every { .. } => return Err("from 1 to 59 seconds, or by a cron line".into()),
            When::Once { .. } => return Err("it runs again and again here, not once".into()),
        };
        let [n, when, text] = [name, &when, sql].map(|x| lit(kind, x));
        let on = |id: &str| format!("SELECT cron.alter_job({id}, active := {})", w.on);
        return Ok(match &w.was {
            Some(was) if was.name == name => {
                let id = number(&was.id)?;
                vec![format!(
                    "SELECT cron.alter_job({id}, schedule := {when}, command := {text}, active := {})",
                    w.on
                )]
            }
            // It cannot be given another name: it is made by that one.
            was => {
                let mut all = vec![format!("SELECT cron.schedule({n}, {when}, {text})")];
                if !w.on {
                    all.push(on(&format!(
                        "(SELECT jobid FROM cron.job WHERE jobname = {n} AND username = current_user)"
                    )));
                }
                if let Some(was) = was {
                    all.push(format!("SELECT cron.unschedule({})", number(&was.id)?));
                }
                all
            }
        });
    }
    let when = match &w.when {
        When::Cron { .. } => return Err("cron lines are not known here".into()),
        When::Every { count, unit, from } => {
            let starts = match from.trim() {
                "" => String::new(),
                from => format!(" STARTS {}", lit(kind, from)),
            };
            format!("EVERY {count} {}{starts}", unit.to_uppercase())
        }
        When::Once { at } if at.trim().is_empty() => return Err("it needs the moment it runs at".into()),
        When::Once { at } => format!("AT {}", lit(kind, at.trim())),
    };
    let (head, was) = match &w.was {
        Some(was) => (format!("ALTER EVENT {}", syntax.quoted(&was.id)), &*was.id),
        None => (format!("CREATE EVENT {}", syntax.quoted(name)), name),
    };
    // Kept when it is over, so that it can be seen and run again.
    let mut all = format!("{head}\nON SCHEDULE {when}\nON COMPLETION PRESERVE\n");
    if was != name {
        all += &format!("RENAME TO {}\n", syntax.quoted(name));
    }
    all += if w.on { "ENABLE\n" } else { "DISABLE\n" };
    if !w.comment.is_empty() || w.was.as_ref().is_some_and(|x| !x.comment.is_empty()) {
        all += &format!("COMMENT {}\n", lit(kind, &w.comment));
    }
    Ok(vec![format!("{all}DO {sql}")])
}

/// What to do with one.
#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "what", rename_all = "snake_case")]
pub enum Change {
    Make { wanted: Wanted },
    Switch { schedule: Schedule, on: bool },
    Drop { schedule: Schedule },
}

pub fn statements(kind: Kind, syntax: &Syntax, change: &Change) -> Result<Vec<String>, String> {
    match change {
        Change::Make { wanted } => made(kind, syntax, wanted),
        Change::Switch { schedule, on } => Ok(vec![switched(kind, syntax, schedule, *on)?]),
        Change::Drop { schedule } => Ok(vec![dropped(kind, syntax, schedule)?]),
    }
}

pub fn switched(kind: Kind, syntax: &Syntax, s: &Schedule, on: bool) -> Result<String, String> {
    Ok(match kind {
        Kind::Postgres => format!("SELECT cron.alter_job({}, active := {on})", number(&s.id)?),
        Kind::Mysql | Kind::Mariadb => {
            format!("ALTER EVENT {} {}", syntax.quoted(&s.id), if on { "ENABLE" } else { "DISABLE" })
        }
        _ => return Err("schedules are not switched here".into()),
    })
}

pub fn dropped(kind: Kind, syntax: &Syntax, s: &Schedule) -> Result<String, String> {
    Ok(match kind {
        Kind::Postgres => format!("SELECT cron.unschedule({})", number(&s.id)?),
        Kind::Mysql | Kind::Mariadb => format!("DROP EVENT {}", syntax.quoted(&s.id)),
        _ => return Err("schedules are not dropped here".into()),
    })
}

const MONTHS: [&str; 12] =
    ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];
const DAYS: [&str; 7] = ["sun", "mon", "tue", "wed", "thu", "fri", "sat"];

/// A field of a cron line as the values it allows.
fn field(text: &str, from: u32, to: u32, names: &[&str]) -> Result<Vec<bool>, String> {
    let wrong = || format!("{text} is not from {from} to {to}");
    let value = |v: &str| -> Result<u32, String> {
        if let Some(i) = names.iter().position(|n| v.eq_ignore_ascii_case(n)) {
            return Ok(u32::try_from(i).unwrap_or(0) + from);
        }
        v.parse().ok().filter(|n| (from..=to).contains(n)).ok_or_else(wrong)
    };
    let mut all = vec![false; to as usize + 1];
    for part in text.split(',') {
        let (range, step) = match part.split_once('/') {
            Some((r, s)) => (r, Some(s.parse::<u32>().ok().filter(|s| *s > 0).ok_or_else(wrong)?)),
            None => (part, None),
        };
        let (a, b) = match range.split_once('-') {
            _ if range == "*" => (from, to),
            Some((a, b)) => (value(a)?, value(b)?),
            None => (value(range)?, if step.is_some() { to } else { value(range)? }),
        };
        if a > b {
            return Err(wrong());
        }
        for i in (a..=b).step_by(step.unwrap_or(1) as usize) {
            all[i as usize] = true;
        }
    }
    Ok(all)
}

/// Days since 1970-01-01.
fn days(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let of_era = y.rem_euclid(400);
    let of_year = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    era * 146_097 + of_era * 365 + of_era / 4 - of_era / 100 + of_year - 719_468
}

fn date(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let (era, doe) = (z.div_euclid(146_097), z.rem_euclid(146_097));
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m, doy - (153 * mp + 2) / 5 + 1)
}

/// The next `most` moments a cron line runs at after `now`
/// (`2026-12-26 11:40`), by the clock of its own zone.
pub fn next(line: &str, now: &str, most: usize) -> Result<Vec<String>, String> {
    let line = match line.trim() {
        "@hourly" => "0 * * * *",
        "@daily" | "@midnight" => "0 0 * * *",
        "@weekly" => "0 0 * * 0",
        "@monthly" => "0 0 1 * *",
        "@yearly" | "@annually" => "0 0 1 1 *",
        other => other,
    };
    let parts: Vec<&str> = line.split_whitespace().collect();
    let [minute, hour, day, month, week] = parts[..] else {
        return Err("a cron line has five parts: minute, hour, day, month, day of the week".into());
    };
    let (minutes, hours) = (field(minute, 0, 59, &[])?, field(hour, 0, 23, &[])?);
    // `$` is pg_cron's last day of the month.
    let last = day == "$";
    let of_month = if last { vec![false; 32] } else { field(day, 1, 31, &[])? };
    let months = field(month, 1, 12, &MONTHS)?;
    let mut of_week = field(week, 0, 7, &DAYS)?;
    of_week[0] |= of_week[7];
    let n = |r: std::ops::Range<usize>| now.get(r).and_then(|x| x.parse::<i64>().ok()).ok_or("not a moment");
    let start = days(n(0..4)?, n(5..7)?, n(8..10)?);
    let already = n(11..13)? * 60 + n(14..16)?;
    let mut all = Vec::new();
    // Eight years: a leap day comes in them, round 2100 too.
    for d in start..start + 366 * 8 + 2 {
        let (y, m, dom) = date(d);
        if !months[usize::try_from(m).unwrap_or(0)] {
            continue;
        }
        let by_month = if last { date(d + 1).1 != m } else { of_month[usize::try_from(dom).unwrap_or(0)] };
        let by_week = of_week[usize::try_from((d + 4).rem_euclid(7)).unwrap_or(0)];
        // Both given: either is enough.
        let today = match (day.starts_with('*'), week.starts_with('*')) {
            (false, false) => by_month || by_week,
            _ => by_month && by_week,
        };
        if !today {
            continue;
        }
        for h in (0..24usize).filter(|h| hours[*h]) {
            for min in (0..60usize).filter(|x| minutes[*x]) {
                if d == start && i64::try_from(h * 60 + min).unwrap_or(0) <= already {
                    continue;
                }
                all.push(format!("{y:04}-{m:02}-{dom:02} {h:02}:{min:02}"));
                if all.len() >= most {
                    return Ok(all);
                }
            }
        }
    }
    if all.is_empty() { Err("there is no such day".into()) } else { Ok(all) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(line: &str, most: usize) -> Vec<String> {
        next(line, "2026-12-26 11:40", most).unwrap_or_else(|e| panic!("{line}: {e}")) // a Saturday
    }

    #[test]
    fn a_cron_line_says_when() {
        assert_eq!(at("*/15 * * * *", 3), ["2026-12-26 11:45", "2026-12-26 12:00", "2026-12-26 12:15"]);
        assert_eq!(at("40 11 * * *", 1), ["2026-12-27 11:40"]);
        assert_eq!(at("0 9 * * mon-fri", 2), ["2026-12-28 09:00", "2026-12-29 09:00"]);
        assert_eq!(at("0 0 1 * *", 2), ["2027-01-01 00:00", "2027-02-01 00:00"]);
        assert_eq!(at("0 0 * * 7", 1), at("0 0 * * 0", 1));
        assert_eq!(at("5/20 3 * jan *", 3), ["2027-01-01 03:05", "2027-01-01 03:25", "2027-01-01 03:45"]);
        assert_eq!(at("0 0 29 2 *", 1), ["2028-02-29 00:00"]);
        assert_eq!(at("0 6 $ 2 *", 1), ["2027-02-28 06:00"]);
        assert_eq!(at("@monthly", 1), ["2027-01-01 00:00"]);
        // The first of the month, and every Monday.
        assert_eq!(at("0 0 1 * 1", 2), ["2026-12-28 00:00", "2027-01-01 00:00"]);
        for wrong in [
            "* * * *",
            "60 * * * *",
            "* 24 * * *",
            "* * 0 * *",
            "* * * 13 *",
            "*/0 * * * *",
            "0 0 30 2 *",
            "5-1 * * * *",
            "a * * * *",
            "",
        ] {
            assert!(next(wrong, "2026-12-26 11:40", 1).is_err(), "{wrong}");
        }
    }

    #[test]
    fn an_event_is_read_as_it_was_written() {
        let made = r"CREATE DEFINER=`DO `@`%` EVENT `a DO b` ON SCHEDULE EVERY 1 DAY COMMENT 'it''s, DO \' DO ' DO SELECT 'DO it''s'";
        assert_eq!(body(made), Some("SELECT 'DO it''s'"));
        assert_eq!(body("CREATE EVENT x"), None);
    }

    #[test]
    fn days_and_dates_are_each_others_opposite() {
        for d in (-200_000..200_000).step_by(37) {
            let (y, m, dom) = date(d);
            assert_eq!(days(y, m, dom), d);
        }
        assert_eq!(date(0), (1970, 1, 1));
    }
}
