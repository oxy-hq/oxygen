//! A statement's text as the weekly statement report may carry it
//! (`super::statement_report`): no literal, no comment, no credential.
//!
//! `pg_stat_statements` stores most statements with their constants replaced
//! by `$n`. A statement it could not normalise (a utility statement such as
//! `ALTER ROLE … PASSWORD …`) keeps its text as sent, so the report masks it
//! here, in two layers:
//!
//! 1. **Redaction.** A utility statement (any whose first keyword, past
//!    leading whitespace, comments and parentheses, is not one of
//!    [`DML_KEYWORDS`]) with the word `PASSWORD`, `SECRET`, `TOKEN` or
//!    `ENCRYPTED` in it (any case, a whole word) is replaced as a whole by
//!    [`REDACTED`] and its `queryid`. That holds whatever literal form the
//!    value took. DML is exempt: the view normalises it, so a read of a
//!    `token` column carries `$n`, not a value, and stays readable; layer 2
//!    covers any literal it kept.
//! 2. **Masking.** Every literal Postgres can write is masked to `'?'`: a
//!    quoted string (`'…'`, a doubled quote escaping one), an escape string
//!    (`E'…'`, where a backslash also escapes), and a dollar-quoted string
//!    (`$$…$$`, `$tag$…$tag$`). Comments (`-- …`, `/* … */`, nested) are
//!    dropped. A double-quoted identifier is kept as written, and its quotes
//!    are skipped as a unit, so a `'` inside one does not open a string. A
//!    literal or comment the read's cut left open runs to the end.
//!
//! Then whitespace runs fold to one space and the text is cut at
//! [`QUERY_CHARS`] characters, a cut marked with `…`.

/// The most characters of a statement's text the report carries.
pub const QUERY_CHARS: usize = 200;

/// What a statement that may hold a credential reads as.
pub const REDACTED: &str = "<statement redacted: may hold a credential>";

/// Whole words that mark a utility statement as one that may carry a
/// credential.
const CREDENTIAL_WORDS: [&str; 4] = ["PASSWORD", "SECRET", "TOKEN", "ENCRYPTED"];

/// The first keywords of the statements `pg_stat_statements` normalises, which
/// the credential redaction leaves alone.
pub const DML_KEYWORDS: [&str; 8] = [
    "SELECT", "INSERT", "UPDATE", "DELETE", "WITH", "MERGE", "VALUES", "TABLE",
];

/// `raw` as the report may carry it; see the module doc. `queryid` is named
/// in a redacted statement's place, so it can still be looked up.
pub fn sanitize_query(raw: &str, queryid: Option<i64>) -> String {
    if !is_dml(raw) && names_a_credential(raw) {
        return match queryid {
            Some(id) => format!("{REDACTED} (queryid {id})"),
            None => REDACTED.to_string(),
        };
    }
    fold_and_cut(&mask_literals(raw))
}

/// Whether `raw`'s first keyword, past whitespace, comments and opening
/// parentheses, is one of [`DML_KEYWORDS`].
fn is_dml(raw: &str) -> bool {
    let s: Vec<char> = raw.chars().collect();
    let mut i = 0;
    while i < s.len() {
        if s[i].is_whitespace() || s[i] == '(' {
            i += 1;
        } else if let Some((end, Lexeme::Comment)) = lexeme(&s, i) {
            i = end;
        } else {
            break;
        }
    }
    let word: String = s[i..].iter().take_while(|c| is_word(**c)).collect();
    DML_KEYWORDS.iter().any(|k| word.eq_ignore_ascii_case(k))
}

/// Whether `raw` has one of [`CREDENTIAL_WORDS`] as a whole word (a word being
/// a run of letters, digits and `_`), in any case.
fn names_a_credential(raw: &str) -> bool {
    raw.split(|c: char| !(c.is_alphanumeric() || c == '_'))
        .any(|word| {
            CREDENTIAL_WORDS
                .iter()
                .any(|w| word.eq_ignore_ascii_case(w))
        })
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// `raw` with every literal masked and every comment dropped.
fn mask_literals(raw: &str) -> String {
    let s: Vec<char> = raw.chars().collect();
    let mut out = String::with_capacity(raw.len());
    let mut i = 0;
    while i < s.len() {
        match lexeme(&s, i) {
            Some((end, Lexeme::Literal)) => {
                out.push_str("'?'");
                i = end;
            }
            Some((end, Lexeme::Comment)) => {
                out.push(' ');
                i = end;
            }
            Some((end, Lexeme::Identifier)) => {
                out.extend(&s[i..end]);
                i = end;
            }
            None => {
                out.push(s[i]);
                i += 1;
            }
        }
    }
    out
}

#[derive(Debug, PartialEq, Eq)]
enum Lexeme {
    Literal,
    Comment,
    Identifier,
}

/// The literal, comment or quoted identifier that starts at `i`, and the index
/// just past it; `None` when `s[i]` starts none.
fn lexeme(s: &[char], i: usize) -> Option<(usize, Lexeme)> {
    let next = s.get(i + 1).copied();
    let after_word = i > 0 && is_word(s[i - 1]);
    match (s[i], next) {
        ('\'', _) => Some((end_of_quoted(s, i + 1, false), Lexeme::Literal)),
        ('E' | 'e', Some('\'')) if !after_word => {
            Some((end_of_quoted(s, i + 2, true), Lexeme::Literal))
        }
        ('"', _) => Some((end_of_identifier(s, i + 1), Lexeme::Identifier)),
        ('-', Some('-')) => Some((end_of_line(s, i + 2), Lexeme::Comment)),
        ('/', Some('*')) => Some((end_of_block_comment(s, i + 2), Lexeme::Comment)),
        ('$', _) if !after_word => end_of_dollar_quoted(s, i).map(|end| (end, Lexeme::Literal)),
        _ => None,
    }
}

/// Past the quote that closes a string whose body starts at `start`. A doubled
/// quote is an escaped one; with `backslash`, so is `\'` (and `\\` is one
/// backslash).
fn end_of_quoted(s: &[char], start: usize, backslash: bool) -> usize {
    let mut i = start;
    while i < s.len() {
        match s[i] {
            '\\' if backslash => i += 2,
            '\'' if s.get(i + 1) == Some(&'\'') => i += 2,
            '\'' => return i + 1,
            _ => i += 1,
        }
    }
    s.len()
}

/// Past the `"` that closes an identifier whose body starts at `start`; a
/// doubled `"` is an escaped one.
fn end_of_identifier(s: &[char], start: usize) -> usize {
    let mut i = start;
    while i < s.len() {
        if s[i] == '"' {
            if s.get(i + 1) != Some(&'"') {
                return i + 1;
            }
            i += 1;
        }
        i += 1;
    }
    s.len()
}

/// Past the end of a `--` comment whose body starts at `start`.
fn end_of_line(s: &[char], start: usize) -> usize {
    s[start..]
        .iter()
        .position(|&c| c == '\n')
        .map_or(s.len(), |n| start + n)
}

/// Past the `*/` that closes a block comment whose body starts at `start`.
/// Postgres nests them.
fn end_of_block_comment(s: &[char], start: usize) -> usize {
    let (mut depth, mut i) = (1, start);
    while i < s.len() {
        match (s[i], s.get(i + 1)) {
            ('/', Some('*')) => {
                depth += 1;
                i += 2;
            }
            ('*', Some('/')) => {
                depth -= 1;
                i += 2;
                if depth == 0 {
                    return i;
                }
            }
            _ => i += 1,
        }
    }
    s.len()
}

/// Past the close of a dollar-quoted string opening at `i` (`$$` or
/// `$tag$`, a tag being an identifier that does not start with a digit, so
/// `$1` is a parameter, not a quote); `None` when no opening tag is there.
fn end_of_dollar_quoted(s: &[char], i: usize) -> Option<usize> {
    let tag_len = s[i + 1..].iter().position(|&c| c == '$')?;
    let tag = &s[i + 1..i + 1 + tag_len];
    let valid = tag.iter().all(|&c| is_word(c)) && tag.first().is_none_or(|c| !c.is_ascii_digit());
    if !valid {
        return None;
    }
    let delimiter = &s[i..i + tag_len + 2];
    let body = i + delimiter.len();
    Some(
        s[body..]
            .windows(delimiter.len())
            .position(|w| w == delimiter)
            .map_or(s.len(), |n| body + n + delimiter.len()),
    )
}

/// Whitespace runs folded to one space, trimmed, and cut at [`QUERY_CHARS`].
fn fold_and_cut(text: &str) -> String {
    let folded = text.split_whitespace().collect::<Vec<_>>().join(" ");
    match folded.char_indices().nth(QUERY_CHARS) {
        Some((cut, _)) => format!("{}…", folded[..cut].trim_end()),
        None => folded,
    }
}

#[cfg(test)]
#[path = "statement_text_tests.rs"]
mod tests;
