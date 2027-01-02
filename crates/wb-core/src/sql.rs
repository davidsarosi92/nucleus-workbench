// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! SQL as the editor needs it: tokens of a text that may be unfinished.

use std::ops::Range;

use serde::{Deserialize, Serialize};

/// Names that need no quotes, as the database keeps them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Plain {
    #[default]
    Lower,
    Upper,
    Any,
    /// None: a program that writes them takes no chances.
    Never,
}

/// Where databases write SQL differently; by itself nucleus's and
/// PostgreSQL's way.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct Syntax {
    /// Around a name: the opening and the closing one.
    pub quotes: String,
    pub plain: Plain,
    /// `\\'` is a quote inside a text.
    pub backslash: bool,
    /// `#` starts a comment.
    pub hash: bool,
    /// Procedures and blocks have semicolons inside: one ends at a line of
    /// its own with `/` or `GO`.
    pub blocks: bool,
    /// Days and times are texts, with no `DATE` or `TIMESTAMP` before them.
    pub text_dates: bool,
    /// Keywords not offered.
    pub lacks: Vec<String>,
}

impl Default for Syntax {
    fn default() -> Self {
        Self {
            quotes: "\"\"".into(),
            plain: Plain::Lower,
            backslash: false,
            hash: false,
            blocks: false,
            text_dates: false,
            lacks: Vec::new(),
        }
    }
}

/// And those of Oracle alone.
const ORACLE: &[&str] = &[
    "ACCESS",
    "ADD",
    "AUDIT",
    "CHAR",
    "CLUSTER",
    "COMMENT",
    "COMPRESS",
    "CONNECT",
    "DECIMAL",
    "EXCLUSIVE",
    "FLOAT",
    "IDENTIFIED",
    "IMMEDIATE",
    "INCREMENT",
    "INITIAL",
    "INTEGER",
    "LEVEL",
    "LOCK",
    "LONG",
    "MAXEXTENTS",
    "MINUS",
    "MODE",
    "MODIFY",
    "NOAUDIT",
    "NOCOMPRESS",
    "NOWAIT",
    "NUMBER",
    "OF",
    "OFFLINE",
    "ONLINE",
    "OPTION",
    "PCTFREE",
    "PRIOR",
    "PUBLIC",
    "RAW",
    "RENAME",
    "RESOURCE",
    "REVOKE",
    "ROW",
    "ROWID",
    "ROWNUM",
    "ROWS",
    "SESSION",
    "SHARE",
    "SIZE",
    "SMALLINT",
    "START",
    "SUCCESSFUL",
    "SYNONYM",
    "SYSDATE",
    "TO",
    "TRIGGER",
    "UID",
    "USER",
    "VALIDATE",
    "VARCHAR",
    "VARCHAR2",
    "VIEW",
    "WHENEVER",
];

/// Words that are no name without quotes, in one database or another.
const RESERVED: &[&str] = &[
    "ALL",
    "ALTER",
    "ANALYZE",
    "AND",
    "ANY",
    "AS",
    "ASC",
    "BETWEEN",
    "BY",
    "CASE",
    "CAST",
    "CHECK",
    "COLUMN",
    "CONSTRAINT",
    "CREATE",
    "CROSS",
    "CURRENT",
    "DATE",
    "DEFAULT",
    "DELETE",
    "DESC",
    "DISTINCT",
    "DROP",
    "ELSE",
    "END",
    "EXCEPT",
    "EXISTS",
    "FALSE",
    "FETCH",
    "FILE",
    "FOR",
    "FOREIGN",
    "FROM",
    "FULL",
    "GRANT",
    "GROUP",
    "GROUPS",
    "HAVING",
    "IN",
    "INDEX",
    "INNER",
    "INSERT",
    "INTERSECT",
    "INTERVAL",
    "INTO",
    "IS",
    "JOIN",
    "KEY",
    "KEYS",
    "LEFT",
    "LEVEL",
    "LIKE",
    "LIMIT",
    "NATURAL",
    "NOT",
    "NULL",
    "NUMBER",
    "OFFSET",
    "ON",
    "OPTION",
    "OR",
    "ORDER",
    "OUTER",
    "PRIMARY",
    "RANK",
    "REFERENCES",
    "RIGHT",
    "ROW",
    "ROWS",
    "SELECT",
    "SESSION",
    "SET",
    "SIZE",
    "SOME",
    "SYSTEM",
    "TABLE",
    "THEN",
    "TO",
    "TRIGGER",
    "TRUE",
    "UNION",
    "UNIQUE",
    "UPDATE",
    "USER",
    "USING",
    "VALUES",
    "VIEW",
    "WHEN",
    "WHERE",
    "WINDOW",
    "WITH",
];

impl Syntax {
    /// Always in quotes: exactly the name the catalog has.
    pub fn quoted(&self, name: &str) -> String {
        if let Some((schema, name)) = name.split_once(JOINT) {
            return format!("{}.{}", self.quoted(schema), self.quoted(name));
        }
        let mut q = self.quotes.chars();
        let open = q.next().unwrap_or('"');
        let close = q.next().unwrap_or(open);
        format!("{open}{}{close}", name.replace(close, &format!("{close}{close}")))
    }

    /// As a person would write it: in quotes only where they are needed.
    pub fn name(&self, name: &str) -> String {
        if let Some((schema, name)) = name.split_once(JOINT) {
            return self.path(schema, name);
        }
        let letter = |c: char| match self.plain {
            Plain::Lower => c.is_ascii_lowercase(),
            Plain::Upper => c.is_ascii_uppercase(),
            Plain::Any => c.is_ascii_alphabetic(),
            Plain::Never => false,
        };
        let plain = name
            .starts_with(|c| letter(c) || (c == '_' && matches!(self.plain, Plain::Lower | Plain::Any)))
            && name.chars().all(|c| letter(c) || c.is_ascii_digit() || c == '_')
            && !RESERVED.contains(&&*name.to_ascii_uppercase())
            && !(self.plain == Plain::Upper && ORACLE.contains(&name));
        if plain { name.into() } else { self.quoted(name) }
    }

    /// Takes over what a JDBC driver tells of how names are written: what goes
    /// around them, and whether plain ones are kept in small letters (1), in
    /// capitals (2) or as they are (3).
    pub(crate) fn as_told(&mut self, quote: &str, case: u8) {
        let quote = quote.trim();
        match quote {
            "`" | "\"" => self.quotes = quote.repeat(2),
            "[" | "[]" => self.quotes = "[]".into(),
            _ => {} // a space: it has none; the standard's then
        }
        // Those that quote as MySQL does escape as it does, too.
        self.backslash |= quote == "`";
        match case {
            1 => self.plain = Plain::Lower,
            2 => self.plain = Plain::Upper,
            3 => self.plain = Plain::Any,
            _ => {}
        }
    }

    pub fn path(&self, schema: &str, name: &str) -> String {
        if schema.is_empty() { self.name(name) } else { format!("{}.{}", self.name(schema), self.name(name)) }
    }
}

/// Between a schema and a name that go together as one: no database has it in
/// a name. Written as SQL it is the dot between the two.
pub const JOINT: char = '\u{1}';

/// The schema and the name of what may be joined; no schema: an empty one.
pub fn parted(name: &str) -> (&str, &str) {
    name.split_once(JOINT).unwrap_or(("", name))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Word,
    Quoted,
    Text,
    Number,
    Comment,
    /// `:name` or `$1`.
    Parameter,
    Symbol,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Token {
    pub kind: Kind,
    pub span: Range<usize>,
}

/// [`tokens_in`] nucleus's SQL.
pub fn tokens(sql: &str) -> Vec<Token> {
    tokens_in(sql, &Syntax::default())
}

/// The tokens of `sql`; an unclosed quote or comment runs to its end.
pub fn tokens_in(sql: &str, syntax: &Syntax) -> Vec<Token> {
    let brackets = syntax.quotes.starts_with('[');
    let b = sql.as_bytes();
    let word = |c: u8| c.is_ascii_alphanumeric() || c == b'_' || c >= 0x80;
    let find = |from: usize, what: &str| {
        sql.get(from..).and_then(|s| s.find(what)).map_or(b.len(), |i| from + i + what.len())
    };
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let start = i;
        let c = b[i];
        let kind = match c {
            _ if c.is_ascii_whitespace() => {
                i += 1;
                continue;
            }
            b'-' if b.get(i + 1) == Some(&b'-') => {
                i = find(i, "\n");
                Kind::Comment
            }
            b'#' if syntax.hash => {
                i = find(i, "\n");
                Kind::Comment
            }
            b'[' if brackets => {
                i = find(i, "]");
                Kind::Quoted
            }
            b'/' if b.get(i + 1) == Some(&b'*') => {
                let mut depth = 0;
                while i < b.len() {
                    if b[i..].starts_with(b"/*") {
                        depth += 1;
                        i += 2;
                    } else if b[i..].starts_with(b"*/") {
                        depth -= 1;
                        i += 2;
                        if depth == 0 {
                            break;
                        }
                    } else {
                        i += 1;
                    }
                }
                Kind::Comment
            }
            b'\'' | b'"' | b'`' => {
                // A doubled quote is two texts side by side: the same end.
                i += 1;
                while i < b.len() && b[i] != c {
                    i += if b[i] == b'\\' && syntax.backslash && c != b'`' { 2 } else { 1 };
                }
                i = (i + 1).min(b.len());
                if c == b'\'' { Kind::Text } else { Kind::Quoted }
            }
            b'$' => {
                let mut end = i + 1;
                while end < b.len() && word(b[end]) {
                    end += 1;
                }
                if b.get(end) == Some(&b'$') && !b.get(i + 1).is_some_and(u8::is_ascii_digit) {
                    let tag = &sql[i..=end];
                    i = find(end + 1, tag);
                    Kind::Text
                } else {
                    i = end;
                    Kind::Parameter
                }
            }
            b':' if b.get(i + 1).is_some_and(|&n| n.is_ascii_alphabetic() || n == b'_')
                // Not a cast, nor a part of an array: `a::text`, `a[1:n]`.
                && (i == 0 || !(word(b[i - 1]) || b":)]\"".contains(&b[i - 1]))) =>
            {
                i += 1;
                while i < b.len() && word(b[i]) {
                    i += 1;
                }
                Kind::Parameter
            }
            b'0'..=b'9' => {
                while i < b.len() && (word(b[i]) || b[i] == b'.') {
                    i += 1;
                }
                Kind::Number
            }
            _ if word(c) => {
                while i < b.len() && word(b[i]) {
                    i += 1;
                }
                Kind::Word
            }
            _ => {
                i += 1;
                Kind::Symbol
            }
        };
        out.push(Token { kind, span: start..i });
    }
    out
}

/// As many tell what a statement makes.
const WORDS: usize = 16;

/// Whether what starts with these words has semicolons inside.
fn is_block(words: &[&str]) -> bool {
    match words {
        ["DECLARE", ..] => true,
        ["BEGIN", next, ..] => !matches!(*next, ";" | "TRAN" | "TRANSACTION" | "WORK" | "ISOLATION" | "READ"),
        // Between them: `OR REPLACE`, `DEFINER = a@b`, `EDITIONABLE`.
        ["CREATE" | "ALTER", rest @ ..] => rest
            .iter()
            .find(|w| {
                matches!(
                    **w,
                    "PROCEDURE"
                        | "PROC"
                        | "FUNCTION"
                        | "TRIGGER"
                        | "PACKAGE"
                        | "TYPE"
                        | "EVENT"
                        | "TABLE"
                        | "VIEW"
                        | "INDEX"
                        | "USER"
                        | "ROLE"
                        | "SEQUENCE"
                        | "SCHEMA"
                        | "DATABASE"
                )
            })
            .is_some_and(|w| {
                !matches!(
                    *w,
                    "TABLE" | "VIEW" | "INDEX" | "USER" | "ROLE" | "SEQUENCE" | "SCHEMA" | "DATABASE"
                )
            }),
        _ => false,
    }
}

/// Whether a statement is a block, with statements inside.
pub fn block(sql: &str, syntax: &Syntax) -> bool {
    let words: Vec<String> = tokens_in(sql, syntax)
        .into_iter()
        .filter(|t| t.kind != Kind::Comment)
        .take(WORDS)
        .map(|t| sql[t.span].to_ascii_uppercase())
        .collect();
    is_block(&words.iter().map(|w| &w[..]).collect::<Vec<_>>())
}

/// [`statements_in`] nucleus's SQL.
pub fn statements(sql: &str) -> Vec<Range<usize>> {
    statements_in(sql, &Syntax::default())
}

/// The statements of a script, each without its semicolon (a block keeps
/// its own).
pub fn statements_in(sql: &str, syntax: &Syntax) -> Vec<Range<usize>> {
    if syntax.blocks {
        return with_blocks(sql, syntax);
    }
    let mut out = Vec::new();
    let mut current: Option<Range<usize>> = None;
    for t in tokens_in(sql, syntax) {
        if t.kind == Kind::Symbol && &sql[t.span.clone()] == ";" {
            out.extend(current.take());
        } else if t.kind != Kind::Comment {
            current = Some(current.map_or(t.span.start, |c| c.start)..t.span.end);
        }
    }
    out.extend(current);
    out
}

fn with_blocks(sql: &str, syntax: &Syntax) -> Vec<Range<usize>> {
    let all: Vec<_> = tokens_in(sql, syntax).into_iter().filter(|t| t.kind != Kind::Comment).collect();
    let text = |i: usize| all.get(i).map_or(String::new(), |t| sql[t.span.clone()].to_ascii_uppercase());
    // Alone on its line.
    let ends = |i: usize| {
        let s = &all[i].span;
        matches!(&*text(i), "/" | "GO")
            && sql[..s.start].rsplit('\n').next().is_some_and(|l| l.trim().is_empty())
            && sql[s.end..].split('\n').next().is_some_and(|l| l.trim().is_empty())
    };
    let mut out = Vec::new();
    let mut i = 0;
    while i < all.len() {
        if text(i) == ";" || ends(i) {
            i += 1;
            continue;
        }
        let words: Vec<String> = (i..i + WORDS).map(text).collect();
        let block = is_block(&words.iter().map(|w| &w[..]).collect::<Vec<_>>());
        let start = i;
        while i < all.len() && !ends(i) && (block || text(i) != ";") {
            i += 1;
        }
        out.push(all[start].span.start..all[i - 1].span.end);
    }
    out
}

/// The statement the caret is in, or just behind.
pub fn statement_at(sql: &str, caret: usize, syntax: &Syntax) -> Option<Range<usize>> {
    let all = statements_in(sql, syntax);
    all.iter()
        .find(|s| caret <= s.end)
        .filter(|s| caret >= s.start || !sql[caret..s.start].is_empty())
        .or(all.last())
        .cloned()
}

/// The first word, in capitals.
pub fn first_word(sql: &str) -> String {
    tokens(sql)
        .into_iter()
        .find(|t| t.kind == Kind::Word)
        .map(|t| sql[t.span].to_ascii_uppercase())
        .unwrap_or_default()
}

/// The statement as a log may keep it: texts that follow a word for a
/// secret are left out.
pub fn redacted(sql: &str) -> String {
    let all = tokens(sql);
    let secret = |t: &Token| {
        let w = sql[t.span.clone()].to_ascii_uppercase();
        matches!(t.kind, Kind::Word | Kind::Quoted)
            && ["PASSWORD", "SECRET", "IDENTIFIED", "TOKEN", "API_KEY", "PRIVATE_KEY"]
                .iter()
                .any(|s| w.contains(s))
    };
    let mut out = String::with_capacity(sql.len());
    let (mut at, mut hide) = (0, false);
    for t in &all {
        hide = (hide || secret(t)) && &sql[t.span.clone()] != ";";
        if hide && t.kind == Kind::Text {
            out.push_str(&sql[at..t.span.start]);
            out.push_str("'***'");
            at = t.span.end;
        }
    }
    out.push_str(&sql[at..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn split(sql: &str) -> Vec<&str> {
        statements(sql).into_iter().map(|r| &sql[r]).collect()
    }

    #[test]
    fn scripts() {
        assert_eq!(split("SELECT 1; SELECT 2 ;;"), ["SELECT 1", "SELECT 2"]);
        assert_eq!(split("SELECT ';', \"a;b\"; x"), ["SELECT ';', \"a;b\"", "x"]);
        assert_eq!(split("a -- ; no\n; b /* ; /* ; */ ; */ c"), ["a", "b /* ; /* ; */ ; */ c"]);
        assert_eq!(split("DO $x$ a; $$ b; $x$; c"), ["DO $x$ a; $$ b; $x$", "c"]);
        assert_eq!(split("SELECT 'it''s; ok'; é"), ["SELECT 'it''s; ok'", "é"]);
        assert_eq!(split("SELECT 'open; "), ["SELECT 'open; "]);
        assert!(split(" -- nothing\n").is_empty());
    }

    #[test]
    fn as_other_databases_write_it() {
        let my = Syntax {
            quotes: "``".into(),
            plain: Plain::Any,
            backslash: true,
            hash: true,
            ..Syntax::default()
        };
        let list = |sql: &str, s: &Syntax| {
            statements_in(sql, s).into_iter().map(|r| sql[r].to_string()).collect::<Vec<_>>()
        };
        assert_eq!(list("SELECT 'it\\'s; ok'; # no; no\nb", &my), ["SELECT 'it\\'s; ok'", "b"]);
        assert_eq!(
            (my.name("Orders"), my.name("order"), my.name("a`b")),
            ("Orders".into(), "`order`".into(), "`a``b`".into())
        );
        let ms = Syntax { quotes: "[]".into(), plain: Plain::Any, blocks: true, ..Syntax::default() };
        assert_eq!(
            list("SELECT [a;b]; SELECT 2\nGO\nBEGIN TRAN; COMMIT", &ms),
            ["SELECT [a;b]", "SELECT 2", "BEGIN TRAN", "COMMIT"]
        );
        assert_eq!(
            list("DECLARE @x int = 1; SELECT @x;\nGO\nSELECT 3", &ms),
            ["DECLARE @x int = 1; SELECT @x;", "SELECT 3"]
        );
        assert_eq!(ms.path("dbo", "a]b"), "dbo.[a]]b]");
        let ora = Syntax { plain: Plain::Upper, blocks: true, ..Syntax::default() };
        assert_eq!(
            list(
                "BEGIN a; b; END;\n/\nSELECT 4 / 2 FROM dual;\nCREATE OR REPLACE PROCEDURE p AS BEGIN a; END;",
                &ora
            ),
            ["BEGIN a; b; END;", "SELECT 4 / 2 FROM dual", "CREATE OR REPLACE PROCEDURE p AS BEGIN a; END;"]
        );
        assert_eq!((ora.name("ORDERS"), ora.name("orders")), ("ORDERS".into(), "\"orders\"".into()));
        assert_eq!(Syntax::default().name("user"), "\"user\"");
    }

    #[test]
    fn secrets_are_not_logged() {
        assert_eq!(
            redacted("SELECT 'a'; ALTER ROLE x PASSWORD 'p;w'; SELECT 'b'"),
            "SELECT 'a'; ALTER ROLE x PASSWORD '***'; SELECT 'b'"
        );
        assert_eq!(redacted("CREATE SECRET k VALUE $$abc$$"), "CREATE SECRET k VALUE '***'");
    }

    #[test]
    fn parameters_are_not_casts() {
        let sql = "a::int = :id AND b = $1";
        let p: Vec<_> =
            tokens(sql).into_iter().filter(|t| t.kind == Kind::Parameter).map(|t| &sql[t.span]).collect();
        assert_eq!(p, [":id", "$1"]);
    }

    #[test]
    fn the_caret_finds_its_statement() {
        let sql = "SELECT 1; SELECT 2";
        assert_eq!(&sql[statement_at(sql, 3, &Syntax::default()).unwrap()], "SELECT 1");
        assert_eq!(&sql[statement_at(sql, 12, &Syntax::default()).unwrap()], "SELECT 2");
        assert_eq!(&sql[statement_at(sql, 18, &Syntax::default()).unwrap()], "SELECT 2");
    }
}
