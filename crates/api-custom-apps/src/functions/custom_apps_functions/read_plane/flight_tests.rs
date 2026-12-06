use oxy_shared::read_plane::{
    INVALIDATION_VERSION, Invalidation, Plane, ReadSet, RelationKey, Scope,
};
use uuid::Uuid;

use super::*;
use crate::custom_apps_functions::read_plane::key::body_digest;

fn orders() -> RelationKey {
    RelationKey::new(Plane::Oltp, "production", Some("app_x"), Some("orders"))
}

fn reads(r: &[RelationKey]) -> ReadSet {
    ReadSet {
        relations: r.iter().cloned().collect(),
        ..ReadSet::default()
    }
}

fn write(project: u128, scope: Scope) -> Invalidation {
    Invalidation {
        v: INVALIDATION_VERSION,
        project_id: Uuid::from_u128(project),
        source: "function".into(),
        scope,
    }
}

#[test]
fn a_write_after_the_snapshot_to_a_relation_read_refuses_the_store() {
    let mut g = Generations::default();
    let project = Uuid::from_u128(1);
    let since = g.snapshot();
    assert!(!g.moved_since(project, since, &reads(&[orders()])));
    g.record(&write(1, Scope::Relations(vec![orders()])));
    assert!(g.moved_since(project, since, &reads(&[orders()])));
    let after = g.snapshot();
    assert!(
        !g.moved_since(project, after, &reads(&[orders()])),
        "a run that began after the write read it"
    );
}

#[test]
fn a_write_elsewhere_does_not_refuse_the_store() {
    let mut g = Generations::default();
    let since = g.snapshot();
    let customers = RelationKey::new(Plane::Oltp, "production", Some("app_x"), Some("customers"));
    g.record(&write(1, Scope::Relations(vec![customers])));
    g.record(&write(2, Scope::Project));
    assert!(!g.moved_since(Uuid::from_u128(1), since, &reads(&[orders()])));
    assert!(g.moved_since(Uuid::from_u128(2), since, &reads(&[orders()])));
}

#[test]
fn a_lake_sweep_without_names_moves_every_lake_relation() {
    let mut g = Generations::default();
    let since = g.snapshot();
    g.record(&write(
        1,
        Scope::Lake {
            since: 0,
            newest: 1,
            changed: None,
        },
    ));
    let lake = RelationKey::new(Plane::Lake, "lake", Some("s"), Some("t"));
    assert!(g.moved_since(Uuid::from_u128(1), since, &reads(&[lake])));
    assert!(!g.moved_since(Uuid::from_u128(1), since, &reads(&[orders()])));
}

#[test]
fn a_snapshot_older_than_the_log_or_a_reset_is_refused() {
    let mut g = Generations::default();
    let project = Uuid::from_u128(1);
    let since = g.snapshot();
    for _ in 0..=MAX_LOGGED {
        g.record(&write(2, Scope::Project));
    }
    assert!(
        g.moved_since(project, since, &reads(&[])),
        "what the log forgot cannot be ruled out"
    );
    let since = g.snapshot();
    g.reset();
    assert!(g.moved_since(project, since, &reads(&[])));
    assert!(!g.moved_since(project, g.snapshot(), &reads(&[])));
}

#[tokio::test]
async fn a_follower_wakes_when_its_leader_is_done() {
    let key = crate::custom_apps_functions::read_plane::FnCacheKey {
        project_id: Uuid::nil(),
        app_id: Uuid::nil(),
        env: "production".into(),
        pin_scope: String::new(),
        build_id: Uuid::nil(),
        function: "f".into(),
        viewer: [0; 32],
        body: body_digest(b""),
    };
    let mut in_flight = InFlight::default();
    let leading = in_flight
        .follow_or_lead(&key)
        .expect_err("the first caller leads");
    let follow = in_flight.follow_or_lead(&key).expect("the second follows");
    let waiting = tokio::spawn(leader_done(follow));
    in_flight.finish(&key, leading.id);
    drop(leading);
    waiting.await.expect("the follower wakes");
    assert!(
        in_flight.follow_or_lead(&key).is_err(),
        "with the leader done the next caller leads"
    );
}

#[test]
fn an_older_leader_finishing_leaves_a_newer_one() {
    let key = crate::custom_apps_functions::read_plane::FnCacheKey {
        project_id: Uuid::nil(),
        app_id: Uuid::nil(),
        env: "production".into(),
        pin_scope: String::new(),
        build_id: Uuid::nil(),
        function: "f".into(),
        viewer: [0; 32],
        body: body_digest(b""),
    };
    let mut in_flight = InFlight::default();
    let first = in_flight.follow_or_lead(&key).expect_err("leads");
    in_flight.clear();
    let second = in_flight
        .follow_or_lead(&key)
        .expect_err("leads after a reset");
    in_flight.finish(&key, first.id);
    assert!(
        in_flight.follow_or_lead(&key).is_ok(),
        "the newer leader stays"
    );
    in_flight.finish(&key, second.id);
    assert!(in_flight.follow_or_lead(&key).is_err());
}
