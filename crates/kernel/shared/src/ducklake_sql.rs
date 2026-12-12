//! SQL text for DuckLake's simple-query path: literal formatting, and the one
//! catalog error a reader needs to tell apart.
//!
//! DuckLake's pgwire surface doesn't support `$N` placeholders, so every
//! value is embedded directly in the SQL string. These helpers handle
//! the four shapes we need (string, NULL, timestamp, number) and the
//! one critical safety concern: escaping single quotes.
//!
//! Pure functions, so they sit in the kernel (domain phase, wave D): the
//! camera domain writes this SQL without depending on `airhouse`, and
//! `airhouse::tenant::{escape, is_missing_table}` re-export them for the
//! crates that do.

use chrono::{DateTime, Utc};

/// Single-quoted SQL string with `'` doubled. Use for any
/// untrusted-string value (track ids, model names, JSON blobs, etc.).
pub fn sql_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('\'');
    for c in s.chars() {
        if c == '\'' {
            out.push_str("''");
        } else {
            out.push(c);
        }
    }
    out.push('\'');
    out
}

/// `'value'` or `NULL`.
pub fn sql_opt_str(s: Option<&str>) -> String {
    match s {
        Some(v) => sql_str(v),
        None => "NULL".into(),
    }
}

/// ISO-8601 timestamp in single quotes.
pub fn sql_ts(t: DateTime<Utc>) -> String {
    sql_str(&t.to_rfc3339())
}

pub fn sql_opt_ts(t: Option<DateTime<Utc>>) -> String {
    match t {
        Some(v) => sql_ts(v),
        None => "NULL".into(),
    }
}

/// `f32` / `f64` literal. NaN / inf round-trip as NULL.
pub fn sql_opt_f32(v: Option<f32>) -> String {
    match v {
        Some(f) if f.is_finite() => format!("{f}"),
        _ => "NULL".into(),
    }
}

pub fn sql_opt_i32(v: Option<i32>) -> String {
    match v {
        Some(i) => format!("{i}"),
        None => "NULL".into(),
    }
}

pub fn sql_opt_i64(v: Option<i64>) -> String {
    match v {
        Some(i) => format!("{i}"),
        None => "NULL".into(),
    }
}

pub fn sql_i32(v: i32) -> String {
    format!("{v}")
}

/// Whether `err` says THIS table has not been created yet.
///
/// Every caller is a read whose contract is "a workspace that has never written
/// gets an empty result, not an error", and DuckLake ships no SQLSTATE precise
/// enough to match on — hence a substring test.
///
/// The table name is part of the match on purpose. The predicate this replaced
/// was `contains("Table") && contains("does not exist")`, which also matches
/// things that are real bugs and must not be swallowed: `Catalog Error: Table
/// Function with name … does not exist`, or a mistyped identifier in one of
/// these hand-built statements. Those used to surface as an airhouse error; with
/// `airhouse::tenant::pg_error_text` now putting the server's real message in front of the
/// predicate, they would have started returning an empty list instead — which
/// reads as "no data" in the UI, and is the worst possible way to report a bug.
/// One case is deliberately left in: an error that quotes statement context
/// (`LINE 1: … FROM oxy_cam_compliance_reports …`) and whose own text says
/// "does not exist" — a catalog error on a COLUMN, say — still matches.
/// Closing it would mean pinning DuckDB's exact phrasing
/// (`Table with name {table} does not exist`), and the two failure directions
/// are not symmetric: a false positive here costs one reader an empty list,
/// while a false negative puts every fresh workspace back to an error instead
/// of the empty result — the bug this whole path exists to prevent. The looser
/// form fails in the cheaper direction.
pub fn is_missing_table(err: &str, table: &str) -> bool {
    err.contains("does not exist") && err.contains(table)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quotes_are_doubled() {
        assert_eq!(sql_str("o'brien"), "'o''brien'");
    }

    #[test]
    fn null_and_value() {
        assert_eq!(sql_opt_str(None), "NULL");
        assert_eq!(sql_opt_str(Some("abc")), "'abc'");
    }

    #[test]
    fn nan_becomes_null() {
        assert_eq!(sql_opt_f32(Some(f32::NAN)), "NULL");
        assert_eq!(sql_opt_f32(Some(1.5)), "1.5");
    }
}
