//! A copy of `oxy_shared::redact` — the credential scrubber every
//! [`ConnectorError`](super::ConnectorError) rendering goes through.
//!
//! **Change `oxy_shared::redact`, then copy it here.** This crate is the
//! kernel leaf and takes no workspace crate (domain wave R3), and the scrub
//! has to run when an error is *formatted* (`Display`, `Debug`): an error built
//! by hand anywhere in the workspace is still scrubbed. A process-wide hook
//! would either fail open until something installed it or hide every error's
//! text in a test that did not. So the function is copied, not injected, and
//! `agentic-connector`'s `redact_copy_tests` (which sees both crates) fails
//! unless everything below the module doc is the original's code, byte for
//! byte up to its tests, and the two answer alike on the original's test texts.
//!
//! The rationale and every rule are on the original; this file holds only the
//! code.

/// Keys whose value is a credential, matched case-insensitively as a whole
/// word (`client_secret` is its own key, not `secret` inside it).
const SECRET_KEYS: &[&str] = &[
    "aws_secret_access_key",
    "secret_access_key",
    "private_key_passphrase",
    "motherduck_token",
    "refresh_token",
    "session_token",
    "access_token",
    "client_secret",
    "account_key",
    "accountkey",
    "private_key",
    "sslpassword",
    "sas_token",
    "password",
    "api_key",
    "apikey",
    "passwd",
    "secret",
    "token",
    "pwd",
];

/// What a redacted value is replaced with.
pub const REDACTED: &str = "***";

/// `text` with every credential-shaped value replaced by [`REDACTED`]:
///
/// - `key=value` and `key = 'value'` for a [`SECRET_KEYS`] key — libpq
///   keyword/value strings, URL query parameters;
/// - `KEY 'value'` — DuckDB `CREATE SECRET (… PASSWORD '…', SECRET '…')`;
/// - the password in a URL's `scheme://user:password@host`.
///
/// Host, user, database and every other part of the text are left as they are.
pub fn redact_credentials(text: &str) -> String {
    redact_url_userinfo(&redact_keyed_values(text))
}

fn is_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn skip_blanks(bytes: &[u8], mut i: usize) -> usize {
    while i < bytes.len() && (bytes[i] == b' ' || bytes[i] == b'\t') {
        i += 1;
    }
    i
}

/// The length of the secret key starting at `i`, if a whole-word one does.
fn key_at(bytes: &[u8], i: usize) -> Option<usize> {
    if i > 0 && is_ident_byte(bytes[i - 1]) {
        return None;
    }
    SECRET_KEYS.iter().find_map(|key| {
        let end = i + key.len();
        let matches = end <= bytes.len()
            && bytes[i..end].eq_ignore_ascii_case(key.as_bytes())
            && !bytes.get(end).is_some_and(|b| is_ident_byte(*b));
        matches.then_some(key.len())
    })
}

/// The end (exclusive) of a quoted value whose opening quote is at `start`:
/// the index of the closing quote, or the end of the text when unterminated.
/// A backslash escapes the next byte and a doubled quote is a literal one.
fn quoted_end(bytes: &[u8], start: usize) -> usize {
    let quote = bytes[start];
    let mut i = start + 1;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 2,
            b if b == quote && bytes.get(i + 1) == Some(&quote) => i += 2,
            b if b == quote => return i,
            _ => i += 1,
        }
    }
    bytes.len()
}

/// The value range of a quoted value whose opening quote is at `start`.
///
/// A doubled opening quote is the delimiter of a libpq-quoted value inside a
/// SQL literal (`''p w''`), and the value runs to the matching doubled quote —
/// read as an empty literal, the password after it would leak. It is an empty
/// literal only when a delimiter follows and no closing `''` comes later on
/// the line (`token = '' AND …`, `PASSWORD '')`).
fn quoted_range(bytes: &[u8], start: usize) -> (usize, usize) {
    let quote = bytes[start];
    if bytes.get(start + 1) != Some(&quote) {
        return (start + 1, quoted_end(bytes, start));
    }
    let open = start + 2;
    let (stop, closed) = doubled_close(bytes, open, quote);
    let delimiter_follows = bytes
        .get(open)
        .is_none_or(|b| b.is_ascii_whitespace() || matches!(b, b')' | b',' | b';'));
    if !closed && delimiter_follows {
        return (start + 1, start + 1);
    }
    (open, stop)
}

/// Where a value opened by a doubled quote at `open - 2` stops, and whether a
/// closing doubled quote stopped it (else the end of the line or text). A
/// backslash escapes the next byte: libpq writes a quote in a value as `\'`,
/// which a SQL literal doubles to `\''`.
fn doubled_close(bytes: &[u8], open: usize, quote: u8) -> (usize, bool) {
    let mut i = open;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 2,
            b'\n' => return (i, false),
            b if b == quote && bytes.get(i + 1) == Some(&quote) => return (i, true),
            _ => i += 1,
        }
    }
    (bytes.len(), false)
}

/// The end (exclusive) of a bare value: the first whitespace or quote. Not
/// `,` `)` `;` `&` — a password may hold any of them, and stopping there would
/// leak the rest of it. A URL query's later parameters are hidden with it.
fn bare_end(bytes: &[u8], start: usize) -> usize {
    let mut i = start;
    while i < bytes.len() && !bytes[i].is_ascii_whitespace() && !matches!(bytes[i], b'\'' | b'"') {
        i += 1;
    }
    i
}

/// The byte range of the value that follows a key ending at `key_end`, if the
/// key is followed by a value at all.
fn value_range(bytes: &[u8], key_end: usize) -> Option<(usize, usize)> {
    let after_key = skip_blanks(bytes, key_end);
    if bytes.get(after_key) == Some(&b'=') {
        let start = skip_blanks(bytes, after_key + 1);
        if matches!(bytes.get(start), Some(b'\'' | b'"')) {
            return Some(quoted_range(bytes, start));
        }
        let end = bare_end(bytes, start);
        return (end > start).then_some((start, end));
    }
    // `PASSWORD 'x'`: a blank, then a quoted literal. A bare word after a
    // blank is prose ("password authentication failed"), not a value.
    if after_key > key_end && matches!(bytes.get(after_key), Some(b'\'' | b'"')) {
        return Some(quoted_range(bytes, after_key));
    }
    None
}

fn redact_keyed_values(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut copied = 0;
    let mut i = 0;
    while i < bytes.len() {
        let Some(len) = key_at(bytes, i) else {
            i += 1;
            continue;
        };
        match value_range(bytes, i + len) {
            Some((start, end)) if end > start => {
                out.push_str(&text[copied..start]);
                out.push_str(REDACTED);
                copied = end;
                i = end.max(i + len);
            }
            _ => i += len,
        }
    }
    out.push_str(&text[copied..]);
    out
}

/// Every `scheme://user:password@host` with the password replaced. Errs
/// toward hiding: an `@` later in the path or query extends what is hidden.
fn redact_url_userinfo(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut copied = 0;
    let mut search = 0;
    while let Some(found) = text[search..].find("://") {
        let authority = search + found + 3;
        let mut end = authority;
        // Only whitespace or a quote ends the scan: a raw (not percent-encoded)
        // password may hold `/` `?` `#` `)`, so the userinfo is everything up to
        // the last `@` before that point.
        while end < bytes.len()
            && !bytes[end].is_ascii_whitespace()
            && !matches!(bytes[end], b'\'' | b'"')
        {
            end += 1;
        }
        if let Some(at) = text[authority..end].rfind('@') {
            let userinfo = &text[authority..authority + at];
            if let Some(colon) = userinfo.find(':') {
                let pass_start = authority + colon + 1;
                let pass_end = authority + at;
                if pass_end > pass_start {
                    out.push_str(&text[copied..pass_start]);
                    out.push_str(REDACTED);
                    copied = pass_end;
                }
            }
        }
        search = end.max(authority);
    }
    out.push_str(&text[copied..]);
    out
}
