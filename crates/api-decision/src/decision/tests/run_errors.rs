//! DE-25: `decision_runs.error` is returned by the poll and list routes to every caller who
//! may see the run, a narrowed one included: it carries no database, process or warehouse
//! error text and no entity name. The raw cause is logged.

use oxy_decision::{DecisionError, InputError};

use super::super::engine::{Circumstances, Ending, EngineError, ending};
use super::super::run::Closing;
use super::super::run::errors::internal;

#[test]
fn decision_an_internal_failure_stores_no_raw_cause() {
    let raw = "error returned from database: connection to 10.0.0.7:5432 refused";
    match internal(uuid::Uuid::nil(), "reading the run", raw) {
        Closing::Failed(text) => {
            assert!(text.contains("reading the run"), "{text}");
            assert!(!text.contains("10.0.0.7"), "{text}");
            assert!(!text.contains("database"), "{text}");
        }
        other => panic!("expected a failure, got {other:?}"),
    }
}

#[test]
fn decision_an_input_refusal_names_no_entity() {
    let refused = Err(EngineError::Engine(DecisionError::Input(InputError {
        input: "demand".into(),
        entity: "SKU-OUTSIDE-REACH".into(),
        why: "no point forecast over the horizon".into(),
    })));
    match ending(&refused, Circumstances::default()) {
        Ending::Failed(text) => {
            assert!(text.contains("demand"), "{text}");
            assert!(text.contains("no point forecast"), "{text}");
            assert!(!text.contains("SKU-OUTSIDE-REACH"), "{text}");
        }
        other => panic!("expected a failure, got {other:?}"),
    }
}

/// Review F1: a refusal whose reason repeats the entity is stored without it.
#[test]
fn decision_an_input_refusal_whose_reason_repeats_the_entity_stores_neither() {
    let refused = Err(EngineError::Engine(DecisionError::Input(InputError {
        input: "demand".into(),
        entity: "SKU-OUTSIDE-REACH".into(),
        why: "the measure returned no rows for `SKU-OUTSIDE-REACH`".into(),
    })));
    match ending(&refused, Circumstances::default()) {
        Ending::Failed(text) => {
            assert!(text.contains("no rows"), "{text}");
            assert!(!text.contains("SKU-OUTSIDE-REACH"), "{text}");
        }
        other => panic!("expected a failure, got {other:?}"),
    }
}

/// Review F2: a checkpoint save that failed in the database stores what failed, not the
/// database's text.
#[test]
fn decision_a_failed_batch_save_stores_no_raw_cause() {
    let raw = "error returned from database: connection to 10.0.0.7:5432 refused";
    let failed = Err(EngineError::Engine(DecisionError::Hook(raw.into())));
    match ending(&failed, Circumstances::default()) {
        Ending::Failed(text) => {
            assert!(text.contains("saving a finished batch"), "{text}");
            assert!(!text.contains("10.0.0.7"), "{text}");
            assert!(!text.contains("database"), "{text}");
        }
        other => panic!("expected a failure, got {other:?}"),
    }
}

/// Review F3: only a quoted mention of the entity is scrubbed. A short key matching inside
/// other words or numbers leaves the reason as written.
#[test]
fn decision_a_short_entity_key_leaves_the_reason_intact() {
    let why = "14 usable bucket(s) of history is under the fit floor of 21";
    let refused = Err(EngineError::Engine(DecisionError::Input(InputError {
        input: "demand".into(),
        entity: "1".into(),
        why: why.into(),
    })));
    match ending(&refused, Circumstances::default()) {
        Ending::Failed(text) => assert!(text.ends_with(why), "{text}"),
        other => panic!("expected a failure, got {other:?}"),
    }
}

/// Review F4: a numeric key leaves numbers in the reason alone; only a quoted mention of
/// the key is scrubbed (platform reasons no longer name it at all).
#[test]
fn decision_a_numeric_entity_key_leaves_the_reason_intact() {
    let why = "14 usable bucket(s) of history is under the fit floor of 21";
    let refused = Err(EngineError::Engine(DecisionError::Input(InputError {
        input: "demand".into(),
        entity: "21".into(),
        why: why.into(),
    })));
    match ending(&refused, Circumstances::default()) {
        Ending::Failed(text) => assert!(text.ends_with(why), "{text}"),
        other => panic!("expected a failure, got {other:?}"),
    }
}
