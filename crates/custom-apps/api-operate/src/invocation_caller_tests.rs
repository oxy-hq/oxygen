use chrono::Utc;
use entity::app_function_invocations as invocations;
use uuid::Uuid;

use super::*;

fn row(mode: &str, user: Option<Uuid>, token: Option<Uuid>) -> invocations::Model {
    invocations::Model {
        id: Uuid::new_v4(),
        app_id: Uuid::new_v4(),
        build_id: Uuid::new_v4(),
        function_name: "f".into(),
        mode: mode.into(),
        user_id: user,
        status: "success".into(),
        duration_ms: None,
        error: None,
        cancel_requested_at: None,
        created_at: Utc::now().fixed_offset(),
        idempotency_key: None,
        result_body: None,
        request_hash: None,
        result_status: None,
        failure_fingerprint: None,
        environment: "production".into(),
        credential_token_id: token,
        error_kind: None,
        parent_invocation_id: None,
    }
}

fn labels(users: &[(Uuid, &str)], tokens: &[(Uuid, &str)]) -> Labels {
    Labels {
        users: users.iter().map(|(id, l)| (*id, l.to_string())).collect(),
        tokens: tokens.iter().map(|(id, l)| (*id, l.to_string())).collect(),
    }
}

#[test]
fn a_person_is_a_user_with_their_label() {
    let ana = Uuid::new_v4();
    let caller = caller_of(
        &row("route", Some(ana), None),
        &labels(&[(ana, "ana@oxy.tech")], &[]),
    );
    assert_eq!(
        caller,
        Some(InvocationCaller {
            kind: "user",
            label: Some("ana@oxy.tech".into())
        })
    );
}

#[test]
fn a_credential_wins_over_the_person_it_acts_as() {
    let (ana, token) = (Uuid::new_v4(), Uuid::new_v4());
    let labels = labels(&[(ana, "ana@oxy.tech")], &[(token, "agent-2026-12-20")]);
    let caller = caller_of(&row("route", Some(ana), Some(token)), &labels);
    assert_eq!(
        caller,
        Some(InvocationCaller {
            kind: "token",
            label: Some("agent-2026-12-20".into())
        })
    );
}

#[test]
fn a_person_or_token_whose_row_is_gone_keeps_its_kind_and_loses_its_label() {
    let gone = Uuid::new_v4();
    let none = Labels::default();
    assert_eq!(
        caller_of(&row("route", Some(gone), None), &none).map(|c| (c.kind, c.label)),
        Some(("user", None))
    );
    assert_eq!(
        caller_of(&row("route", None, Some(gone)), &none).map(|c| (c.kind, c.label)),
        Some(("token", None))
    );
}

#[test]
fn the_system_starts_a_schedule_webhook_event_task_or_airway_run_and_nothing_else_is_guessed() {
    let none = Labels::default();
    for mode in ["schedule", "webhook", "event", "task", "airway"] {
        assert_eq!(
            caller_of(&row(mode, None, None), &none),
            Some(InvocationCaller {
                kind: "system",
                label: None
            }),
            "{mode}"
        );
    }
    for mode in ["route", "manual", "call"] {
        assert_eq!(caller_of(&row(mode, None, None), &none), None, "{mode}");
    }
}

/// Every mode the system starts without a person behind it reads as `system`,
/// an inbound email's included.
#[test]
fn a_mail_run_is_the_system() {
    for mode in ["schedule", "webhook", "event", "task", "airway", "mail"] {
        assert_eq!(
            caller_of(&row(mode, None, None), &Labels::default()),
            Some(InvocationCaller {
                kind: "system",
                label: None
            }),
            "{mode}"
        );
    }
}
