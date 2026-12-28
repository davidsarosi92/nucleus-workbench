// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! A PL/pgSQL routine gone through step by step. Its run is recorded, not
//! held up: in a transaction that is undone at the end, the routine is made
//! to tell before each of its statements where it is and what its variables
//! hold. No lock waits for anybody who thinks, nothing is left behind, and
//! the steps can be gone through backwards too.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::Duration;

use arrow_array::{Array, RecordBatch};
use serde::{Deserialize, Serialize};

use crate::driver::{Failure, Flow, Session, Sink};
use crate::format;
use crate::objects::{self, Object};
use crate::routines::{self, Routine};
use crate::sort::Progress;
use crate::sql::{Kind as Word, Syntax, Token, statements_in, tokens_in};
use crate::store::{ColumnInfo, lock};

/// Steps that are kept: as many as nucleus tells of one statement.
const STEPS: usize = 10_000;
/// Routines that are gone through, the one asked for and those it calls.
const ROUTINES: usize = 20;
/// Letters of a value that are told.
const LETTERS: usize = 300;
/// Rows of the statement's own result.
const ROWS: usize = 50;
const FRAME: &str = "_wb_frame";
/// The savepoint a routine that cannot be replaced is undone to.
const POINT: &str = "wb_routine";

#[derive(Clone, Debug, Deserialize)]
pub struct Ask {
    pub object: Object,
    /// What makes it run.
    pub sql: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct Told {
    pub name: String,
    /// Its body: what the steps' places are places in.
    pub text: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Step {
    /// Which of the routines, and where in its body the statement is; in
    /// UTF-16's units when it leaves here, as the app counts them.
    pub routine: usize,
    pub from: usize,
    pub to: usize,
    /// How many are above it that wait for it.
    pub depth: usize,
    /// Which call of it: the steps of one belong together.
    pub call: usize,
    /// The variables in their order; no value: NULL.
    pub variables: Vec<(String, Option<String>)>,
    /// What the routine itself said since the step before.
    pub said: Vec<String>,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Run {
    pub routines: Vec<Told>,
    pub steps: Vec<Step>,
    /// It went on after the last step that is kept.
    pub more: bool,
    /// Said after the last step.
    pub said: Vec<String>,
    pub columns: Vec<String>,
    pub rows: Vec<Vec<Option<String>>>,
    pub failed: Option<Failed>,
    /// Those it calls that could not be gone through, and why.
    pub skipped: Vec<(String, String)>,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Failed {
    pub message: String,
    pub hint: Option<String>,
}

// ------------------------------------------------------------- the routine

/// Where something is told: before the statement at `at`.
#[derive(Clone, Debug, PartialEq)]
struct Point {
    at: usize,
    /// The statement's end, or its first line's.
    to: usize,
    variables: Vec<String>,
}

struct Reader<'a> {
    text: &'a str,
    tokens: Vec<Token>,
    i: usize,
    scope: Vec<String>,
    points: Vec<Point>,
    /// Where the outermost block's variables begin, and whether it has any.
    frame: Option<(usize, bool)>,
}

type Read<T> = Result<T, String>;

impl Reader<'_> {
    fn word(&self, i: usize) -> &str {
        self.tokens.get(i).map_or("", |t| &self.text[t.span.clone()])
    }

    fn is(&self, i: usize, word: &str) -> bool {
        self.tokens.get(i).is_some_and(|t| t.kind != Word::Quoted) && self.word(i).eq_ignore_ascii_case(word)
    }

    fn at(&self, i: usize) -> usize {
        self.tokens.get(i).map_or(self.text.len(), |t| t.span.start)
    }

    fn end(&self, i: usize) -> usize {
        self.tokens.get(i).map_or(self.text.len(), |t| t.span.end)
    }

    fn need(&mut self, word: &str) -> Read<()> {
        if self.is(self.i, word) {
            self.i += 1;
            return Ok(());
        }
        let line = self.text[..self.at(self.i)].matches('\n').count() + 1;
        Err(format!("{word} was expected in line {line} of its body"))
    }

    /// Goes to the first of `words` that belongs to nothing within, over it.
    fn until(&mut self, words: &[&str]) -> Read<usize> {
        let (mut round, mut cases) = (0, 0);
        while self.i < self.tokens.len() {
            let i = self.i;
            if round == 0 && cases == 0 && words.iter().any(|w| self.is(i, w)) {
                self.i += 1;
                return Ok(i);
            }
            match self.word(i) {
                "(" | "[" => round += 1,
                ")" | "]" => round -= 1,
                _ if self.is(i, "CASE") => cases += 1,
                _ if self.is(i, "END") && cases > 0 => cases -= 1,
                _ => {}
            }
            self.i += 1;
        }
        Err(format!("{} was expected before its body's end", words[0]))
    }

    /// `<<label>>`, however it was cut into tokens.
    fn label(&mut self) {
        let at = self.at(self.i);
        if self.text[at..].starts_with("<<")
            && let Some(n) = self.text[at..].find(">>")
        {
            while self.i < self.tokens.len() && self.at(self.i) < at + n + 2 {
                self.i += 1;
            }
        }
    }

    fn block(&mut self, outermost: bool) -> Read<()> {
        let known = self.scope.len();
        if self.is(self.i, "DECLARE") {
            self.i += 1;
            if outermost {
                self.frame = Some((self.end(self.i - 1), true));
            }
            while !self.is(self.i, "BEGIN") {
                if self.i >= self.tokens.len() {
                    return self.need("BEGIN");
                }
                if self.is(self.i, "DECLARE") {
                    self.i += 1;
                    continue;
                }
                // A cursor's own value is only its name.
                if !self.is(self.i + 1, "CURSOR")
                    && !(self.is(self.i + 1, "NO") || self.is(self.i + 1, "SCROLL"))
                {
                    self.scope.push(self.word(self.i).to_string());
                }
                self.until(&[";"])?;
            }
        } else if outermost {
            self.frame = Some((self.at(self.i), false));
        }
        self.need("BEGIN")?;
        self.statements(&["EXCEPTION", "END"])?;
        if self.is(self.i, "EXCEPTION") {
            if outermost {
                self.point(self.i, self.i);
            }
            self.i += 1;
            while self.is(self.i, "WHEN") {
                self.until(&["THEN"])?;
                self.scope.push("SQLERRM".into());
                self.statements(&["WHEN", "END"])?;
                self.scope.pop();
            }
        } else if outermost {
            self.point(self.i, self.i);
        }
        self.need("END")?;
        self.scope.truncate(known);
        Ok(())
    }

    fn point(&mut self, first: usize, last: usize) {
        let mut variables: Vec<String> = Vec::new();
        for v in &self.scope {
            if !variables.iter().any(|x| x.eq_ignore_ascii_case(v)) {
                variables.push(v.clone());
            }
        }
        self.points.push(Point { at: self.at(first), to: self.end(last), variables });
    }

    fn statements(&mut self, ends: &[&str]) -> Read<()> {
        while !ends.iter().any(|e| self.is(self.i, e)) {
            if self.i >= self.tokens.len() {
                return Err(format!("{} was expected before its body's end", ends[ends.len() - 1]));
            }
            self.statement()?;
        }
        Ok(())
    }

    fn statement(&mut self) -> Read<()> {
        let first = self.i;
        self.label();
        let i = self.i;
        let word = self.word(i).to_ascii_uppercase();
        let assigned = self.word(i + 1).starts_with(':') || self.word(i + 1) == "=";
        match &*word {
            ";" => self.i += 1,
            "DECLARE" | "BEGIN" if !assigned => {
                self.block(false)?;
                self.until(&[";"])?;
            }
            "IF" if !assigned => {
                let last = self.until(&["THEN"])?;
                self.point(first, last);
                self.statements(&["ELSIF", "ELSEIF", "ELSE", "END"])?;
                while self.is(self.i, "ELSIF") || self.is(self.i, "ELSEIF") {
                    self.until(&["THEN"])?;
                    self.statements(&["ELSIF", "ELSEIF", "ELSE", "END"])?;
                }
                if self.is(self.i, "ELSE") {
                    self.i += 1;
                    self.statements(&["END"])?;
                }
                self.until(&[";"])?;
            }
            "CASE" if !assigned => {
                self.i += 1;
                let when = self.until(&["WHEN"])?;
                self.point(first, when.max(i + 1) - 1);
                loop {
                    self.until(&["THEN"])?;
                    self.statements(&["WHEN", "ELSE", "END"])?;
                    if !self.is(self.i, "WHEN") {
                        break;
                    }
                    self.i += 1;
                }
                if self.is(self.i, "ELSE") {
                    self.i += 1;
                    self.statements(&["END"])?;
                }
                // `END CASE;`: the word opens nothing here.
                self.need("END")?;
                self.need("CASE")?;
                self.need(";")?;
            }
            "LOOP" | "WHILE" | "FOR" | "FOREACH" if !assigned => {
                let last = self.until(&["LOOP"])?;
                self.point(first, last);
                let known = self.scope.len();
                // `FOR i IN 1..10`: it is made by the loop.
                if word == "FOR" && self.is(i + 2, "IN") {
                    let head = &self.tokens[i + 3..last];
                    let from = head.first().map_or(0, |t| t.span.start);
                    let mut over = self.text[from..self.at(last)].to_string();
                    for t in head.iter().rev().filter(|t| matches!(t.kind, Word::Text | Word::Quoted)) {
                        over.replace_range(t.span.start - from..t.span.end - from, "");
                    }
                    if over.contains("..") {
                        self.scope.push(self.word(i + 1).to_string());
                    }
                }
                self.statements(&["END"])?;
                self.scope.truncate(known);
                self.until(&[";"])?;
            }
            _ => {
                let last = self.until(&[";"])?;
                // What the statement before did is asked for: nothing may
                // come between.
                if word != "GET" {
                    self.point(first, last);
                }
            }
        }
        Ok(())
    }
}

/// Where `body` can tell of itself.
fn points(body: &str, given: &[String], syntax: &Syntax) -> Read<(Vec<Point>, (usize, bool))> {
    // `#variable_conflict …` and the like are no statements.
    let mut from = 0;
    for line in body.split_inclusive('\n') {
        if !line.trim().is_empty() && !line.trim_start().starts_with('#') {
            break;
        }
        from += line.len();
    }
    let mut tokens = tokens_in(&body[from..], syntax);
    tokens.retain(|t| t.kind != Word::Comment);
    for t in &mut tokens {
        t.span = t.span.start + from..t.span.end + from;
    }
    let mut r = Reader { text: body, tokens, i: 0, scope: given.to_vec(), points: Vec::new(), frame: None };
    r.label();
    r.block(true)?;
    let frame = r.frame.ok_or("it has no block")?;
    Ok((r.points, frame))
}

/// The routine's text cut at its body: what is before, the body, what is
/// after. The quotes go with the body's sides.
fn cut(text: &str, syntax: &Syntax) -> Option<(usize, usize)> {
    let tokens = tokens_in(text, syntax);
    let i = tokens.windows(2).rposition(|w| {
        text[w[0].span.clone()].eq_ignore_ascii_case("AS")
            && w[1].kind == Word::Text
            && text[w[1].span.clone()].starts_with('$')
    })?;
    let body = tokens[i + 1].span.clone();
    let quote = text[body.start + 1..body.end].find('$')? + 2;
    (body.len() >= 2 * quote).then_some((body.start + quote, body.end - quote))
}

/// The text that makes the routine tell of itself, and where it does.
fn telling(
    text: &str,
    number: usize,
    mark: &str,
    given: &[String],
    syntax: &Syntax,
) -> Read<(String, Vec<Point>)> {
    let (from, to) = cut(text, syntax).ok_or("its text is not between dollars")?;
    let body = &text[from..to];
    let (points, (frame, declared)) = points(body, given, syntax)?;
    let mut puts: Vec<(usize, String)> = points
        .iter()
        .enumerate()
        .map(|(n, p)| {
            let values: Vec<String> =
                p.variables.iter().map(|v| format!("left(to_jsonb({v})::text, {LETTERS})")).collect();
            // A function takes a hundred at most.
            let lists: String =
                values.chunks(50).map(|c| format!(" || jsonb_build_array({})::text", c.join(", "))).collect();
            // On the statement's own line: errors go on naming the right one.
            (p.at, format!("RAISE NOTICE USING MESSAGE = '{mark}|{number}|{n}|' || {FRAME} || '|'{lists}; "))
        })
        .collect();
    let own = format!("{FRAME} text := random()::text;");
    puts.push((frame, if declared { format!(" {own}") } else { format!("DECLARE {own} ") }));
    puts.sort_by_key(|p| p.0);
    let mut out = text[..from].to_string();
    let mut at = 0;
    for (p, what) in puts {
        out.push_str(&body[at..p]);
        out.push_str(&what);
        at = p;
    }
    out.push_str(&body[at..]);
    out.push_str(&text[to..]);
    Ok((out, points))
}

/// A value as it was told: JSON, maybe cut short.
fn value(told: Option<String>) -> Option<String> {
    let told = told?;
    if let Ok(serde_json::Value::String(s)) = serde_json::from_str(&told) {
        return Some(s);
    }
    if told.chars().count() < LETTERS {
        return Some(told);
    }
    Some(format!("{}…", told.strip_prefix('"').unwrap_or(&told)))
}

/// Whether the call that is at this statement ends with it, unless it is
/// `name` that the statement calls.
fn ends(statement: &str, name: &str) -> bool {
    let tokens = tokens_in(statement, &Syntax::default());
    let word =
        |i: usize| tokens.get(i).map_or("", |t: &Token| &statement[t.span.clone()]).to_ascii_uppercase();
    match &*word(0) {
        "RETURN" => {
            !matches!(&*word(1), "NEXT" | "QUERY") && !speaks(statement, plain(name), &Syntax::default())
        }
        "END" => true,
        _ => false,
    }
}

/// What was told, as steps.
fn steps(said: Vec<String>, mark: &str, points: &[Vec<Point>], run: &mut Run) {
    // The calls that go on, by their frames.
    let mut stack: Vec<(String, usize, &str)> = Vec::new();
    let routines = std::mem::take(&mut run.routines);
    let mut calls = 0;
    for s in said {
        let told = s.strip_prefix(mark).and_then(|s| {
            let mut p = s.splitn(5, '|').skip(1);
            let (routine, n) = (p.next()?.parse::<usize>().ok()?, p.next()?.parse::<usize>().ok()?);
            let (frame, values) = (p.next()?, p.next()?);
            let point = points.get(routine)?.get(n)?;
            let lists = serde_json::Deserializer::from_str(values).into_iter::<Vec<Option<String>>>();
            let values: Vec<_> = lists.collect::<Result<Vec<_>, _>>().ok()?.into_iter().flatten().collect();
            Some((routine, point, frame.to_string(), values))
        });
        let Some((routine, point, frame, values)) = told else {
            run.said.push(s);
            continue;
        };
        match stack.iter().position(|(f, ..)| *f == frame) {
            Some(i) => stack.truncate(i + 1),
            None => {
                // One that has come to its end is not told of: the next
                // call is beside it, not within.
                while stack.last().is_some_and(|(.., at)| ends(at, &routines[routine].name)) {
                    stack.pop();
                }
                stack.push((frame, calls, ""));
                calls += 1;
            }
        }
        if let Some(top) = stack.last_mut() {
            top.2 = &routines[routine].text[point.at..point.to];
        }
        if run.steps.len() >= STEPS {
            run.more = true;
            continue;
        }
        run.steps.push(Step {
            routine,
            from: point.at,
            to: point.to,
            depth: stack.len() - 1,
            call: stack.last().map_or(0, |c| c.1),
            variables: point.variables.iter().cloned().zip(values.into_iter().map(value)).collect(),
            said: std::mem::take(&mut run.said),
        });
    }
    run.routines = routines;
}

// ----------------------------------------------------------------- the run

#[derive(Default)]
struct First {
    columns: Vec<String>,
    rows: Vec<Vec<Option<String>>>,
}

impl Sink for First {
    fn columns(&mut self, _: arrow_schema::SchemaRef, c: Vec<ColumnInfo>) -> Result<(), Failure> {
        self.columns = c.into_iter().map(|c| c.name).collect();
        Ok(())
    }

    // All of it is read: the routine may run for each of the rows.
    fn batch(&mut self, b: RecordBatch) -> Result<Flow, Failure> {
        for r in 0..b.num_rows() {
            if self.rows.len() >= ROWS {
                break;
            }
            let row = b.columns().iter().map(|a| {
                (!a.is_null(r)).then(|| {
                    let mut v = String::new();
                    format::cell(&mut v, a, r, 1000);
                    v
                })
            });
            self.rows.push(row.collect());
        }
        Ok(Flow::More)
    }
}

fn plain(name: &str) -> &str {
    name.split('(').next().unwrap_or(name).trim_matches('"')
}

/// Whether it can be gone through.
pub fn can(r: &Routine) -> bool {
    r.language.eq_ignore_ascii_case("plpgsql") && matches!(&*r.object.word, "FUNCTION" | "PROCEDURE")
}

fn speaks(text: &str, name: &str, syntax: &Syntax) -> bool {
    tokens_in(text, syntax).iter().any(|t| {
        let s = &text[t.span.clone()];
        match t.kind {
            Word::Word => s.eq_ignore_ascii_case(name),
            Word::Quoted => s.trim_matches('"') == name,
            // Its body, and SQL put together in a text.
            Word::Text => s.len() > 2 && s.to_lowercase().contains(&name.to_lowercase()),
            _ => false,
        }
    })
}

/// The names a routine knows beside those it declares.
fn given(r: &Routine) -> Vec<String> {
    let syntax = Syntax::default();
    let mut all: Vec<String> = r
        .args
        .iter()
        .enumerate()
        .map(|(i, a)| if a.name.is_empty() { format!("${}", i + 1) } else { syntax.name(&a.name) })
        .collect();
    if r.returns == "trigger" {
        all.extend(["TG_OP", "NEW", "OLD"].map(String::from));
    }
    all
}

/// Runs what is asked and records its steps. Nothing of it stays.
pub fn run(s: &mut dyn Session, ask: &Ask, p: &Progress) -> Result<Run, Failure> {
    let syntax = s.caps().syntax;
    let statements: Vec<String> =
        statements_in(&ask.sql, &syntax).into_iter().map(|r| ask.sql[r].trim().to_string()).collect();
    if statements.is_empty() {
        return Err(Failure::new("a statement that makes it run is needed"));
    }
    let ends = ["BEGIN", "START", "COMMIT", "END", "ROLLBACK", "ABORT", "SAVEPOINT", "RELEASE", "PREPARE"];
    let outer = |q: &str| ends.contains(&crate::sql::first_word(q).to_ascii_uppercase().as_str());
    if let Some(q) = statements.iter().find(|q| outer(q)) {
        return Err(Failure::new(format!(
            "it is run in a transaction that is undone, so it cannot have its own: {q}"
        )));
    }
    let all = routines::list(s)?;
    let first = all.iter().position(|r| r.object.word == ask.object.word && r.object.id == ask.object.id);
    let first = first.ok_or_else(|| Failure::new(format!("{} is not there any more", ask.object.name)))?;
    // A trigger is its function.
    let first = match &all[first].fires {
        Some(f) => all
            .iter()
            .position(|r| r.object.word == "FUNCTION" && plain(&r.object.name) == plain(&f.calls))
            .ok_or_else(|| Failure::new(format!("its function is elsewhere: {}", f.calls)))?,
        None => first,
    };
    if !can(&all[first]) {
        return Err(Failure::new("only what is written in PL/pgSQL can be gone through"));
    }

    // Those it calls, those they call, and the triggers of what they write.
    let mut wanted = vec![first];
    let mut texts: HashMap<usize, String> = HashMap::new();
    let mut run = Run::default();
    let mut at = 0;
    while at < wanted.len() {
        let i = wanted[at];
        at += 1;
        let text = match objects::definition(s, &all[i].object) {
            Ok(t) => t,
            Err(e) if at > 1 => {
                run.skipped.push((all[i].object.name.clone(), e.message));
                continue;
            }
            Err(e) => return Err(e),
        };
        let around = if at == 1 { format!("{text}\n{}", ask.sql) } else { text.clone() };
        for (j, r) in all.iter().enumerate() {
            let found = match &r.fires {
                Some(f) if r.on != Some(false) && speaks(&around, &r.object.table, &syntax) => all
                    .iter()
                    .position(|x| x.object.word == "FUNCTION" && plain(&x.object.name) == plain(&f.calls)),
                None if speaks(&around, plain(&r.object.name), &syntax) => Some(j),
                _ => None,
            };
            if let Some(j) = found.filter(|&j| can(&all[j]) && !wanted.contains(&j))
                && wanted.len() < ROUTINES
            {
                wanted.push(j);
            }
        }
        texts.insert(i, text);
    }

    // No text of the user's begins like it.
    let mark = format!(
        "wb{:x}",
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos())
    );
    let (stop, over) = (s.canceller(), AtomicBool::new(false));
    std::thread::scope(|scope| {
        scope.spawn(|| {
            while !over.load(Relaxed) {
                if p.stop.load(Relaxed)
                    && let Some(now) = stop.as_ref().and_then(|aim| aim())
                {
                    now();
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        });
        let r = recorded(s, &all, &wanted, &texts, &statements, &mark, &syntax, p, &mut run);
        // Whatever happened, nothing of it stays.
        let undone = exec(s, "ROLLBACK");
        over.store(true, Relaxed);
        r.and(undone)
    })?;
    let mut units: HashMap<(usize, usize), usize> = HashMap::new();
    for step in &mut run.steps {
        let text = &run.routines[step.routine].text;
        for at in [&mut step.from, &mut step.to] {
            *at = *units.entry((step.routine, *at)).or_insert_with(|| text[..*at].encode_utf16().count());
        }
    }
    Ok(run)
}

fn exec(s: &mut dyn Session, sql: &str) -> Result<(), Failure> {
    s.run(sql, &mut First::default()).map(|_| ())
}

#[allow(clippy::too_many_arguments)]
fn recorded(
    s: &mut dyn Session,
    all: &[Routine],
    wanted: &[usize],
    texts: &HashMap<usize, String>,
    statements: &[String],
    mark: &str,
    syntax: &Syntax,
    p: &Progress,
    run: &mut Run,
) -> Result<(), Failure> {
    exec(s, "BEGIN")?;
    exec(s, "SET LOCAL client_min_messages = notice")?;
    let mut points = Vec::new();
    for (k, i) in wanted.iter().enumerate() {
        let Some(text) = texts.get(i) else { continue };
        let name = &all[*i].object.name;
        lock(&p.note).clone_from(name);
        let r = telling(text, points.len(), mark, &given(&all[*i]), syntax).map_err(Failure::new).and_then(
            |(made, its)| {
                exec(s, &format!("SAVEPOINT {POINT}"))?;
                match exec(s, made.trim_end().trim_end_matches(';')) {
                    Ok(()) => Ok(its),
                    Err(e) => {
                        exec(s, &format!("ROLLBACK TO SAVEPOINT {POINT}"))?;
                        Err(e)
                    }
                }
            },
        );
        match r {
            Ok(its) => {
                points.push(its);
                let body = cut(text, syntax).map_or("", |(a, b)| &text[a..b]);
                run.routines.push(Told { name: name.clone(), text: body.into() });
            }
            // The one that was asked for has to tell.
            Err(e) if k == 0 || e.lost => return Err(e),
            Err(e) => run.skipped.push((name.clone(), e.message)),
        }
    }
    s.said();
    let mut said = Vec::new();
    for sql in statements {
        lock(&p.note).clone_from(sql);
        let mut out = First::default();
        let r = s.run(sql, &mut out);
        said.extend(s.said());
        (run.columns, run.rows) = (out.columns, out.rows);
        if let Err(e) = r {
            if e.lost {
                return Err(e);
            }
            run.failed = Some(Failed { message: e.message, hint: e.hint });
            break;
        }
    }
    // nucleus keeps as many and tells how many it dropped.
    run.more = said.len() >= STEPS;
    steps(said, mark, &points, run);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(body: &str, given: &[&str]) -> Vec<(String, String)> {
        let given: Vec<String> = given.iter().map(|s| (*s).into()).collect();
        let (all, _) = points(body, &given, &Syntax::default()).unwrap_or_else(|e| panic!("{e}: {body}"));
        all.into_iter()
            .map(|p| {
                (body[p.at..p.to].split_whitespace().collect::<Vec<_>>().join(" "), p.variables.join(" "))
            })
            .collect()
    }

    fn heads(body: &str) -> Vec<String> {
        at(body, &[]).into_iter().map(|p| p.0).collect()
    }

    #[test]
    fn where_it_tells() {
        let all = at(
            "#variable_conflict use_column\n<<outer>>\nDECLARE n int := 1; -- END;\n r record; c CURSOR FOR SELECT 1; \"Two\" text = 'x;y';\nBEGIN\n\
             IF n = CASE WHEN a THEN 1 ELSE 2 END THEN n := 2; ELSIF n > 3 THEN NULL; ELSE RETURN 1; END IF;\n\
             FOR i IN 1..n LOOP n := n + i; CONTINUE WHEN i = 2; END LOOP;\n\
             FOR r IN SELECT '1..2' LOOP n := 0; END LOOP;\n\
             DECLARE m int; BEGIN m := 1; EXCEPTION WHEN others THEN RAISE; END;\n\
             UPDATE t SET x = 1; GET DIAGNOSTICS n = ROW_COUNT;\n\
             CASE n WHEN 1 THEN n := 5; WHEN 2, 3 THEN NULL; ELSE n := 6; END CASE;\n\
             CASE WHEN n = 1 THEN NULL; END CASE;\n\
             <<again>> WHILE n > 0 LOOP n = n - 1; END LOOP again;\n\
             RETURN n;\nEND outer",
            &["a"],
        );
        let is = |head: &str, variables: &str| {
            let p = all.iter().find(|p| p.0 == head).unwrap_or_else(|| panic!("{head}: {all:#?}"));
            assert_eq!(p.1, variables, "{head}");
        };
        is("IF n = CASE WHEN a THEN 1 ELSE 2 END THEN", "a n r \"Two\"");
        is("n := n + i;", "a n r \"Two\" i");
        is("n := 0;", "a n r \"Two\"");
        is("m := 1;", "a n r \"Two\" m");
        is("RAISE;", "a n r \"Two\" m SQLERRM");
        is("CASE n", "a n r \"Two\"");
        is("CASE", "a n r \"Two\"");
        is("<<again>> WHILE n > 0 LOOP", "a n r \"Two\"");
        is("END", "a n r \"Two\"");
        assert!(!all.iter().any(|p| p.0.starts_with("GET")));
        assert_eq!(all.len(), 22, "{all:#?}");
    }

    #[test]
    fn small_ones() {
        assert_eq!(heads("BEGIN RETURN 1; END"), ["RETURN 1;", "END"]);
        assert_eq!(heads("begin end;"), ["end"]);
        assert_eq!(
            heads("BEGIN x := (SELECT 1); LOOP EXIT; END LOOP; END;"),
            ["x := (SELECT 1);", "LOOP", "EXIT;", "END"]
        );
        assert_eq!(
            heads("BEGIN NULL; EXCEPTION WHEN others THEN NULL; END"),
            ["NULL;", "EXCEPTION", "NULL;"]
        );
        for wrong in ["", "SELECT 1", "BEGIN", "BEGIN IF x THEN END", "BEGIN RETURN 1 END", "DECLARE x int;"]
        {
            assert!(points(wrong, &[], &Syntax::default()).is_err(), "{wrong}");
        }
    }

    #[test]
    fn its_text_goes_on_line_by_line() {
        let text = "CREATE OR REPLACE FUNCTION f(a int)\n RETURNS int LANGUAGE plpgsql\nAS $function$\nBEGIN\n  RETURN a;\nEND\n$function$;\n";
        let (made, points) = telling(text, 3, "wb1", &["a".into()], &Syntax::default()).unwrap();
        assert_eq!(made.lines().count(), text.lines().count());
        assert!(made.contains("DECLARE _wb_frame text := random()::text; BEGIN\n  RAISE NOTICE USING MESSAGE = 'wb1|3|0|' || _wb_frame || '|' || jsonb_build_array(left(to_jsonb(a)::text, 300))::text; RETURN a;\n"), "{made}");
        assert_eq!(&"\nBEGIN\n  RETURN a;\nEND\n"[points[0].at..points[0].to], "RETURN a;");
        assert!(
            telling("CREATE FUNCTION f() RETURNS int LANGUAGE c AS 'x'", 0, "w", &[], &Syntax::default())
                .is_err()
        );
    }

    #[test]
    fn calls_within_calls() {
        let p = |v: &[&str]| Point { at: 0, to: 1, variables: v.iter().map(|s| (*s).into()).collect() };
        let points = [vec![p(&["n"]), p(&[])]];
        let told = |name: &str| Told { name: name.into(), text: "x := g();".into() };
        let mut run = Run { routines: vec![told("f()")], ..Run::default() };
        let said = [
            "w|0|0|a|[\"1\"]",
            "w|0|0|b|[\"\\\"x|y\\\"\"]",
            "hello",
            "w|0|1|b|",
            "w|0|1|a|",
            "w|0|0|c|[null]",
            "w|9|0|c|",
            "bye",
        ];
        steps(said.map(String::from).to_vec(), "w", &points, &mut run);
        let told: Vec<_> = run.steps.iter().map(|s| (s.depth, s.call)).collect();
        assert_eq!(told, [(0, 0), (1, 1), (1, 1), (0, 0), (1, 2)]);
        assert_eq!(run.steps[1].variables, [("n".to_string(), Some("x|y".to_string()))]);
        assert_eq!(run.steps[4].variables, [("n".to_string(), None)]);
        assert_eq!(run.steps[2].said, ["hello"]);
        assert_eq!(run.said, ["w|9|0|c|", "bye"]);
        // One after another; one within what the other gives back.
        assert!(ends("RETURN 1;", "f(integer)") && ends("END", "f()") && ends("RETURN", "f"));
        assert!(
            !ends("RETURN n * f(n - 1);", "f(integer)")
                && !ends("RETURN NEXT;", "f")
                && !ends("x := 1;", "f")
        );
        assert_eq!(value(Some(format!("\"{}", "é".repeat(299)))).unwrap().chars().count(), 300);
    }
}
