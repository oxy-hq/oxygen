//! The counters of what became of inbound mail: labels from closed sets, never
//! an app, an org or an address.

use oxy_custom_apps_runtime::mail_intake::MailOutcome;
use oxy_telemetry::metrics;

/// Count one real delivery's outcome.
pub(super) fn outcome(outcome: &MailOutcome) {
    if metrics::is_installed() {
        metrics::record::mail_in_message(outcome.label(), outcome.reason().unwrap_or_default());
    }
}

/// Count one queue message, or one failed poll, by how it ended.
pub(super) fn reader(result: &'static str) {
    if metrics::is_installed() {
        metrics::record::mail_in_reader(result);
    }
}

#[cfg(test)]
mod tests {
    use oxy_custom_apps_runtime::mail_intake::{DropReason, HoldReason};
    use oxy_telemetry::metrics::record::MAIL_IN_OUTCOMES;

    use super::*;

    /// Every outcome the intake can answer is one of the seeded series, so an
    /// alert on it sees the first one.
    #[test]
    fn every_outcome_is_a_seeded_series() {
        let id = || "m_1".to_string();
        let held = [
            HoldReason::Spam,
            HoldReason::Dmarc,
            HoldReason::SenderNotAllowed,
            HoldReason::StorageFull,
            HoldReason::AmbiguousSender,
            HoldReason::NotScanned,
            HoldReason::RateLimited,
            HoldReason::Paused,
        ]
        .map(|reason| MailOutcome::Held { id: id(), reason });
        let dropped = [
            DropReason::Virus,
            DropReason::HeldFull,
            DropReason::RateLimited,
        ]
        .map(|reason| MailOutcome::Dropped { id: id(), reason });
        let run_id = || "r_1".to_string();
        let rest = [
            MailOutcome::Delivered {
                id: id(),
                run_id: run_id(),
            },
            MailOutcome::Duplicate {
                id: id(),
                run_id: run_id(),
            },
            MailOutcome::Paused,
            MailOutcome::NoSuchAddress,
            MailOutcome::Unreadable,
        ];
        let all: Vec<_> = held.into_iter().chain(dropped).chain(rest).collect();
        for outcome in &all {
            let pair = (outcome.label(), outcome.reason().unwrap_or_default());
            assert!(MAIL_IN_OUTCOMES.contains(&pair), "{pair:?}");
        }
        assert_eq!(all.len(), MAIL_IN_OUTCOMES.len());
    }
}
