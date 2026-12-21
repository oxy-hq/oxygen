use super::*;
use ::airhouse::admin::limits::{LimitView, TenantLimits};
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

fn limits(c: Option<i64>) -> LimitOverrides {
    LimitOverrides {
        max_concurrent_queries: c,
        ..Default::default()
    }
}

fn change(previous: Option<i64>, now: Option<i64>) -> LimitsChange {
    LimitsChange {
        previous: limits(previous),
        now: TenantLimits {
            tenant: "oxy-ws-1".into(),
            overrides: limits(now),
            default: LimitView::default(),
            ceiling: LimitView::default(),
            effective: LimitView::default(),
            updated_at: None,
        },
    }
}

const WS: Uuid = Uuid::from_u128(1);
const ORG: Uuid = Uuid::from_u128(2);

#[test]
fn a_change_records_the_old_and_the_new_override_and_the_tenant() {
    let e = limits_entry(
        &actor(),
        WS,
        Some(ORG),
        &limits(Some(2)),
        &Ok(change(Some(8), Some(2))),
    );
    assert_eq!(e.action, "airhouse.limits_set");
    assert_eq!(e.outcome, Outcome::Success);
    assert_eq!(e.workspace_id, Some(WS));
    assert_eq!(e.org_id, Some(ORG));
    assert_eq!(e.target_type.as_deref(), Some("airhouse_limits"));
    assert_eq!(e.target_id.as_deref(), Some(WS.to_string().as_str()));
    assert_eq!(e.target_label.as_deref(), Some("oxy-ws-1"));
    assert_eq!(e.metadata["tenant"], "oxy-ws-1");
    assert_eq!(e.metadata["old"]["max_concurrent_queries"], 8);
    assert_eq!(e.metadata["new"]["max_concurrent_queries"], 2);
    assert!(e.metadata["new"]["query_timeout_secs"].is_null());
    assert_eq!(e.reason, None);
}

#[test]
fn clearing_an_override_records_the_new_one_as_empty() {
    let e = limits_entry(
        &actor(),
        WS,
        Some(ORG),
        &limits(None),
        &Ok(change(Some(8), None)),
    );
    assert_eq!(e.metadata["old"]["max_concurrent_queries"], 8);
    assert!(e.metadata["new"]["max_concurrent_queries"].is_null());
}

#[test]
fn a_refused_change_records_what_was_asked_and_the_reason() {
    let out = Err((
        StatusCode::BAD_REQUEST,
        "max_result_rows must be at most 5 (got 6)".to_string(),
    ));
    let asked = LimitOverrides {
        max_result_rows: Some(6),
        ..Default::default()
    };
    let e = limits_entry(&actor(), WS, Some(ORG), &asked, &out);
    assert_eq!(e.outcome, Outcome::Failure);
    let reason = e.reason.as_deref().unwrap();
    assert!(
        reason.contains("400") && reason.contains("max_result_rows must be at most 5"),
        "{reason}"
    );
    assert_eq!(e.metadata["requested"]["max_result_rows"], 6);
    assert_eq!(e.target_type.as_deref(), Some("airhouse_limits"));
    assert_eq!(e.workspace_id, Some(WS));
}

#[test]
fn an_old_engine_is_on_the_record_with_its_status() {
    let out = Err((
        StatusCode::NOT_IMPLEMENTED,
        "This Airhouse version has no per-tenant limits.".to_string(),
    ));
    let e = limits_entry(&actor(), WS, None, &limits(Some(1)), &out);
    assert_eq!(e.outcome, Outcome::Failure);
    assert!(e.reason.as_deref().unwrap().contains("501"));
}

#[test]
fn a_workspace_with_no_org_records_none() {
    let e = limits_entry(&actor(), WS, None, &limits(None), &Ok(change(None, None)));
    assert_eq!(e.org_id, None);
}

#[test]
fn the_actor_is_the_staff_member() {
    let e = limits_entry(
        &actor(),
        WS,
        Some(ORG),
        &limits(None),
        &Ok(change(None, None)),
    );
    assert_eq!(e.actor_user_id, Some(Uuid::from_u128(7)));
}
