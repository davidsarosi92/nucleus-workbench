// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! SQL as the editor needs it: tokens of a text that may be unfinished.

use std::ops::Range;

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

/// The tokens of `sql`; an unclosed quote or comment runs to its end.
pub fn tokens(sql: &str) -> Vec<Token> {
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
                    i += 1;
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
                && (i == 0 || b[i - 1] != b':') =>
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

/// The statements of a script, each without its semicolon.
pub fn statements(sql: &str) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut current: Option<Range<usize>> = None;
    for t in tokens(sql) {
        if t.kind == Kind::Symbol && &sql[t.span.clone()] == ";" {
            out.extend(current.take());
        } else if t.kind != Kind::Comment {
            current = Some(current.map_or(t.span.start, |c| c.start)..t.span.end);
        }
    }
    out.extend(current);
    out
}

/// The statement the caret is in, or just behind.
pub fn statement_at(sql: &str, caret: usize) -> Option<Range<usize>> {
    let all = statements(sql);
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
        assert_eq!(&sql[statement_at(sql, 3).unwrap()], "SELECT 1");
        assert_eq!(&sql[statement_at(sql, 12).unwrap()], "SELECT 2");
        assert_eq!(&sql[statement_at(sql, 18).unwrap()], "SELECT 2");
    }
}
