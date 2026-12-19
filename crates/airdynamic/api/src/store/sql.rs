//! Literals for Airhouse's simple-query path, and the names codes are stored under.
//!
//! DuckLake's pgwire surface takes no `$N` placeholders, so every value is embedded as text.
//! Two values must survive that exactly (design §10.2, determinism):
//! - a float writes as its shortest round-trip digits in exponent form, which DuckDB parses as
//!   a `DOUBLE` (a plain `0.1` would be a `DECIMAL`, and lose `-0.0`); a non-finite one writes
//!   `NULL`, since NaN and infinity never cross the wire;
//! - a microsecond instant writes as an offset from a zone-explicit epoch, so the session's
//!   `TimeZone` never shifts it, and reads back with `epoch_us`.

use oxy_airdynamic::ports::store::RunKind;
use oxy_airdynamic_wire::codes::{CensorKind, CoverState, WorldKind};

/// A single-quoted string, `'` doubled.
pub fn str_lit(s: &str) -> String {
    oxy_shared::ducklake_sql::sql_str(s)
}

/// [`str_lit`] or `NULL`.
pub fn opt_str_lit(s: Option<&str>) -> String {
    oxy_shared::ducklake_sql::sql_opt_str(s)
}

/// `NULL` for a non-finite value; else a `DOUBLE` literal that reads back `to_bits`-equal.
pub fn f64_lit(v: f64) -> String {
    match v.is_finite() {
        true => format!("{v:e}"),
        false => "NULL".to_string(),
    }
}

/// [`f64_lit`], `None` as `NULL`.
pub fn opt_f64_lit(v: Option<f64>) -> String {
    v.map_or_else(|| "NULL".to_string(), f64_lit)
}

/// A `TIMESTAMPTZ` exactly `us` microseconds from the UTC epoch, whatever the session's zone.
/// Read it back with `epoch_us(<col>)`.
pub fn ts_lit(us: i64) -> String {
    format!("(TIMESTAMPTZ '1970-01-01 00:00:00+00' + to_microseconds({us}))")
}

/// [`ts_lit`] or `NULL`.
pub fn opt_ts_lit(us: Option<i64>) -> String {
    us.map_or_else(|| "NULL".to_string(), ts_lit)
}

/// A 128-bit id or hash as 32 lowercase hex characters, quoted.
pub fn hex_lit(id: &[u8; 16]) -> String {
    format!("'{}'", hex::encode(id))
}

/// `TRUE` or `FALSE`.
pub fn bool_lit(b: bool) -> &'static str {
    match b {
        true => "TRUE",
        false => "FALSE",
    }
}

/// An integer, or `NULL`.
pub fn opt_i64_lit(v: Option<i64>) -> String {
    v.map_or_else(|| "NULL".to_string(), |v| v.to_string())
}

/// The stored name of a censor kind. Never rename.
pub fn censor_name(k: CensorKind) -> &'static str {
    match k {
        CensorKind::Exact => "exact",
        CensorKind::Right => "right",
        CensorKind::Left => "left",
        CensorKind::Interval => "interval",
        CensorKind::Missing => "missing",
        CensorKind::Closed => "closed",
        CensorKind::Unsettled => "unsettled",
    }
}

/// [`censor_name`] back to its kind.
pub fn censor_from(name: &str) -> Option<CensorKind> {
    const ALL: [CensorKind; 7] = [
        CensorKind::Exact,
        CensorKind::Right,
        CensorKind::Left,
        CensorKind::Interval,
        CensorKind::Missing,
        CensorKind::Closed,
        CensorKind::Unsettled,
    ];
    ALL.into_iter().find(|k| censor_name(*k) == name)
}

/// The stored name of a coverage state (design §10.2: `in`/`out`/`indet`). Never rename.
pub fn cover_name(s: CoverState) -> &'static str {
    match s {
        CoverState::In => "in",
        CoverState::Out => "out",
        CoverState::Indet => "indet",
    }
}

/// [`cover_name`] back to its state.
pub fn cover_from(name: &str) -> Option<CoverState> {
    [CoverState::In, CoverState::Out, CoverState::Indet]
        .into_iter()
        .find(|s| cover_name(*s) == name)
}

/// The stored name of a run kind. Never rename.
pub fn run_kind_name(k: RunKind) -> &'static str {
    match k {
        RunKind::Score => "score",
        RunKind::Ingest => "ingest",
    }
}

/// [`run_kind_name`] back to its kind.
pub fn run_kind_from(name: &str) -> Option<RunKind> {
    [RunKind::Score, RunKind::Ingest]
        .into_iter()
        .find(|k| run_kind_name(*k) == name)
}

/// [`WorldKind::as_str`] back to its kind.
pub fn world_kind_from(name: &str) -> Option<WorldKind> {
    [WorldKind::Real, WorldKind::Sim]
        .into_iter()
        .find(|k| k.as_str() == name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_round_trip() {
        for k in [CensorKind::Exact, CensorKind::Right, CensorKind::Unsettled] {
            assert_eq!(censor_from(censor_name(k)), Some(k));
        }
        for s in [CoverState::In, CoverState::Out, CoverState::Indet] {
            assert_eq!(cover_from(cover_name(s)), Some(s));
        }
        for k in [RunKind::Score, RunKind::Ingest] {
            assert_eq!(run_kind_from(run_kind_name(k)), Some(k));
        }
        assert_eq!(world_kind_from("sim"), Some(WorldKind::Sim));
        assert_eq!(censor_from("nope"), None);
    }

    #[test]
    fn non_finite_floats_are_null() {
        assert_eq!(f64_lit(f64::NAN), "NULL");
        assert_eq!(f64_lit(f64::INFINITY), "NULL");
        assert_eq!(f64_lit(-0.0), "-0e0");
    }
}
