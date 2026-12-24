use super::*;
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

fn pause() -> MaintenanceBody {
    MaintenanceBody {
        paused: true,
        reason: Some("incident 42".into()),
        paused_until: None,
    }
}

fn state(paused: bool) -> TenantMaintenance {
    TenantMaintenance {
        tenant: "oxy-ws-1".into(),
        paused,
        reason: paused.then(|| "incident 42".to_string()),
        ..Default::default()
    }
}

#[test]
fn a_pause_records_the_tenant_and_the_reason() {
    let e = maintenance_entry(
        &actor(),
        WS,
        Some(ORG),
        &Intent::of(&pause()),
        &Ok(state(true)),
    );
    assert_eq!(e.action, "airhouse.maintenance_paused");
    assert_eq!(e.outcome, Outcome::Success);
    assert_eq!(e.workspace_id, Some(WS));
    assert_eq!(e.org_id, Some(ORG));
    assert_eq!(e.target_type.as_deref(), Some("airhouse_maintenance"));
    assert_eq!(e.target_label.as_deref(), Some("oxy-ws-1"));
    assert_eq!(e.metadata["reason"], "incident 42");
}

#[test]
fn a_resume_and_a_run_have_their_own_actions() {
    let resume = Intent::of(&MaintenanceBody::default());
    for (intent, action) in [
        (resume, "airhouse.maintenance_resumed"),
        (Intent::Run, "airhouse.maintenance_run_requested"),
    ] {
        let e = maintenance_entry(&actor(), WS, None, &intent, &Ok(state(false)));
        assert_eq!(e.action, action);
        assert_eq!(e.org_id, None);
    }
}

#[test]
fn a_failure_records_what_was_asked_and_why() {
    let out = Err((StatusCode::BAD_GATEWAY, "Could not reach Airhouse".into()));
    let e = maintenance_entry(&actor(), WS, Some(ORG), &Intent::of(&pause()), &out);
    assert_eq!(e.outcome, Outcome::Failure);
    assert_eq!(e.metadata["requested"]["reason"], "incident 42");
    assert!(
        e.reason
            .as_deref()
            .unwrap()
            .contains("Could not reach Airhouse")
    );
}
