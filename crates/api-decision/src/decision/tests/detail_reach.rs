//! Review I6 (ruling R32): per-entity run data is filtered by the caller's location reach.
//! The read honours the scope whatever the sink does, the Airhouse SELECT carries it, and the
//! binding that maps a run's entity key to the locations registry is the bound view's key.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;

use async_trait::async_trait;
use entity::decision_runs;
use oxy_airlayer_compat::{BoundView, EntityBinding};
use oxy_decision::DetailRow;
use oxy_decision::spec::EntitiesSpec;
use serde_json::json;
use uuid::Uuid;

use super::super::detail::{DetailFilter, DetailSink, DetailStatus};
use super::super::detail_airhouse::select_sql;
use super::super::reach::{
    Coverage, EntityScope, NOTE_UNBOUND, NOTE_WITHIN, bound_system, has_entity_rows,
    scope_sensitivity,
};
use super::super::read::{DetailQuery, read_detail};

/// Every entity's rows whatever it is asked, and what it was asked.
#[derive(Default)]
struct Unfiltered {
    asked: Mutex<Vec<DetailFilter>>,
}

#[async_trait]
impl DetailSink for Unfiltered {
    async fn write(&self, _: Uuid, _: Uuid, _: &[DetailRow]) -> Result<DetailStatus, String> {
        unreachable!("read only")
    }

    async fn read(&self, _: Uuid, _: Uuid, f: DetailFilter) -> Result<Vec<DetailRow>, String> {
        self.asked.lock().unwrap().push(f);
        Ok(["A", "B", "C"]
            .into_iter()
            .map(|e| DetailRow {
                candidate: 0,
                entity: e.into(),
                t: 0,
                field: "state.stock".into(),
                quantiles: BTreeMap::new(),
            })
            .collect())
    }
}

pub(super) fn run() -> decision_runs::Model {
    serde_json::from_value(json!({
        "run_id": "6f9619ff-8b86-d011-b42d-00c04fc964ff",
        "workspace_id": "6f9619ff-8b86-d011-b42d-00c04fc96400",
        "revision_id": "6f9619ff-8b86-d011-b42d-00c04fc96401",
        "decision_name": "restock",
        "app_slug": "restock",
        "environment": "production",
        "mode": "optimize",
        "status": "succeeded",
        "seed": 7,
        "spec_hash": "spec",
        "control_schema_revision": null,
        "module_hash": "module",
        "initial_state_hash": "initial",
        "current_parameters_hash": "current",
        "inputs_as_of": {},
        "parameter_space": {},
        "budgets": {},
        "request": {},
        "sensitivity": null,
        "batches_done": 1,
        "batches_planned": 1,
        "partial_reason": null,
        "detail_status": "written: 3 rows",
        "error": null,
        "queued_at": "2026-11-09T00:00:00+00:00",
        "started_at": "2026-11-09T00:00:01+00:00",
        "finished_at": "2026-11-09T00:00:02+00:00",
    }))
    .expect("a run row")
}

fn within(keys: &[&str]) -> EntityScope {
    EntityScope::Within(keys.iter().map(|k| k.to_string()).collect::<BTreeSet<_>>())
}

async fn seen(sink: &Unfiltered, scope: &EntityScope) -> (Vec<String>, Option<String>) {
    let view = read_detail(sink, &run(), DetailQuery::default(), scope, Coverage::Shown)
        .await
        .expect("read");
    (
        view.rows.into_iter().map(|r| r.entity).collect(),
        view.reach,
    )
}

#[tokio::test]
async fn decision_detail_reach_narrowed_reads_only_its_entities() {
    let sink = Unfiltered::default();
    let (entities, note) = seen(&sink, &within(&["B"])).await;
    assert_eq!(
        entities,
        ["B"],
        "the scope holds even over a sink that ignores it"
    );
    assert_eq!(note.as_deref(), Some(NOTE_WITHIN));
    let asked = sink.asked.lock().unwrap();
    assert_eq!(
        asked[0].within.as_deref(),
        Some(&["B".to_string()][..]),
        "the sink is asked for the scoped entities, so the limit counts only them"
    );
}

#[tokio::test]
async fn decision_detail_reach_everywhere_reads_every_entity_unchanged() {
    let sink = Unfiltered::default();
    let (entities, note) = seen(&sink, &EntityScope::All).await;
    assert_eq!(entities, ["A", "B", "C"]);
    assert_eq!(note, None);
    assert_eq!(sink.asked.lock().unwrap()[0].within, None);
}

#[tokio::test]
async fn decision_detail_reach_nothing_in_scope_reads_nothing() {
    for (scope, note) in [
        (within(&[]), NOTE_WITHIN),
        (EntityScope::Unbound, NOTE_UNBOUND),
    ] {
        let sink = Unfiltered::default();
        let (entities, said) = seen(&sink, &scope).await;
        assert!(entities.is_empty(), "{scope:?}: {entities:?}");
        assert_eq!(said.as_deref(), Some(note), "{scope:?}");
        assert!(
            sink.asked.lock().unwrap().is_empty(),
            "{scope:?}: nothing to read, so no read"
        );
    }
}

#[tokio::test]
async fn decision_detail_reach_an_entity_outside_reach_asked_by_name_is_not_returned() {
    let sink = Unfiltered::default();
    let q = DetailQuery {
        entity: Some("A".into()),
        ..Default::default()
    };
    let view = read_detail(&sink, &run(), q, &within(&["B"]), Coverage::Shown)
        .await
        .unwrap();
    assert!(
        view.rows.iter().all(|r| r.entity != "A"),
        "naming an entity does not widen the scope"
    );
    let asked = sink.asked.lock().unwrap();
    assert_eq!(asked[0].entity.as_deref(), Some("A"));
    assert_eq!(
        asked[0].within.as_deref(),
        Some(&["B".to_string()][..]),
        "both go to the SELECT, which ANDs them"
    );
}

#[test]
fn decision_detail_reach_select_sql_carries_the_scope() {
    let filter = DetailFilter {
        within: Some(vec!["SKU-1".into(), "it's".into()]),
        limit: 5,
        ..Default::default()
    };
    let sql = select_sql(Uuid::nil(), &filter);
    assert!(sql.contains("entity IN ('SKU-1', 'it''s')"), "{sql}");
}

fn bound(view: &str, key: &str, system: &str) -> BoundView {
    BoundView {
        view: view.into(),
        entity: "store".into(),
        key: key.into(),
        binding: EntityBinding {
            registry: "locations".into(),
            system: system.into(),
        },
    }
}

fn entities(key: &str) -> EntitiesSpec {
    EntitiesSpec {
        topic: "stores".into(),
        key: key.into(),
        filter: None,
    }
}

#[test]
fn decision_detail_reach_binding_is_the_bound_views_key() {
    let bound = [bound("stores", "restaurant_id", "toast")];
    assert_eq!(
        bound_system(&bound, "stores", &entities("restaurant_id")).as_deref(),
        Some("toast"),
        "a bare key qualifies to the topic's view"
    );
    assert_eq!(
        bound_system(&bound, "orders", &entities("stores.restaurant_id")).as_deref(),
        Some("toast"),
        "a qualified key names its own view"
    );
    assert_eq!(
        bound_system(&bound, "stores", &entities("region")),
        None,
        "another dimension of a bound view is not a place"
    );
    assert_eq!(
        bound_system(&bound, "skus", &entities("restaurant_id")),
        None,
        "an unbound view"
    );
}

#[test]
fn decision_detail_reach_override_echoes_are_scoped() {
    let mut s = Some(json!({
        "parameters": [],
        "overridden": [
            { "entity": "A", "parameter": "mode", "value": "sea" },
            { "entity": "B", "parameter": "mode", "value": "air" },
        ],
    }));
    assert!(has_entity_rows(&s));
    scope_sensitivity(&mut s, &within(&["B"]));
    assert_eq!(
        s.as_ref().unwrap()["overridden"],
        json!([{ "entity": "B", "parameter": "mode", "value": "air" }])
    );
    scope_sensitivity(&mut s, &EntityScope::Unbound);
    assert_eq!(s.as_ref().unwrap()["overridden"], json!([]));
    assert!(!has_entity_rows(&s));
    assert!(!has_entity_rows(&None));
}

/// The per-entity suggestion's rows follow the caller's reach.
#[test]
fn decision_detail_reach_per_entity_rows_are_scoped() {
    let mut s = Some(json!({
        "parameters": [],
        "per_entity": { "rows": [
            { "entity": "A", "parameter": "ad_spend", "live": 100, "suggested": 150 },
            { "entity": "B", "parameter": "ad_spend", "live": 200, "suggested": 175 },
        ] },
    }));
    assert!(has_entity_rows(&s));
    scope_sensitivity(&mut s, &within(&["B"]));
    let rows = &s.as_ref().unwrap()["per_entity"]["rows"];
    assert_eq!(rows.as_array().unwrap().len(), 1);
    assert_eq!(rows[0]["entity"], "B");
    scope_sensitivity(&mut s, &EntityScope::Unbound);
    assert!(!has_entity_rows(&s));
}

/// DE-12: a run whose detail retention removed answers without asking the sink, with the
/// status that says why, so the read neither costs an Airhouse query nor looks empty.
#[tokio::test]
async fn decision_detail_of_a_pruned_run_is_not_read() {
    let sink = Unfiltered::default();
    let mut pruned = run();
    pruned.detail_pruned_at = Some("2026-12-01T00:00:00+00:00".parse().unwrap());
    pruned.detail_status = Some("unavailable: pruned after 90 days".into());
    let view = read_detail(
        &sink,
        &pruned,
        DetailQuery::default(),
        &EntityScope::All,
        Coverage::Shown,
    )
    .await
    .unwrap();
    assert!(view.rows.is_empty());
    assert_eq!(
        view.detail_status.as_deref(),
        Some("unavailable: pruned after 90 days")
    );
    assert!(
        sink.asked.lock().unwrap().is_empty(),
        "the sink was not asked"
    );
}
