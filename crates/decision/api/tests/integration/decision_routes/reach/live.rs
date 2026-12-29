//! `PUT …/live-parameters` under a narrowed caller (DE-27): the entities written are held to
//! the same reach a run's rows are read under. The org has no OLTP store here, so a write
//! that passes the reach is told so, and one the reach refuses never gets that far.

use axum::http::{Method, StatusCode};
use entity::org_members::OrgRole;

use super::super::harness::{call, guest_id, set_guest_role};
use super::super::semantics::compile_model;
use super::*;
use crate::decision_lifecycle::backtest::with_definition;

/// The world with `ship_qty` settable per entity, and the guest narrowed to SKU-1's store.
async fn narrowed_world() -> (DatabaseConnection, World) {
    let (db, w) = setup().await;
    oxy_oltp::migration::up(&db)
        .await
        .expect("the org store registry");
    let mut def = seed::definition();
    def["parameters"]["ship_qty"]["per_entity"] = json!(true);
    with_definition(&db, &w, def).await;
    let first = store(&db, w.org, "SKU-1").await;
    store(&db, w.org, "SKU-2").await;
    assign(&db, w.org, guest_id(&db, &w).await, first).await;
    (db, w)
}

/// The guest writes `ship_qty` for `entities`; the status and the error's words.
async fn put(w: &World, entities: &[&str]) -> (StatusCode, String) {
    let uri = format!(
        "/projects/{}/decisions/{}/live-parameters",
        w.workspace,
        seed::DECISION
    );
    let values: Vec<Value> = (entities.iter())
        .map(|e| json!({ "entity": e, "parameter": "ship_qty", "value": 4 }))
        .collect();
    let body = json!({ "app": seed::APP, "values": values });
    let (status, json) = call(Method::PUT, &uri, Some(body)).await;
    (status, json["message"].as_str().unwrap_or_default().into())
}

const PASSED: &str = "this org has no OLTP store";

#[tokio::test(flavor = "multi_thread")]
async fn decision_live_write_is_held_to_the_callers_location_reach() {
    let (db, w) = narrowed_world().await;
    compile_model(&db, &w, true).await;

    let (status, why) = put(&w, &["SKU-1"]).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(why.contains(PASSED), "inside the caller's reach: {why}");

    let (status, why) = put(&w, &["SKU-1", "SKU-2"]).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(
        why.contains("`SKU-2` is outside your reach") && !why.contains("SKU-1"),
        "{why}"
    );
    assert!(!why.contains(PASSED), "nothing was written: {why}");
}

#[tokio::test(flavor = "multi_thread")]
async fn decision_live_write_of_unbound_entities_is_refused_to_a_narrowed_caller() {
    let (db, w) = narrowed_world().await;
    compile_model(&db, &w, false).await;
    // An org Owner administers the app, so a position does not narrow them.
    set_guest_role(&db, &w, OrgRole::Owner).await;
    let (_, why) = put(&w, &["SKU-1"]).await;
    assert!(why.contains(PASSED), "{why}");

    set_guest_role(&db, &w, OrgRole::Member).await;
    let (status, why) = put(&w, &["SKU-1"]).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(why.contains("`SKU-1` is outside your reach"), "{why}");
}

/// A reach that cannot be told writes nothing.
#[tokio::test(flavor = "multi_thread")]
async fn decision_live_write_fails_when_the_model_will_not_load() {
    let (_db, w) = narrowed_world().await;
    let (status, why) = put(&w, &["SKU-1"]).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{why}");
    assert!(why.contains("resolving the caller's reach"), "{why}");
}
