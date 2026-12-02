//! The search trace under a narrowed caller (R35, ruling B15): its rounds rank candidates
//! over every entity of the run, so a caller the run reaches past gets none of it.

use oxy_api_decision::decision::search_trace::{TraceError, traced};

use super::*;

#[tokio::test(flavor = "multi_thread")]
async fn decision_search_trace_is_withheld_from_a_narrowed_caller() {
    let (db, w) = setup().await;
    let first = store(&db, w.org, "SKU-1").await;
    let narrowed = user(&db, w.org, "store-manager").await;
    assign(&db, w.org, narrowed.id, first).await;
    let org_wide = user(&db, w.org, "office").await;
    let run = run_of(&db, &w).await;
    let bound = Bound(Some(SYSTEM), RUN_ENTITIES);

    let seen = traced(&db, w.org, &narrowed, &run, &bound).await.unwrap();
    assert!(seen.trace.is_none(), "SKU-2 and SKU-3 are outside reach");
    assert_eq!(seen.reach.as_deref(), Some(NOTE_AGGREGATES_HIDDEN));

    let seen = traced(&db, w.org, &narrowed, &run, &Unlistable)
        .await
        .unwrap();
    assert!(seen.trace.is_none());
    assert_eq!(seen.reach.as_deref(), Some(NOTE_AGGREGATES_UNCONFIRMED));

    // An org-wide caller passes the reach check and reaches the trace itself, which for a
    // run without results yet is not ready.
    let refused = traced(&db, w.org, &org_wide, &run, &bound).await;
    assert!(matches!(refused, Err(TraceError::NotReady)), "{refused:?}");
}
