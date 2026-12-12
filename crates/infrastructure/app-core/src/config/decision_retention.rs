//! `OXY_DECISION_*_RETENTION_DAYS` and `OXY_DECISION_BUILDS_KEPT`: what the deployment says
//! about decision retention (DE-12, `oxy_api_decision::decision::retention`).
//!
//! | Variable | Default | Means |
//! | --- | --- | --- |
//! | `OXY_DECISION_METRICS_RETENTION_DAYS` | 30 | days a finished run keeps its per-scenario totals |
//! | `OXY_DECISION_DETAIL_RETENTION_DAYS` | 90 | days a finished run keeps its Airhouse detail |
//! | `OXY_DECISION_BUILDS_KEPT` | 10 | newest builds kept per decision (a served build is always kept) |
//!
//! `0`, `off` or `never` keeps everything of that kind. Anything else that is not a whole
//! number up to [`MAX`] keeps everything too, with a warning: retention deletes, so a typo
//! must not decide what goes. The cap is what makes "a huge number for forever" safe.

/// The largest value accepted: a hundred years of days (or builds).
pub const MAX: u32 = 36_500;

pub const METRICS_DAYS_VAR: &str = "OXY_DECISION_METRICS_RETENTION_DAYS";
pub const DETAIL_DAYS_VAR: &str = "OXY_DECISION_DETAIL_RETENTION_DAYS";
pub const BUILDS_KEPT_VAR: &str = "OXY_DECISION_BUILDS_KEPT";

pub const DEFAULT_METRICS_DAYS: u32 = 30;
pub const DEFAULT_DETAIL_DAYS: u32 = 90;
pub const DEFAULT_BUILDS_KEPT: u32 = 10;

/// Each kind's limit; `None` keeps every one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DecisionRetentionConfig {
    pub metrics_days: Option<u32>,
    pub detail_days: Option<u32>,
    pub builds_kept: Option<u32>,
}

impl Default for DecisionRetentionConfig {
    fn default() -> Self {
        Self {
            metrics_days: Some(DEFAULT_METRICS_DAYS),
            detail_days: Some(DEFAULT_DETAIL_DAYS),
            builds_kept: Some(DEFAULT_BUILDS_KEPT),
        }
    }
}

impl DecisionRetentionConfig {
    /// Parse from `var`, a lookup over variable names (tests pass a map).
    pub fn parse(var: &dyn Fn(&str) -> Option<String>) -> Self {
        Self {
            metrics_days: limit(
                METRICS_DAYS_VAR,
                var(METRICS_DAYS_VAR),
                DEFAULT_METRICS_DAYS,
            ),
            detail_days: limit(DETAIL_DAYS_VAR, var(DETAIL_DAYS_VAR), DEFAULT_DETAIL_DAYS),
            builds_kept: limit(BUILDS_KEPT_VAR, var(BUILDS_KEPT_VAR), DEFAULT_BUILDS_KEPT),
        }
    }
}

fn limit(name: &str, raw: Option<String>, default: u32) -> Option<u32> {
    let Some(raw) = raw else {
        return Some(default);
    };
    let value = raw.trim().to_ascii_lowercase();
    if value == "off" || value == "never" {
        return None;
    }
    // On the parsed number, not the spelling: `00` and `+0` are zero too.
    match value.parse::<u32>() {
        Ok(0) => None,
        Ok(n) if n <= MAX => Some(n),
        _ => {
            tracing::warn!(
                var = name,
                value = raw.as_str(),
                "not a whole number up to {MAX}, or 0 / off / never; keeping everything"
            );
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(pairs: &[(&str, &str)]) -> DecisionRetentionConfig {
        DecisionRetentionConfig::parse(&|name| {
            (pairs.iter())
                .find(|(k, _)| *k == name)
                .map(|(_, v)| v.to_string())
        })
    }

    #[test]
    fn unset_is_thirty_days_ninety_days_and_ten_builds() {
        assert_eq!(
            parse(&[]),
            DecisionRetentionConfig {
                metrics_days: Some(30),
                detail_days: Some(90),
                builds_kept: Some(10),
            }
        );
    }

    #[test]
    fn a_whole_number_is_the_limit() {
        let c = parse(&[
            (METRICS_DAYS_VAR, "7"),
            (DETAIL_DAYS_VAR, " 365 "),
            (BUILDS_KEPT_VAR, "36500"),
        ]);
        assert_eq!(c.metrics_days, Some(7));
        assert_eq!(c.detail_days, Some(365));
        assert_eq!(c.builds_kept, Some(MAX));
    }

    #[test]
    fn zero_off_and_never_keep_everything() {
        for off in ["0", "00", "+0", "off", "never", " OFF "] {
            let c = parse(&[
                (METRICS_DAYS_VAR, off),
                (DETAIL_DAYS_VAR, off),
                (BUILDS_KEPT_VAR, off),
            ]);
            assert_eq!(
                (c.metrics_days, c.detail_days, c.builds_kept),
                (None, None, None),
                "{off}"
            );
        }
    }

    #[test]
    fn anything_else_keeps_everything_rather_than_guess() {
        for bad in ["30d", "-1", "thirty", "", "36501", "4294967295"] {
            assert_eq!(
                parse(&[(METRICS_DAYS_VAR, bad)]).metrics_days,
                None,
                "{bad}"
            );
            assert_eq!(parse(&[(BUILDS_KEPT_VAR, bad)]).builds_kept, None, "{bad}");
        }
    }
}
