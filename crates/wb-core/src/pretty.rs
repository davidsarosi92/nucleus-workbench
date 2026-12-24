// SPDX-FileCopyrightText: 2026 Dávid Sárosi
// SPDX-License-Identifier: AGPL-3.0-only

//! SQL laid out: a clause on a line while it fits, else its parts on lines
//! of their own. Only spaces and the case of keywords change; where that
//! cannot be told for sure, the statement stays as it was.

use crate::sql::{Kind, Syntax, Token, block, statements_in, tokens_in};

const WIDTH: usize = 88;

/// Written in capitals wherever they stand: none of them can be a name
/// without quotes.
const KEYWORDS: &[&str] = &[
    "ALL",
    "ALTER",
    "AND",
    "ANY",
    "AS",
    "ASC",
    "BETWEEN",
    "BY",
    "CASE",
    "CAST",
    "CHECK",
    "CONSTRAINT",
    "CREATE",
    "CROSS",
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
    "FOREIGN",
    "FROM",
    "FULL",
    "GROUP",
    "HAVING",
    "ILIKE",
    "IN",
    "INNER",
    "INSERT",
    "INTERSECT",
    "INTO",
    "IS",
    "JOIN",
    "LATERAL",
    "LEFT",
    "LIKE",
    "LIMIT",
    "NATURAL",
    "NOT",
    "NULL",
    "OFFSET",
    "ON",
    "OR",
    "ORDER",
    "OUTER",
    "OVER",
    "PRIMARY",
    "REFERENCES",
    "RETURNING",
    "RIGHT",
    "SELECT",
    "SET",
    "TABLE",
    "THEN",
    "TRUE",
    "UNION",
    "UNIQUE",
    "UPDATE",
    "USING",
    "VALUES",
    "WHEN",
    "WHERE",
    "WINDOW",
    "WITH",
];

/// What begins a line of its own, by its first words.
const CLAUSES: &[&[&str]] = &[
    &["SELECT"],
    &["FROM"],
    &["WHERE"],
    &["GROUP", "BY"],
    &["HAVING"],
    &["WINDOW"],
    &["ORDER", "BY"],
    &["LIMIT"],
    &["OFFSET"],
    &["FETCH", "FIRST"],
    &["FETCH", "NEXT"],
    &["UNION"],
    &["EXCEPT"],
    &["INTERSECT"],
    &["JOIN"],
    &["LEFT", "JOIN"],
    &["LEFT", "OUTER"],
    &["RIGHT", "JOIN"],
    &["RIGHT", "OUTER"],
    &["FULL", "JOIN"],
    &["FULL", "OUTER"],
    &["INNER", "JOIN"],
    &["CROSS", "JOIN"],
    &["NATURAL", "JOIN"],
    &["VALUES"],
    &["SET"],
    &["RETURNING"],
    &["INSERT", "INTO"],
    &["ON", "CONFLICT"],
    &["ON", "DUPLICATE"],
];

#[derive(Debug)]
enum Node {
    Word(String, Kind),
    Group(Vec<Node>),
}

impl Node {
    fn is(&self, w: &str) -> bool {
        matches!(self, Self::Word(s, Kind::Word | Kind::Symbol) if s == w)
    }
}

/// The nodes up to the closing parenthesis, or the end.
fn tree(sql: &str, tokens: &mut std::slice::Iter<Token>, inside: bool) -> Option<Vec<Node>> {
    let mut out: Vec<Node> = Vec::new();
    let mut end = 0;
    while let Some(t) = tokens.next() {
        let text = &sql[t.span.clone()];
        // `a.b`, `a::b`, `f(x)`, `x[1]`: what stood together stays so.
        let together = t.span.start == end && end > 0;
        end = t.span.end;
        match text {
            "(" => {
                let g = Node::Group(tree(sql, tokens, true)?);
                if !together {
                    out.push(g);
                    end = 0;
                    continue;
                }
                out.push(Node::Word(String::new(), Kind::Symbol));
                out.push(g);
                end = 0;
            }
            ")" if inside => return Some(out),
            ")" => return None,
            _ => {
                let upper = text.to_ascii_uppercase();
                let after_dot = matches!(out.last(), Some(Node::Word(s, _)) if s.ends_with('.'));
                let word = t.kind == Kind::Word && !after_dot && KEYWORDS.contains(&&*upper);
                let text = if word { upper } else { text.to_string() };
                match out.last_mut() {
                    Some(Node::Word(s, k))
                        if together
                            && !s.is_empty()
                            && *k != Kind::Comment
                            && t.kind != Kind::Comment
                            && !matches!(&*text, "," | ";")
                            && !s.ends_with(',') =>
                    {
                        s.push_str(&text);
                        *k = Kind::Quoted;
                    }
                    _ => out.push(Node::Word(text, t.kind)),
                }
            }
        }
    }
    (!inside).then_some(out)
}

/// On one line, unless a comment that ends one is in it.
fn flat(nodes: &[Node]) -> Option<String> {
    let mut out = String::new();
    let mut glue = true;
    for n in nodes {
        match n {
            // Nothing between what comes before and the parenthesis.
            Node::Word(s, Kind::Symbol) if s.is_empty() => {
                glue = true;
                continue;
            }
            Node::Word(s, Kind::Comment) if !s.starts_with("/*") || s.contains('\n') => return None,
            Node::Word(s, _) => {
                if !glue && s != "," && s != ";" {
                    out.push(' ');
                }
                out += s;
            }
            Node::Group(g) => {
                if !glue {
                    out.push(' ');
                }
                out += &format!("({})", flat(g)?);
            }
        }
        glue = false;
    }
    (!out.contains('\n')).then_some(out)
}

fn starts(nodes: &[Node]) -> bool {
    CLAUSES.iter().any(|c| c.iter().enumerate().all(|(i, w)| nodes.get(i).is_some_and(|n| n.is(w))))
}

/// The clauses, each with the words that begin it; what stands before the
/// first is one too.
fn clauses(nodes: &[Node]) -> Vec<&[Node]> {
    let mut cuts = vec![0];
    let mut i = 1;
    while i < nodes.len() {
        let between = |a: &str, b: &str| nodes[i - 1].is(a) && nodes[i].is(b);
        // `DELETE FROM`, `DISTINCT FROM`, `UPDATE SET` after `DO`.
        let part = between("DELETE", "FROM") || between("DISTINCT", "FROM") || between("UPDATE", "SET");
        if !part && starts(&nodes[i..]) {
            cuts.push(i);
            // `LEFT JOIN` begins once.
            while i + 1 < nodes.len()
                && !nodes[i].is("JOIN")
                && ["JOIN", "OUTER"].iter().any(|w| nodes[i + 1].is(w))
            {
                i += 1;
            }
        }
        i += 1;
    }
    cuts.push(nodes.len());
    cuts.windows(2).map(|w| &nodes[w[0]..w[1]]).collect()
}

/// Between commas, and before `AND` and `OR` but not that of a `BETWEEN`.
fn parts(nodes: &[Node], list: bool) -> Vec<&[Node]> {
    let (mut out, mut from, mut between, mut cases) = (Vec::new(), 0, false, 0);
    for (i, n) in nodes.iter().enumerate() {
        between |= n.is("BETWEEN");
        cases += i32::from(n.is("CASE")) - i32::from(n.is("END"));
        if list && n.is(",") {
            out.push(&nodes[from..=i]);
            from = i + 1;
        } else if !list
            && cases == 0
            && (n.is("AND") || n.is("OR"))
            && !(std::mem::take(&mut between) && n.is("AND"))
            && i > from
        {
            out.push(&nodes[from..i]);
            from = i;
        }
    }
    out.push(&nodes[from..]);
    out.retain(|p| !p.is_empty());
    out
}

struct Writer {
    out: String,
}

impl Writer {
    fn line(&mut self, indent: usize) {
        while self.out.ends_with(' ') {
            self.out.pop();
        }
        if !self.out.is_empty() && !self.out.ends_with('\n') {
            self.out.push('\n');
        }
        self.out.extend(std::iter::repeat_n(' ', indent));
    }

    fn column(&self) -> usize {
        let from = self.out.rfind('\n').map_or(0, |i| i + 1);
        self.out[from..].chars().count()
    }

    /// A statement or a query in parentheses.
    fn query(&mut self, nodes: &[Node], indent: usize) {
        if let Some(f) = flat(nodes)
            && self.column() + f.chars().count() <= WIDTH
            && clauses(nodes).len() <= 3
        {
            self.out += &f;
            return;
        }
        for (i, c) in clauses(nodes).into_iter().enumerate() {
            if i > 0 {
                self.line(indent);
            }
            self.clause(c, indent);
        }
    }

    fn clause(&mut self, nodes: &[Node], indent: usize) {
        if let Some(f) = flat(nodes)
            && self.column() + f.chars().count() <= WIDTH
        {
            self.out += &f;
            return;
        }
        let head = CLAUSES
            .iter()
            .filter(|c| c.iter().enumerate().all(|(i, w)| nodes.get(i).is_some_and(|n| n.is(w))))
            .map(|c| c.len())
            .max()
            .unwrap_or(0);
        let head = head + usize::from(nodes.get(head).is_some_and(|n| n.is("DISTINCT") || n.is("JOIN")));
        let (first, rest) = nodes.split_at(head);
        let list = !["WHERE", "HAVING"].iter().any(|w| nodes[0].is(w)) && !first.iter().any(|n| n.is("JOIN"));
        let all = parts(rest, list);
        if head == 0 || all.len() < 2 {
            self.words(nodes, indent);
            return;
        }
        self.words(first, indent);
        for p in all {
            self.line(indent + 2);
            self.words(p, indent + 2);
        }
    }

    /// As they come; parentheses that do not fit are opened.
    fn words(&mut self, nodes: &[Node], indent: usize) {
        let mut glue = true;
        for n in nodes {
            match n {
                Node::Word(s, Kind::Symbol) if s.is_empty() => {
                    glue = true;
                    continue;
                }
                Node::Word(s, k) => {
                    if !glue && s != "," && s != ";" && self.column() > indent {
                        self.out.push(' ');
                    }
                    self.out += s.trim_end();
                    if *k == Kind::Comment && !s.starts_with("/*") {
                        self.line(indent);
                        glue = true;
                        continue;
                    }
                }
                Node::Group(g) => {
                    if !glue {
                        self.out.push(' ');
                    }
                    self.group(g, indent);
                }
            }
            glue = false;
        }
    }

    fn group(&mut self, g: &[Node], indent: usize) {
        if let Some(f) = flat(g)
            && self.column() + f.chars().count() + 2 <= WIDTH
            && !(g.first().is_some_and(|n| n.is("SELECT") || n.is("WITH")) && clauses(g).len() > 3)
        {
            self.out += &format!("({f})");
            return;
        }
        self.out.push('(');
        self.line(indent + 2);
        if g.iter().any(|n| n.is("SELECT") || n.is("VALUES")) {
            self.query(g, indent + 2);
        } else {
            let commas = g.iter().any(|n| n.is(","));
            for (i, p) in parts(g, commas).into_iter().enumerate() {
                if i > 0 {
                    self.line(indent + 2);
                }
                self.words(p, indent + 2);
            }
        }
        self.line(indent);
        self.out.push(')');
    }
}

/// Everything but spaces and case.
fn essence(sql: &str, syntax: &Syntax) -> Vec<String> {
    tokens_in(sql, syntax)
        .into_iter()
        .map(|t| {
            let s = sql[t.span].trim_end();
            if t.kind == Kind::Word { s.to_ascii_uppercase() } else { s.into() }
        })
        .collect()
}

fn one(sql: &str, syntax: &Syntax) -> Option<String> {
    let tokens = tokens_in(sql, syntax);
    let nodes = tree(sql, &mut tokens.iter(), false)?;
    let mut w = Writer { out: String::new() };
    w.query(&nodes, 0);
    let out: Vec<&str> = w.out.lines().map(str::trim_end).collect();
    // A text over several lines must not lose its spaces.
    let out = if sql.lines().count() > 1 && tokens.iter().any(|t| sql[t.span.clone()].contains('\n')) {
        w.out.trim_end().to_string()
    } else {
        out.join("\n").trim_end().to_string()
    };
    (essence(&out, syntax) == essence(sql, syntax)).then_some(out)
}

/// Lays out each statement of a script; what is between them stays.
pub fn format(sql: &str, syntax: &Syntax) -> String {
    let (mut out, mut at) = (String::with_capacity(sql.len()), 0);
    for s in statements_in(sql, syntax) {
        out += &sql[at..s.start];
        let text = &sql[s.clone()];
        let program = block(text, syntax) || text.contains('$') && text.contains("$$");
        out += &if program { None } else { one(text, syntax) }.unwrap_or_else(|| text.into());
        at = s.end;
    }
    out + &sql[at..]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(sql: &str) -> String {
        let once = format(sql, &Syntax::default());
        assert_eq!(format(&once, &Syntax::default()), once, "again the same");
        once
    }

    #[test]
    fn short_ones_stay_on_a_line() {
        assert_eq!(f("select  *  from t where a=1"), "SELECT * FROM t WHERE a=1");
        assert_eq!(
            f("select count( * ),a.b::text from t;select 1"),
            "SELECT count(*), a.b::text FROM t;SELECT 1"
        );
        assert_eq!(f("update t set a = 1"), "UPDATE t SET a = 1");
    }

    #[test]
    fn long_ones_are_laid_out() {
        let sql = "select c.name, count(*) as orders, sum(l.price * l.quantity) as total from customers c \
                   left join orders o on o.customer_id = c.id and o.state <> 'cancelled' \
                   join order_lines l on l.order_id = o.id where c.city in ('Pécs', 'Szeged') and \
                   o.at between '2026-01-01' and '2026-12-31' and exists (select 1 from products p where p.id = l.product_id and p.price > 100 and p.name like '%select from%') \
                   group by c.name order by total desc limit 10";
        assert_eq!(
            f(sql),
            "SELECT c.name, count(*) AS orders, sum(l.price * l.quantity) AS total
FROM customers c
LEFT JOIN orders o ON o.customer_id = c.id AND o.state <> 'cancelled'
JOIN order_lines l ON l.order_id = o.id
WHERE
  c.city IN ('Pécs', 'Szeged')
  AND o.at BETWEEN '2026-01-01' AND '2026-12-31'
  AND EXISTS (
    SELECT 1
    FROM products p
    WHERE p.id = l.product_id AND p.price > 100 AND p.name LIKE '%select from%'
  )
GROUP BY c.name
ORDER BY total DESC
LIMIT 10"
        );
    }

    #[test]
    fn nothing_is_lost() {
        let sql = "select a -- the first\n, b /* two\n lines */ from t where x = 'a\n   b' and y = $1";
        let out = f(sql);
        assert!(out.contains("-- the first\n") && out.contains("'a\n   b'"), "{out}");
        for odd in ["select (", "select a))", "'open", "", "-- only\n", "DO $$ begin  x; end $$"] {
            assert_eq!(f(odd), odd);
        }
        let my = Syntax { backslash: true, blocks: true, ..Syntax::default() };
        let p = "CREATE PROCEDURE p()\nBEGIN\n  select   1;\nEND\n/\nselect   2";
        assert_eq!(format(p, &my), "CREATE PROCEDURE p()\nBEGIN\n  select   1;\nEND\n/\nSELECT 2");
    }
}
