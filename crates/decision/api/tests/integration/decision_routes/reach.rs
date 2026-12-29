//! Detail is filtered by the caller's location reach (ruling R32, review I6), against a real
//! database: the reach is `reach_for_viewer` over real positions, and a narrowed caller's
//! entity keys are what the bound system calls their places (`location_external_ids`). The
//! sink and the binding are stand-ins: no Airhouse here, and the semantic binding is
//! `bound_system`'s, unit-tested on its own.

use std::collections::BTreeMap;

use async_trait::async_trait;
use chrono::Utc;
use entity::{
    decision_runs, location_external_ids, locations, org_members, org_role_members, org_roles,
    users,
};
use oxy_api_decision::decision::detail::{DetailFilter, DetailSink, DetailStatus};
use oxy_api_decision::decision::reach::{
    EntityPlaces, NOTE_AGGREGATES_HIDDEN, NOTE_AGGREGATES_UNCONFIRMED, NOTE_UNBOUND, coverage,
    entity_scope, scope_view,
};
use oxy_api_decision::decision::read::{self, DetailQuery};
use oxy_api_decision::decision::store::{Claimant, NewCandidate, Outcome, finish_run, get_run};
use oxy_authz::AuthenticatedUser;
use oxy_decision::DetailRow;
use sea_orm::{ActiveModelTrait, ActiveValue::Set, DatabaseConnection};
use serde_json::{Value, json};
use uuid::Uuid;

use super::harness::setup;
use crate::decision_lifecycle::seed::{self, World};

mod group;
mod list;
mod live;
mod poll;
mod scopes;
mod search;

const SYSTEM: &str = "toast";

/// Every entity's rows, honouring the filter as the Airhouse SQL does.
struct Rows;

#[async_trait]
impl DetailSink for Rows {
    async fn write(&self, _: Uuid, _: Uuid, _: &[DetailRow]) -> Result<DetailStatus, String> {
        unreachable!("read only")
    }

    async fn read(&self, _: Uuid, _: Uuid, f: DetailFilter) -> Result<Vec<DetailRow>, String> {
        Ok(["SKU-1", "SKU-2", "SKU-3"]
            .into_iter()
            .filter(|e| f.within.as_ref().is_none_or(|w| w.iter().any(|k| k == e)))
            .map(|e| DetailRow {
                candidate: 0,
                entity: e.to_string(),
                t: 0,
                field: "state.stock".into(),
                quantiles: BTreeMap::new(),
            })
            .collect())
    }
}

/// The run's entity key is bound to the locations registry through `toast`, or not at all;
/// and the run's entities.
struct Bound(Option<&'static str>, &'static [&'static str]);

const RUN_ENTITIES: &[&str] = &["SKU-1", "SKU-2", "SKU-3"];

#[async_trait]
impl EntityPlaces for Bound {
    async fn system_of(&self, _: &decision_runs::Model) -> Result<Option<String>, String> {
        Ok(self.0.map(str::to_string))
    }

    async fn entities_of(&self, _: &decision_runs::Model) -> Result<Vec<String>, String> {
        Ok(self.1.iter().map(|e| e.to_string()).collect())
    }
    fn apps(&self) -> &dyn oxy_surface_core::decision_ports::DecisionApps {
        crate::no_runtime::apps()
    }
}

/// Bound through `toast`, but the run's entities cannot be listed (the warehouse is down).
struct Unlistable;

#[async_trait]
impl EntityPlaces for Unlistable {
    async fn system_of(&self, _: &decision_runs::Model) -> Result<Option<String>, String> {
        Ok(Some(SYSTEM.into()))
    }

    async fn entities_of(&self, _: &decision_runs::Model) -> Result<Vec<String>, String> {
        Err("warehouse unreachable".into())
    }
    fn apps(&self) -> &dyn oxy_surface_core::decision_ports::DecisionApps {
        crate::no_runtime::apps()
    }
}

async fn user(db: &DatabaseConnection, org: Uuid, label: &str) -> AuthenticatedUser {
    let id = Uuid::new_v4();
    let model = users::ActiveModel {
        id: Set(id),
        email: Set(Some(format!("{label}-{id}@example.com"))),
        name: Set(label.into()),
        picture: Set(None),
        email_verified: Set(true),
        ..Default::default()
    }
    .insert(db)
    .await
    .expect("seed user");
    org_members::ActiveModel {
        id: Set(Uuid::new_v4()),
        org_id: Set(org),
        user_id: Set(id),
        role: Set(org_members::OrgRole::Member),
        ..Default::default()
    }
    .insert(db)
    .await
    .expect("seed membership");
    oxy_authn::authenticated_user_from_row(model)
}

/// A store the bound system calls `key`.
async fn store(db: &DatabaseConnection, org: Uuid, key: &str) -> Uuid {
    let now = Utc::now().fixed_offset();
    let id = Uuid::new_v4();
    locations::ActiveModel {
        id: Set(id),
        org_id: Set(org),
        name: Set(format!("Store {key}")),
        status: Set("open".into()),
        timezone: Set("UTC".into()),
        external_id: Set(None),
        parent_id: Set(None),
        kind: Set(None),
        created_at: Set(now),
        updated_at: Set(now),
    }
    .insert(db)
    .await
    .expect("seed location");
    location_external_ids::ActiveModel {
        org_id: Set(org),
        location_id: Set(id),
        system: Set(SYSTEM.into()),
        external_id: Set(key.into()),
        set_by: Set(None),
        set_at: Set(now),
    }
    .insert(db)
    .await
    .expect("seed external id");
    id
}

/// `user` holds a location-scoped position at `location`, and nowhere else.
async fn assign(db: &DatabaseConnection, org: Uuid, user: Uuid, location: Uuid) {
    let now = Utc::now().fixed_offset();
    let role = Uuid::new_v4();
    org_roles::ActiveModel {
        id: Set(role),
        org_id: Set(org),
        name: Set(format!("Store Manager {role}")),
        scope: Set("location".into()),
        created_at: Set(now),
        updated_at: Set(now),
    }
    .insert(db)
    .await
    .expect("seed role");
    org_role_members::ActiveModel {
        id: Set(Uuid::new_v4()),
        org_id: Set(org),
        role_id: Set(role),
        user_id: Set(user),
        location_id: Set(Some(location)),
        ..Default::default()
    }
    .insert(db)
    .await
    .expect("seed position");
}

async fn run_of(db: &DatabaseConnection, w: &World) -> decision_runs::Model {
    let run_id = seed::queue(db, w, "optimize").await;
    oxy_api_decision::decision::store::get_run(db, run_id)
        .await
        .expect("read the run")
        .expect("the run exists")
}

async fn entities_seen(
    db: &DatabaseConnection,
    w: &World,
    who: &AuthenticatedUser,
    run: &decision_runs::Model,
    places: &Bound,
) -> (Vec<String>, Option<String>) {
    let scope = entity_scope(db, w.org, who, run, places)
        .await
        .expect("resolve the scope");
    let coverage = coverage(run, &scope, places).await;
    let view = read::read_detail(&Rows, run, DetailQuery::default(), &scope, coverage)
        .await
        .expect("read the detail");
    let entities = view.rows.into_iter().map(|r| r.entity).collect();
    (entities, view.reach)
}

#[tokio::test(flavor = "multi_thread")]
async fn decision_detail_is_filtered_by_the_callers_location_reach() {
    let (db, w) = setup().await;
    let first = store(&db, w.org, "SKU-1").await;
    store(&db, w.org, "SKU-2").await;
    let narrowed = user(&db, w.org, "store-manager").await;
    assign(&db, w.org, narrowed.id, first).await;
    let org_wide = user(&db, w.org, "office").await;
    let run = run_of(&db, &w).await;
    let bound = Bound(Some(SYSTEM), RUN_ENTITIES);

    let (seen, note) = entities_seen(&db, &w, &narrowed, &run, &bound).await;
    assert_eq!(
        seen,
        ["SKU-1"],
        "only the entity at the caller's one location"
    );
    assert!(note.is_some(), "the response says it was limited");

    let (seen, note) = entities_seen(&db, &w, &org_wide, &run, &bound).await;
    assert_eq!(
        seen,
        ["SKU-1", "SKU-2", "SKU-3"],
        "org-wide reach: every entity"
    );
    assert_eq!(note, None, "nothing filtered, nothing said");
}

#[tokio::test(flavor = "multi_thread")]
async fn decision_detail_of_unbound_entities_is_empty_for_a_narrowed_caller() {
    let (db, w) = setup().await;
    let first = store(&db, w.org, "SKU-1").await;
    let narrowed = user(&db, w.org, "store-manager").await;
    assign(&db, w.org, narrowed.id, first).await;
    let org_wide = user(&db, w.org, "office").await;
    let run = run_of(&db, &w).await;
    let unbound = Bound(None, RUN_ENTITIES);

    let (seen, note) = entities_seen(&db, &w, &narrowed, &run, &unbound).await;
    assert!(seen.is_empty(), "{seen:?}");
    assert_eq!(note.as_deref(), Some(NOTE_UNBOUND));

    let (seen, _) = entities_seen(&db, &w, &org_wide, &run, &unbound).await;
    assert_eq!(
        seen.len(),
        3,
        "an org-wide caller is not narrowed by the binding"
    );
}

/// Two candidates' rows for every entity, honouring the filter as the Airhouse SQL does.
struct TwoCandidates;

#[async_trait]
impl DetailSink for TwoCandidates {
    async fn write(&self, _: Uuid, _: Uuid, _: &[DetailRow]) -> Result<DetailStatus, String> {
        unreachable!("read only")
    }

    async fn read(&self, _: Uuid, _: Uuid, f: DetailFilter) -> Result<Vec<DetailRow>, String> {
        let rows = (Rows
            .read(Uuid::nil(), Uuid::nil(), f.clone())
            .await?
            .into_iter())
        .flat_map(|r| {
            [0, 1].map(|candidate| DetailRow {
                candidate,
                ..r.clone()
            })
        })
        .filter(|r| f.candidate.is_none_or(|c| c as usize == r.candidate))
        .collect();
        Ok(rows)
    }
}

/// `(candidate, entity)` of every detail row `who` gets, and the note.
async fn ranked_detail(
    (db, w): (&DatabaseConnection, &World),
    who: &AuthenticatedUser,
    run: &decision_runs::Model,
    candidate: Option<u32>,
) -> (Vec<(usize, String)>, String) {
    let places = Bound(Some(SYSTEM), &["SKU-1", "SKU-2"]);
    let scope = entity_scope(db, w.org, who, run, &places).await.unwrap();
    let coverage = coverage(run, &scope, &places).await;
    let q = DetailQuery {
        candidate,
        ..Default::default()
    };
    let view = read::read_detail(&TwoCandidates, run, q, &scope, coverage)
        .await
        .expect("read the detail");
    let rows = view
        .rows
        .into_iter()
        .map(|r| (r.candidate, r.entity))
        .collect();
    (rows, view.reach.unwrap_or_default())
}

/// Review I1 (R35, B15): the detail's candidate numbers are the stored ordinals, best first,
/// so a caller the run reaches past gets the baseline's rows only, with the note; asking
/// for another candidate answers nothing. A covering caller sees every candidate.
#[tokio::test(flavor = "multi_thread")]
async fn decision_detail_gives_a_caller_the_run_reaches_past_the_baseline_only() {
    let (db, w) = setup().await;
    let first = store(&db, w.org, "SKU-1").await;
    store(&db, w.org, "SKU-2").await;
    let narrowed = user(&db, w.org, "store-manager").await;
    assign(&db, w.org, narrowed.id, first).await;
    let org_wide = user(&db, w.org, "office").await;
    let run = run_of(&db, &w).await;

    let (rows, note) = ranked_detail((&db, &w), &narrowed, &run, None).await;
    assert_eq!(rows, [(0, "SKU-1".to_string())], "{note}");
    assert!(note.contains(NOTE_AGGREGATES_HIDDEN), "{note}");
    let (rows, note) = ranked_detail((&db, &w), &narrowed, &run, Some(1)).await;
    assert!(rows.is_empty(), "{rows:?}");
    assert!(note.contains(NOTE_AGGREGATES_HIDDEN), "{note}");

    let (rows, note) = ranked_detail((&db, &w), &org_wide, &run, None).await;
    assert_eq!(rows.len(), 6, "every candidate of every entity: {rows:?}");
    assert_eq!(note, "", "nothing withheld");
    let (rows, _) = ranked_detail((&db, &w), &org_wide, &run, Some(1)).await;
    assert_eq!(rows.len(), 3, "{rows:?}");
}
