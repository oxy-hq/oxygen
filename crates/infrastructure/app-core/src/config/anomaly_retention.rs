//! `OXY_ANOMALY_RETENTION_DAYS`: how long a closed insight stays readable in
//! the Insights Inbox before the anomaly retention sweep deletes its event
//! (`oxy_api_metric_monitoring::anomaly_retention`).
//!
//! Unset is [`DEFAULT_ANOMALY_RETENTION_DAYS`]. A whole number of days from 1
//! is the window; one past [`MAX_ANOMALY_RETENTION_DAYS`] is that cap, so "a
//! huge number to mean forever" keeps a hundred years rather than overflowing
//! into a window that deletes everything. Anything else (zero, a negative
//! number, text) is the default, with a warning: the default is what a
//! deployment that says nothing already gets, so a typo never deletes more than
//! no setting would.
//!
//! There is no "off": `metric_anomalies` takes a row per flagged bucket per
//! monitored segment, and nothing else bounds it.
//!
//! Permissive: nothing here refuses a boot.

use std::num::IntErrorKind;

/// Days a closed insight stays readable when the deployment says nothing: a
/// product decision (2026-12-16). The sweep keeps an event longer when a scan
/// could still continue it (`oxy_metric_monitoring::retention`).
pub const DEFAULT_ANOMALY_RETENTION_DAYS: u32 = 90;
/// The longest window accepted: a hundred years.
pub const MAX_ANOMALY_RETENTION_DAYS: u32 = 36_500;

const VAR: &str = "OXY_ANOMALY_RETENTION_DAYS";

/// The retention window in days, from `var`, a lookup over variable names.
pub fn parse(var: &dyn Fn(&str) -> Option<String>) -> u32 {
    let Some(raw) = var(VAR) else {
        return DEFAULT_ANOMALY_RETENTION_DAYS;
    };
    parse_retention(&raw).unwrap_or_else(|| {
        tracing::warn!(
            value = raw.as_str(),
            "{VAR}: not a positive number of days; using the default of \
             {DEFAULT_ANOMALY_RETENTION_DAYS}"
        );
        DEFAULT_ANOMALY_RETENTION_DAYS
    })
}

/// The window `raw` names: a positive whole number of days, capped. `None`
/// when it names none.
fn parse_retention(raw: &str) -> Option<u32> {
    match raw.trim().parse::<u32>() {
        Ok(0) => None,
        Ok(days) => Some(days.min(MAX_ANOMALY_RETENTION_DAYS)),
        // Too many digits for the type is still "longer than the cap", not a typo.
        Err(e) if matches!(e.kind(), IntErrorKind::PosOverflow) => Some(MAX_ANOMALY_RETENTION_DAYS),
        Err(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_env(value: Option<&str>) -> u32 {
        parse(&|name| {
            assert_eq!(name, VAR);
            value.map(str::to_string)
        })
    }

    #[test]
    fn retention_is_the_default_unless_a_positive_override_says_otherwise() {
        assert_eq!(parse_env(None), 90);
        assert_eq!(parse_env(Some("30")), 30);
        assert_eq!(parse_env(Some(" 1 ")), 1);
        assert_eq!(parse_env(Some("400")), 400);
        for bad in ["0", "00", "-2", "90d", "soon", "", "1.5"] {
            assert_eq!(parse_retention(bad), None, "{bad}");
            assert_eq!(parse_env(Some(bad)), 90, "{bad}");
        }
    }

    /// A number past the cap is the cap, however many digits it has: it must
    /// never fall back to the (much shorter) default, and never overflow.
    #[test]
    fn a_window_past_the_cap_is_the_cap() {
        for huge in ["36500", "36501", "4294967295", "99999999999999999999999"] {
            assert_eq!(parse_env(Some(huge)), MAX_ANOMALY_RETENTION_DAYS, "{huge}");
        }
    }
}
