//! The search trace names a stored candidate by its values, not by its JSON text: a
//! `jsonb` row comes back with Postgres's key order (shorter keys first), which is not the
//! alphabetical order a candidate decodes in.

use entity::decision_run_candidates;
use oxy_decision::search::Candidate;
use serde_json::json;
use uuid::Uuid;

use super::spec;
use crate::decision::search_trace::{candidate_key, stored_by_candidate};

fn row(ordinal: i32, role: &str, parameters: serde_json::Value) -> decision_run_candidates::Model {
    decision_run_candidates::Model {
        run_id: Uuid::nil(),
        ordinal,
        role: role.into(),
        parameters,
        scenarios_scored: 4,
        score: json!(null),
        metrics: json!(null),
        vs_baseline: None,
    }
}

#[test]
fn a_stored_candidate_matches_whatever_order_its_keys_come_back_in() {
    let spec = spec();
    // Postgres's order: `mode` (4), `express` (7), `ship_qty` (8).
    let stored = [
        row(
            0,
            "baseline",
            json!({ "mode": "sea", "express": false, "ship_qty": 0 }),
        ),
        row(
            1,
            "top",
            json!({ "mode": "air", "express": true, "ship_qty": 40 }),
        ),
    ];
    let kept = stored_by_candidate(&spec, &stored);
    let searched: Candidate = [
        ("express".to_string(), 1.0),
        ("mode".to_string(), 1.0),
        ("ship_qty".to_string(), 40.0),
    ]
    .into();
    assert_eq!(
        kept.get(&candidate_key(&searched)),
        Some(&(1, "top".to_string()))
    );
    let live: Candidate = [
        ("express".to_string(), 0.0),
        ("mode".to_string(), -0.0),
        ("ship_qty".to_string(), 0.0),
    ]
    .into();
    assert_eq!(
        kept.get(&candidate_key(&live)),
        Some(&(0, "baseline".to_string())),
        "-0.0 is the same value as 0.0"
    );
}

#[test]
fn the_replayed_spec_holds_what_the_run_request_held() {
    use crate::decision::search_trace::searched_spec;
    let request = json!({ "mode": "optimize", "hold": ["mode", "express"] });
    let replayed = searched_spec(spec(), &request).unwrap();
    assert!(
        replayed.held.contains("mode") && replayed.held.contains("express"),
        "{:?}",
        replayed.held
    );
    assert!(!replayed.held.contains("ship_qty"));
    let plain = searched_spec(spec(), &json!({ "mode": "optimize" })).unwrap();
    assert_eq!(plain.held, spec().held, "no hold, the definition's own");
}

#[test]
fn a_run_that_searched_per_entity_has_no_rounds_to_replay() {
    use crate::decision::search_trace::{TraceError, searched_spec};
    let mut per_entity = spec();
    per_entity.per_entity.insert("ship_qty".into());
    let all: std::collections::BTreeSet<String> = per_entity.parameters.keys().cloned().collect();
    assert_eq!(
        oxy_decision::search::shared_held(&per_entity),
        all,
        "the run's shared search is the baseline alone, as the replay builds it"
    );
    assert!(matches!(
        searched_spec(per_entity.clone(), &json!({})),
        Err(TraceError::PerEntity)
    ));
    // Holding the per-entity lever leaves the shared search, which has rounds.
    assert!(searched_spec(per_entity, &json!({ "hold": ["ship_qty"] })).is_ok());
}
