use super::*;
use crate::admin::airhouse::inner::{PodDiagnosis, PodOutcome};
use oxy_surface_core::audit::Outcome;

fn actor() -> RequestActor {
    RequestActor::session(oxy_authz::AuthenticatedUser {
        id: Uuid::from_u128(7),
        email: Some("staff@oxy.tech".into()),
        name: "Staff".into(),
        picture: None,
        status: oxy_authz::UserStatus::Active,
        credential: None,
    })
}

const WS: Uuid = Uuid::from_u128(1);
const ORG: Uuid = Uuid::from_u128(2);

fn answer(state: DiagnosisState, pods: &[(&str, PodOutcome)]) -> Diagnosis {
    Diagnosis {
        tenant: "oxy-ws-1".into(),
        state,
        until: (state == DiagnosisState::On).then(|| "2026-12-21T09:15:00Z".to_string()),
        remaining_seconds: None,
        default_minutes: 5,
        max_minutes: 30,
        log_target: "airhouse::diagnostics",
        pods: pods
            .iter()
            .map(|(pod, outcome)| PodDiagnosis {
                pod: pod.to_string(),
                pod_address: "10.0.0.1:8080".into(),
                outcome: *outcome,
                types: vec![],
                until: None,
                remaining_seconds: None,
                entries_emitted: None,
                entries_dropped: None,
                message: None,
            })
            .collect(),
        pool_errors: vec![],
    }
}

#[test]
fn turning_on_records_the_tenant_the_minutes_and_every_pod() {
    let d = answer(
        DiagnosisState::On,
        &[("dp-0", PodOutcome::On), ("dp-1", PodOutcome::Idle)],
    );
    let e = diagnosis_entry(
        &actor(),
        WS,
        Some(ORG),
        Intent::On { minutes: Some(10) },
        &Ok(d),
    );
    assert_eq!(e.action, "airhouse.diagnosis_on");
    assert_eq!(e.outcome, Outcome::Success);
    assert_eq!(e.workspace_id, Some(WS));
    assert_eq!(e.org_id, Some(ORG));
    assert_eq!(e.actor_user_id, Some(Uuid::from_u128(7)));
    assert_eq!(e.target_type.as_deref(), Some("airhouse_diagnosis"));
    assert_eq!(e.target_id.as_deref(), Some(WS.to_string().as_str()));
    assert_eq!(e.target_label.as_deref(), Some("oxy-ws-1"));
    assert_eq!(e.metadata["tenant"], "oxy-ws-1");
    assert_eq!(e.metadata["minutes"], 10);
    assert_eq!(e.metadata["state"], "on");
    assert_eq!(e.metadata["until"], "2026-12-21T09:15:00Z");
    assert_eq!(e.metadata["pods"][0]["pod"], "dp-0");
    assert_eq!(e.metadata["pods"][0]["outcome"], "on");
    assert_eq!(e.metadata["pods"][1]["outcome"], "idle");
    assert_eq!(e.reason, None);
}

#[test]
fn no_minutes_asked_is_recorded_as_none_and_not_as_the_default() {
    let d = answer(DiagnosisState::On, &[("dp-0", PodOutcome::On)]);
    let e = diagnosis_entry(&actor(), WS, None, Intent::On { minutes: None }, &Ok(d));
    assert!(e.metadata["minutes"].is_null());
    assert_eq!(e.org_id, None);
}

#[test]
fn turning_off_has_its_own_action_and_succeeds_on_off() {
    let d = answer(DiagnosisState::Off, &[("dp-0", PodOutcome::Off)]);
    let e = diagnosis_entry(&actor(), WS, Some(ORG), Intent::Off, &Ok(d));
    assert_eq!(e.action, "airhouse.diagnosis_off");
    assert_eq!(e.outcome, Outcome::Success);
    assert!(e.metadata["minutes"].is_null());
}

#[test]
fn an_engine_that_did_not_take_it_is_a_failure_with_the_state_as_the_reason() {
    for (state, outcome, word) in [
        (
            DiagnosisState::Unsupported,
            PodOutcome::Unsupported,
            "unsupported",
        ),
        (
            DiagnosisState::Forbidden,
            PodOutcome::Forbidden,
            "forbidden",
        ),
        (DiagnosisState::Idle, PodOutcome::Idle, "idle"),
        (
            DiagnosisState::Unreachable,
            PodOutcome::Unreachable,
            "unreachable",
        ),
        (
            DiagnosisState::Unavailable,
            PodOutcome::Unavailable,
            "unavailable",
        ),
        (DiagnosisState::Rejected, PodOutcome::Rejected, "rejected"),
    ] {
        let e = diagnosis_entry(
            &actor(),
            WS,
            Some(ORG),
            Intent::On { minutes: Some(5) },
            &Ok(answer(state, &[("dp-0", outcome)])),
        );
        assert_eq!(e.outcome, Outcome::Failure, "{word}");
        assert!(e.reason.as_deref().unwrap().contains(word), "{word}");
        // What the pods said is still on the row.
        assert_eq!(e.metadata["pods"][0]["outcome"], word);
    }
}

#[test]
fn off_that_found_the_switch_still_on_is_a_failure() {
    let d = answer(DiagnosisState::On, &[("dp-0", PodOutcome::On)]);
    let e = diagnosis_entry(&actor(), WS, None, Intent::Off, &Ok(d));
    assert_eq!(e.outcome, Outcome::Failure);
}

#[test]
fn a_request_oxy_refused_records_what_was_asked_and_why() {
    let out = Err((
        StatusCode::BAD_REQUEST,
        "minutes must be from 1 to 30 (got 99)".to_string(),
    ));
    let e = diagnosis_entry(
        &actor(),
        WS,
        Some(ORG),
        Intent::On { minutes: Some(99) },
        &out,
    );
    assert_eq!(e.outcome, Outcome::Failure);
    assert_eq!(e.metadata["requested_minutes"], 99);
    let reason = e.reason.as_deref().unwrap();
    assert!(
        reason.contains("400") && reason.contains("got 99"),
        "{reason}"
    );
    assert_eq!(e.action, "airhouse.diagnosis_on");
    assert_eq!(e.target_label.as_deref(), Some(""));
}
