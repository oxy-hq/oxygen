//! Shared helpers for the guards that read Rust source text: walk the
//! production sources under `crates/`, drop a file's test modules,
//! strip comments, and pull out string literals.

use std::fs;
use std::ops::Range;
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;

/// A top-level `#[cfg(test)] mod … {`, where a test module's block opens.
static TEST_MODULE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^#\[cfg\(test\)\]\s*\n(pub(\([^)]*\))?\s+)?mod\s+\w+\s*\{")
        .expect("valid regex")
});

/// The file without its top-level `#[cfg(test)] mod … { … }` blocks.
///
/// Each block is removed by matching its braces, never by cutting the file at
/// the first one: a test module can sit mid-file with production code after it
/// (`agentic/core/src/connector.rs` holds its trait below its tests), and a cut
/// would hide that code from every guard reading this.
pub(super) fn production_code(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(m) = TEST_MODULE.find(rest) {
        out.push_str(&rest[..m.start()]);
        let body = &rest[m.end()..];
        rest = match block_end(body) {
            Some(n) => &body[n..],
            None => "",
        };
    }
    out.push_str(rest);
    out
}

/// The byte offset just past the `}` closing a block whose `{` came before
/// `s`. Braces inside strings, raw strings, char literals and comments do not
/// count.
fn block_end(s: &str) -> Option<usize> {
    let c: Vec<char> = s.chars().collect();
    let mut depth = 1usize;
    for t in lex(&c).into_iter().filter(|t| t.kind == Kind::Code) {
        match c[t.span.start] {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(byte_offset(s, t.span.end));
                }
            }
            _ => {}
        }
    }
    None
}

fn byte_offset(s: &str, chars: usize) -> usize {
    s.char_indices().nth(chars).map_or(s.len(), |(b, _)| b)
}

/// The contents of every string literal in Rust source: `"…"`, `b"…"` and raw
/// `r#"…"#`, skipping comments and char literals. A `\` line continuation
/// becomes one space, so `PRIMARY \` / `KEY` across lines still reads as one
/// phrase.
pub(super) fn string_literals(code: &str) -> Vec<String> {
    let c: Vec<char> = code.chars().collect();
    lex(&c)
        .into_iter()
        .filter_map(|t| match t.kind {
            Kind::Str => Some(join_continuations(&c[t.body])),
            Kind::RawStr => Some(c[t.body].iter().collect()),
            _ => None,
        })
        .collect()
}

/// A string literal's body with each `\`-newline continuation, and the
/// indentation after it, read as one space. Other escapes are kept as written.
fn join_continuations(s: &[char]) -> String {
    let mut out = String::with_capacity(s.len());
    let mut k = 0;
    while k < s.len() {
        if s[k] == '\\' && s.get(k + 1) == Some(&'\n') {
            k += 2;
            k += s[k..].iter().take_while(|ch| ch.is_whitespace()).count();
            out.push(' ');
            continue;
        }
        let step = if s[k] == '\\' { 2 } else { 1 };
        out.extend(&s[k..(k + step).min(s.len())]);
        k += step;
    }
    out
}

/// Code without `//` and `/* */` comments, with strings left exactly as they
/// are. String-aware on purpose: a line-based strip reads the `/*` in a string
/// such as `"/*oxy.app=…"` as a comment opening and drops everything up to the
/// next `*/`, hiding real code from the guard. A block comment keeps its line
/// breaks, so line numbers still match the file.
pub(super) fn strip_comments(code: &str) -> String {
    let c: Vec<char> = code.chars().collect();
    let mut out = String::with_capacity(code.len());
    for t in lex(&c) {
        match t.kind {
            Kind::LineComment => {}
            Kind::BlockComment => out.extend(c[t.span].iter().filter(|ch| **ch == '\n')),
            _ => out.extend(&c[t.span]),
        }
    }
    out
}

/// What a stretch of Rust source is. `Code` is always one character.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Code,
    LineComment,
    BlockComment,
    Str,
    RawStr,
    Char,
}

/// One token, as character indices: `span` is all of it, `body` a string's
/// contents between its quotes (for anything else, the same as `span`).
struct Tok {
    kind: Kind,
    span: Range<usize>,
    body: Range<usize>,
}

fn tok(kind: Kind, start: usize, end: usize) -> Tok {
    Tok {
        kind,
        span: start..end,
        body: start..end,
    }
}

/// The one lexer every reader here shares, so none of them can disagree about
/// where a string or a comment ends. It knows only what these guards need:
/// comments, strings, raw strings and char literals (a lifetime is code).
fn lex(c: &[char]) -> Vec<Tok> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < c.len() {
        let t = token_at(c, i);
        i = t.span.end.max(i + 1);
        out.push(t);
    }
    out
}

fn token_at(c: &[char], i: usize) -> Tok {
    let at = |k: usize| c.get(k).copied();
    match (c[i], at(i + 1)) {
        ('/', Some('/')) => tok(Kind::LineComment, i, line_end(c, i)),
        ('/', Some('*')) => tok(Kind::BlockComment, i, block_comment_end(c, i)),
        ('\'', _) if at(i + 2) == Some('\'') => tok(Kind::Char, i, i + 3),
        ('\'', Some('\\')) if at(i + 3) == Some('\'') => tok(Kind::Char, i, i + 4),
        ('r', Some('"' | '#')) if !ident_char_before(c, i) => {
            raw_str(c, i).unwrap_or_else(|| tok(Kind::Code, i, i + 1))
        }
        ('"', _) => quoted_str(c, i),
        _ => tok(Kind::Code, i, i + 1),
    }
}

fn ident_char_before(c: &[char], i: usize) -> bool {
    i > 0 && (c[i - 1].is_alphanumeric() || c[i - 1] == '_')
}

/// A `//` comment runs to the line break, which stays code.
fn line_end(c: &[char], i: usize) -> usize {
    c[i..]
        .iter()
        .position(|ch| *ch == '\n')
        .map_or(c.len(), |n| i + n)
}

fn block_comment_end(c: &[char], i: usize) -> usize {
    (i + 2..c.len().saturating_sub(1))
        .find(|k| c[*k] == '*' && c[*k + 1] == '/')
        .map_or(c.len(), |k| k + 2)
}

fn quoted_str(c: &[char], i: usize) -> Tok {
    let mut k = i + 1;
    while k < c.len() && c[k] != '"' {
        k += if c[k] == '\\' { 2 } else { 1 };
    }
    Tok {
        kind: Kind::Str,
        span: i..(k + 1).min(c.len()),
        body: i + 1..k.min(c.len()),
    }
}

/// `r"…"` or `r#"…"#`; `None` for a raw identifier such as `r#type`.
fn raw_str(c: &[char], i: usize) -> Option<Tok> {
    let hashes = c[i + 1..].iter().take_while(|ch| **ch == '#').count();
    let open = i + 1 + hashes;
    if c.get(open) != Some(&'"') {
        return None;
    }
    let closes = |k: &usize| c[*k] == '"' && (0..hashes).all(|h| c.get(k + 1 + h) == Some(&'#'));
    let close = (open + 1..c.len()).find(closes).unwrap_or(c.len());
    Some(Tok {
        kind: Kind::RawStr,
        span: i..(close + 1 + hashes).min(c.len()),
        body: open + 1..close,
    })
}

/// The argument text of every call to `callee` in `code`: what sits between
/// `callee(` and its matching `)`. `callee` matches as a whole path segment
/// (`execute` does not match `execute_unprepared`, nor `pre_execute`), and
/// parentheses inside strings and comments do not count.
pub(super) fn call_args(code: &str, callee: &str) -> Vec<String> {
    let c: Vec<char> = code.chars().collect();
    let name: Vec<char> = callee.chars().collect();
    let toks = lex(&c);
    let mut out = Vec::new();
    for (n, t) in toks.iter().enumerate() {
        let at = t.span.start;
        let open = at + name.len();
        if t.kind != Kind::Code
            || !c[at..].starts_with(&name)
            || c.get(open) != Some(&'(')
            || ident_char_before(&c, at)
        {
            continue;
        }
        if let Some(close) = matching_paren(&c, &toks[n..], open) {
            out.push(c[open + 1..close].iter().collect());
        }
    }
    out
}

/// The index of the `)` closing the `(` at `open`, reading `toks` (which
/// start at or before it) so that only code parentheses count.
fn matching_paren(c: &[char], toks: &[Tok], open: usize) -> Option<usize> {
    let mut depth = 0usize;
    for t in toks
        .iter()
        .filter(|t| t.kind == Kind::Code && t.span.start >= open)
    {
        match c[t.span.start] {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(t.span.start);
                }
            }
            _ => {}
        }
    }
    None
}

/// `code` without the body of any `fn <name>(…) { … }`: the signature stays,
/// the block is cut by matching its braces.
pub(super) fn without_fn_body(code: &str, name: &str) -> String {
    let signature =
        Regex::new(&format!(r"\bfn\s+{}\s*\(", regex::escape(name))).expect("valid regex");
    let mut out = String::with_capacity(code.len());
    let mut rest = code;
    while let Some(m) = signature.find(rest) {
        let Some(open) = rest[m.end()..].find('{').map(|n| m.end() + n + 1) else {
            break;
        };
        out.push_str(&rest[..open]);
        rest = match block_end(&rest[open..]) {
            Some(n) => {
                out.push('}');
                &rest[open + n..]
            }
            None => "",
        };
    }
    out.push_str(rest);
    out
}

/// A path under `root`, `/`-separated, as the guards' lists spell it.
pub(super) fn relative(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .display()
        .to_string()
        .replace('\\', "/")
}

fn is_test_file(path: &Path) -> bool {
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default();
    name == "tests.rs"
        || name == "test.rs"
        || name.ends_with("_tests.rs")
        || name.ends_with("_test.rs")
}

/// Every production `.rs` under `dir`: in a `src/` tree, outside `tests/`,
/// `target/` and `node_modules/`, and not a `*_tests.rs`-style file.
pub(super) fn visit(dir: &Path, f: &mut impl FnMut(&Path, &str)) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if path
                .file_name()
                .is_some_and(|n| n == "target" || n == "tests" || n == "node_modules")
            {
                continue;
            }
            visit(&path, f);
        } else if path.extension().is_some_and(|e| e == "rs")
            && path.components().any(|c| c.as_os_str() == "src")
            && !is_test_file(&path)
            && let Ok(text) = fs::read_to_string(&path)
        {
            f(&path, &text);
        }
    }
}
