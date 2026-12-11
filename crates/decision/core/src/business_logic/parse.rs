//! Statement syntax: split a list item on top-level `;`, then read one statement.

use crate::expr::{Expr, Path, parse};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Op {
    Set,
    Add,
    Sub,
}

impl Op {
    pub(super) fn text(self) -> &'static str {
        match self {
            Op::Set => "=",
            Op::Add => "+=",
            Op::Sub => "-=",
        }
    }
}

pub(super) enum RawStmt {
    Assign { target: Path, op: Op, expr: Expr },
    Schedule { line: String, qty: Expr, lag: Expr },
}

const SHAPES: &str = "expected `name = expr`, `name += expr`, `name -= expr` or \
                      `line.schedule(qty, after: lag)`";

/// The statements of one list item: split on `;` outside parentheses, blanks dropped.
pub(super) fn split(item: &str) -> Vec<&str> {
    let (mut depth, mut start, mut out) = (0i32, 0, Vec::new());
    for (i, c) in item.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            ';' if depth == 0 => {
                out.push(item[start..i].trim());
                start = i + 1;
            }
            _ => {}
        }
    }
    out.push(item[start..].trim());
    out.retain(|s| !s.is_empty());
    out
}

/// Read one statement (already trimmed).
pub(super) fn statement(text: &str) -> Result<RawStmt, String> {
    let Some((at, op)) = assignment(text) else {
        return schedule(text);
    };
    let lhs = text[..at - usize::from(op != Op::Set)].trim();
    let target = name(lhs).ok_or_else(|| format!("`{lhs}` is not a name; {SHAPES}"))?;
    let expr = parse(&text[at + 1..]).map_err(|e| e.to_string())?;
    Ok(RawStmt::Assign { target, op, expr })
}

/// Byte offset of the first top-level `=` that is not part of `==`, `<=`, `>=` or `!=`.
fn assignment(text: &str) -> Option<(usize, Op)> {
    let b = text.as_bytes();
    let (mut depth, mut i) = (0i32, 0);
    while i < b.len() {
        match b[i] {
            b'(' => depth += 1,
            b')' => depth -= 1,
            b'=' if depth == 0 && b.get(i + 1) == Some(&b'=') => i += 1,
            b'=' if depth == 0 => match i.checked_sub(1).map(|p| b[p]) {
                Some(b'<' | b'>' | b'!') => {}
                Some(b'+') => return Some((i, Op::Add)),
                Some(b'-') => return Some((i, Op::Sub)),
                _ => return Some((i, Op::Set)),
            },
            _ => {}
        }
        i += 1;
    }
    None
}

fn ident(s: &str) -> bool {
    let mut c = s.chars();
    c.next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && c.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// `name` or `scope.name`.
fn name(s: &str) -> Option<Path> {
    match s.split_once('.') {
        None if ident(s) => Some(Path {
            scope: None,
            name: s.into(),
        }),
        Some((a, b)) if ident(a) && ident(b) => Some(Path {
            scope: Some(a.into()),
            name: b.into(),
        }),
        _ => None,
    }
}

/// `line.schedule(qty, after: lag)`.
fn schedule(text: &str) -> Result<RawStmt, String> {
    let (line, rest) = text.split_once(".schedule(").ok_or(SHAPES)?;
    let line = line.trim();
    let inner = rest.trim_end().strip_suffix(')').ok_or(SHAPES)?;
    if !ident(line) {
        return Err(format!("`{line}` is not a delay line name; {SHAPES}"));
    }
    let args = "schedule takes `(qty, after: lag)`";
    let (qty, lag) = split_pair(inner).ok_or(args)?;
    let lag = lag
        .trim()
        .strip_prefix("after")
        .and_then(|r| r.trim_start().strip_prefix(':'))
        .ok_or(args)?;
    Ok(RawStmt::Schedule {
        line: line.into(),
        qty: parse(qty).map_err(|e| e.to_string())?,
        lag: parse(lag).map_err(|e| e.to_string())?,
    })
}

/// Split on the one top-level comma; `None` unless there is exactly one.
fn split_pair(s: &str) -> Option<(&str, &str)> {
    let mut depth = 0i32;
    let mut commas = s.char_indices().filter(|&(_, c)| {
        depth += i32::from(c == '(') - i32::from(c == ')');
        c == ',' && depth == 0
    });
    let (at, _) = commas.next()?;
    commas.next().is_none().then(|| (&s[..at], &s[at + 1..]))
}
