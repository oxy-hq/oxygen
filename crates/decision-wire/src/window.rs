//! A backtest's past window, `{ start, end }`, as the start route and `ctx.math` take it. One
//! parser for both, so a window the route accepts is the window `ctx.math` accepts.

use chrono::{DateTime, NaiveDate, NaiveDateTime};
use serde::{Deserialize, Serialize};

/// `[start, end)`, each an ISO 8601 date (`2026-09-01`) or date-time (`2026-09-01T06:00:00`,
/// with or without a zone; a zoned time is read in UTC, a bare one is UTC).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DecisionWindow {
    pub start: String,
    pub end: String,
}

/// An ISO date or date-time, in UTC.
pub fn parse_instant(s: &str) -> Option<NaiveDateTime> {
    let s = s.trim();
    if let Ok(t) = DateTime::parse_from_rfc3339(s) {
        return Some(t.naive_utc());
    }
    let formats = ["%Y-%m-%dT%H:%M:%S%.f", "%Y-%m-%d %H:%M:%S%.f"];
    (formats.iter())
        .find_map(|f| NaiveDateTime::parse_from_str(s, f).ok())
        .or_else(|| {
            NaiveDate::parse_from_str(s, "%Y-%m-%d")
                .ok()
                .and_then(|d| d.and_hms_opt(0, 0, 0))
        })
}

impl DecisionWindow {
    /// Both ends parsed, `start` before `end`; else why not, in the caller's words.
    pub fn parse(&self) -> Result<(NaiveDateTime, NaiveDateTime), String> {
        let read = |which: &str, s: &str| {
            parse_instant(s).ok_or_else(|| {
                format!(
                    "`window.{which}` is `{s}`, not an ISO date (`2026-09-01`) or date-time \
                     (`2026-09-01T00:00:00Z`)"
                )
            })
        };
        let (start, end) = (read("start", &self.start)?, read("end", &self.end)?);
        if start >= end {
            return Err(format!(
                "`window.start` ({}) must be before `window.end` ({})",
                self.start, self.end
            ));
        }
        Ok((start, end))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(start: &str, end: &str) -> DecisionWindow {
        DecisionWindow {
            start: start.into(),
            end: end.into(),
        }
    }

    #[test]
    fn decision_window_reads_dates_and_times_and_refuses_the_rest() {
        let (s, e) = w("2026-09-01", "2026-09-08T12:00:00+02:00")
            .parse()
            .unwrap();
        assert_eq!(s.to_string(), "2026-09-01 00:00:00");
        assert_eq!(
            e.to_string(),
            "2026-09-08 10:00:00",
            "a zoned end is read in UTC"
        );
        assert!(w("2026-09-01T00:00:00", "2026-09-02").parse().is_ok());
        for (bad, says) in [
            (w("2026-09-08", "2026-09-01"), "before"),
            (w("2026-09-01", "2026-09-01"), "before"),
            (w("last week", "2026-09-01"), "window.start"),
            (w("2026-09-01", "2026-13-01"), "window.end"),
        ] {
            let e = bad.parse().unwrap_err();
            assert!(e.contains(says), "{bad:?}: {e}");
        }
    }
}
