use super::*;
use crate::oltp::Settled;
use oxy_compile::outcome::{CompileOutcome, Promotion, RevisionStatus};

fn outcome(promotion: Promotion) -> CompileOutcome {
    let now = chrono::Utc::now();
    CompileOutcome {
        revision_id: uuid::Uuid::nil(),
        status: RevisionStatus::Ready,
        git_sha: "abc123".into(),
        branch: Some("main".into()),
        started_at: now,
        finished_at: now,
        file_count_seen: 1,
        file_count_compiled: 1,
        file_count_failed: 0,
        failures: Vec::new(),
        problems: Vec::new(),
        promotion,
    }
}

/// The worker is the production path, and it was reporting the COMPILER's
/// half of a two-step answer.
///
/// A revision carrying `schemas/*.sql` always compiles to `Deferred` — that
/// is the point, the promotion waits for the migration — and the settle step
/// is what decides whether it then happened. Emitting `o.promotion` alone
/// said "deferred" for a revision that was already live, in both the
/// `compile_finished` event and the task metadata.
#[test]
fn a_deferred_compile_that_settled_reports_promoted_not_deferred() {
    let o = outcome(Promotion::Deferred {
        schema_migration_count: 2,
    });
    let settled = Settled::Applied {
        applied: 2,
        already_applied: 0,
        promotion: Promotion::Promoted,
    };
    let v = summarise_outcome(&o, &settled);
    assert_eq!(
        v["promotion"],
        serde_json::to_value(Promotion::Promoted).unwrap(),
        "the worker reported the compiler's half of the answer"
    );
}

/// The distinction `Promotion::Skipped` exists for must survive the fold: a
/// settle that ran but lost the causality race is not a promotion.
#[test]
fn a_settle_that_lost_the_race_still_reports_skipped() {
    let o = outcome(Promotion::Deferred {
        schema_migration_count: 1,
    });
    let settled = Settled::Applied {
        applied: 1,
        already_applied: 0,
        promotion: Promotion::Skipped,
    };
    let v = summarise_outcome(&o, &settled);
    assert_eq!(
        v["promotion"],
        serde_json::to_value(Promotion::Skipped).unwrap()
    );
}

/// When the migration never applied, the compiler's answer still stands —
/// folding must not invent a promotion that did not happen.
#[test]
fn an_unsettled_deferral_still_reports_deferred() {
    let deferred = Promotion::Deferred {
        schema_migration_count: 3,
    };
    let v = summarise_outcome(&outcome(deferred.clone()), &Settled::Busy);
    assert_eq!(v["promotion"], serde_json::to_value(&deferred).unwrap());
}
