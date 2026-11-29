//! The "Today is ..." date hint both runtimes append to the system prompt.
//!
//! Shared by the FSM solver and the react runtime, so neither owns it.

use chrono_tz::Tz;

/// Day-only date hint that is appended to the system prompt as a
/// separate, uncached content block (Anthropic) or concatenated
/// (other providers).  Kept out of the cached prefix so cross-thread
/// runs can share the system+tools cache.
///
/// Formatted in `tz` when set, otherwise UTC. Using UTC unconditionally
/// (the historical behavior) makes the hint a calendar day ahead of the
/// user's local date during the evening — e.g. 9pm Pacific is already
/// "tomorrow" in UTC — so relative dates like "yesterday" resolve to the
/// wrong day. Set `timezone:` in the agent YAML to pin it to the
/// operating timezone.
pub(crate) fn current_date_hint(tz: Option<Tz>) -> String {
    format_date_hint(chrono::Utc::now(), tz)
}

/// Pure formatting core of [`current_date_hint`],
/// split out so the timezone handling can be exercised against a fixed
/// instant in tests.
pub(crate) fn format_date_hint(now_utc: chrono::DateTime<chrono::Utc>, tz: Option<Tz>) -> String {
    let date = match tz {
        Some(tz) => now_utc.with_timezone(&tz).format("%Y-%m-%d").to_string(),
        None => now_utc.format("%Y-%m-%d").to_string(),
    };
    format!("Today is {date}.")
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{TimeZone, Utc};

    /// 2026-06-16T04:28:00Z is 2026-06-15 21:28 in America/Los_Angeles (PDT,
    /// UTC-7): the UTC calendar date (the 16th) is already a day ahead of the
    /// Pacific date (the 15th). This is exactly the evening window where the
    /// old UTC-only hint told the model "today is the 16th", so "yesterday"
    /// resolved to the 15th — the user's actual today.
    fn evening_instant() -> chrono::DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 6, 16, 4, 28, 0).unwrap()
    }

    #[test]
    fn date_hint_without_timezone_uses_utc() {
        assert_eq!(
            format_date_hint(evening_instant(), None),
            "Today is 2026-06-16.",
        );
    }

    #[test]
    fn date_hint_with_timezone_uses_local_calendar_day() {
        // Pacific is still the 15th when UTC has already rolled to the 16th —
        // this is the regression the timezone config fixes.
        assert_eq!(
            format_date_hint(evening_instant(), Some(chrono_tz::America::Los_Angeles),),
            "Today is 2026-06-15.",
        );
    }

    #[test]
    fn date_hint_with_timezone_agrees_with_utc_before_rollover() {
        // 2026-06-15T18:00:00Z is 11:00 Pacific the same day: no date skew.
        let midday = Utc.with_ymd_and_hms(2026, 6, 15, 18, 0, 0).unwrap();
        assert_eq!(
            format_date_hint(midday, Some(chrono_tz::America::Los_Angeles)),
            "Today is 2026-06-15.",
        );
    }
}
