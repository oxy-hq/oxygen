//! What `reach::Scopes` may share between runs, and that a group's views are the poll's
//! (DE-27). A scope kept under too narrow a key would hand one run's reach to another.

use entity::app_members;
use oxy_api_decision::decision::group;
use oxy_api_decision::decision::reach::{EntityScope, Scopes};
use oxy_api_decision::decision::store::pinned_entities;

use super::group::{BOTH, backtest_of, finished, side};
use super::*;

/// Every question a scope depends on is `self.0`'s; the entities of any other workspace,
/// revision or decision are not bound.
struct BoundFor(decision_runs::Model);

#[async_trait]
impl EntityPlaces for BoundFor {
    async fn system_of(&self, run: &decision_runs::Model) -> Result<Option<String>, String> {
        let key =
            |r: &decision_runs::Model| (r.workspace_id, r.revision_id, r.decision_name.clone());
        Ok((key(run) == key(&self.0)).then(|| SYSTEM.to_string()))
    }

    async fn entities_of(&self, run: &decision_runs::Model) -> Result<Vec<String>, String> {
        pinned_entities(run)?.ok_or_else(|| "not pinned".into())
    }

    fn apps(&self) -> &dyn oxy_surface_core::decision_ports::DecisionApps {
        crate::no_runtime::apps()
    }
}

/// The scope of `a` then of `b`, asked of one [`Scopes`].
async fn scopes_of(
    db: &DatabaseConnection,
    (org, who): (Uuid, &AuthenticatedUser),
    places: &dyn EntityPlaces,
    [a, b]: [&decision_runs::Model; 2],
) -> [EntityScope; 2] {
    let mut scopes = Scopes::new(db, (org, who), places);
    let first = scopes.of(a).await.expect("the first run's scope");
    [first, scopes.of(b).await.expect("the second run's scope")]
}

fn sku_1() -> EntityScope {
    EntityScope::Within(["SKU-1".to_string()].into())
}

/// Two runs alike but for the workspace, the revision or the decision: each is asked its own
/// binding, whichever comes first.
#[tokio::test(flavor = "multi_thread")]
async fn decision_scopes_are_not_shared_across_a_workspace_revision_or_decision() {
    let (db, w) = setup().await;
    let first = store(&db, w.org, "SKU-1").await;
    let narrowed = user(&db, w.org, "store-manager").await;
    assign(&db, w.org, narrowed.id, first).await;
    let run = run_of(&db, &w).await;
    let elsewhere = [
        decision_runs::Model {
            workspace_id: Uuid::new_v4(),
            ..run.clone()
        },
        decision_runs::Model {
            revision_id: Uuid::new_v4(),
            ..run.clone()
        },
        decision_runs::Model {
            decision_name: "reprice".into(),
            ..run.clone()
        },
    ];
    let places = BoundFor(run.clone());
    let who = (w.org, &narrowed);
    for other in &elsewhere {
        let got = scopes_of(&db, who, &places, [&run, other]).await;
        assert_eq!(got, [sku_1(), EntityScope::Unbound], "{other:?}");
        let got = scopes_of(&db, who, &places, [other, &run]).await;
        assert_eq!(got, [EntityScope::Unbound, sku_1()], "{other:?}");
    }
}

/// Standing on one app is not standing on another, nor on the app of the same slug in
/// another workspace: an app's admin reaches everywhere through that app only.
#[tokio::test(flavor = "multi_thread")]
async fn decision_scopes_do_not_lend_one_apps_reach_to_another() {
    let (db, w) = setup().await;
    let first = store(&db, w.org, "SKU-1").await;
    let admin = user(&db, w.org, "app-admin").await;
    assign(&db, w.org, admin.id, first).await;
    app_members::ActiveModel {
        id: Set(Uuid::new_v4()),
        app_id: Set(w.app),
        user_id: Set(admin.id),
        role: Set("admin".into()),
        created_at: Set(Utc::now().fixed_offset()),
        created_by: Set(None),
    }
    .insert(&db)
    .await
    .expect("make them the app's admin");
    let run = run_of(&db, &w).await;
    let elsewhere = [
        decision_runs::Model {
            app_slug: None,
            ..run.clone()
        },
        decision_runs::Model {
            app_slug: Some("reprice-app".into()),
            ..run.clone()
        },
        decision_runs::Model {
            workspace_id: Uuid::new_v4(),
            ..run.clone()
        },
    ];
    let places = Bound(Some(SYSTEM), RUN_ENTITIES);
    let who = (w.org, &admin);
    for other in &elsewhere {
        let got = scopes_of(&db, who, &places, [&run, other]).await;
        assert_eq!(got, [EntityScope::All, sku_1()], "{other:?}");
        let got = scopes_of(&db, who, &places, [other, &run]).await;
        assert_eq!(got, [sku_1(), EntityScope::All], "{other:?}");
    }
}

/// A layer that will not load: the scope cannot be told.
struct LayerDown;

#[async_trait]
impl EntityPlaces for LayerDown {
    async fn system_of(&self, _: &decision_runs::Model) -> Result<Option<String>, String> {
        Err("the semantic layer could not be loaded on this node".into())
    }

    async fn entities_of(&self, _: &decision_runs::Model) -> Result<Vec<String>, String> {
        unreachable!("no scope, so no coverage to tell")
    }

    fn apps(&self) -> &dyn oxy_surface_core::decision_ports::DecisionApps {
        crate::no_runtime::apps()
    }
}

/// Runs whose views differ in what there is to scope: two optimizes over both entities, a
/// backtest inside one store and one past it, and a queued run with only a span count.
async fn mixed_runs(db: &DatabaseConnection, w: &World) -> Vec<decision_runs::Model> {
    let mut ids = Vec::new();
    for worth in [-3.0, -1.0] {
        ids.push(side(db, w, Uuid::new_v4(), ("joint", worth)).await);
    }
    for entities in [&BOTH[..1], BOTH] {
        let run = seed::new_run(w, "backtest");
        ids.push(finished(db, run, entities, backtest_of(entities)).await);
    }
    let queued = seed::queue(db, w, "optimize").await;
    let pinned: Vec<String> = BOTH.iter().map(|e| e.to_string()).collect();
    let who = Claimant::no_claim(queued);
    let pinned = oxy_api_decision::decision::store::pin_entities(db, who, &pinned).await;
    assert!(pinned.unwrap());
    ids.push(queued);
    let mut runs = Vec::new();
    for id in ids {
        runs.push(get_run(db, id).await.unwrap().unwrap());
    }
    runs
}

/// The poll route's scoping is the oracle: a group shows each run exactly as polling it
/// would, for every caller and every way the entities may be bound.
#[tokio::test(flavor = "multi_thread")]
async fn decision_group_views_are_what_polling_each_run_shows() {
    let (db, w) = setup().await;
    let first = store(&db, w.org, "SKU-1").await;
    let second = store(&db, w.org, "SKU-2").await;
    let narrowed = user(&db, w.org, "store-manager").await;
    assign(&db, w.org, narrowed.id, first).await;
    let both = user(&db, w.org, "area-manager").await;
    assign(&db, w.org, both.id, first).await;
    assign(&db, w.org, both.id, second).await;
    let org_wide = user(&db, w.org, "office").await;
    let runs = mixed_runs(&db, &w).await;

    let pinned = BoundFor(runs[0].clone());
    let bound = Bound(Some(SYSTEM), BOTH);
    let unbound = Bound(None, BOTH);
    let places: [(&str, &dyn EntityPlaces); 5] = [
        ("pinned", &pinned),
        ("bound", &bound),
        ("unbound", &unbound),
        ("unlistable", &Unlistable),
        ("layer down", &LayerDown),
    ];
    for who in [&narrowed, &both, &org_wide] {
        for (label, places) in places {
            let views = group::views(&db, (w.org, who), &runs, places).await;
            let views = views.unwrap().expect("every run is open to a member");
            let mut polled = Vec::new();
            for run in &runs {
                let mut view = read::view(&db, run).await.unwrap();
                let scoped = scope_view(&db, (w.org, who), run, &mut view, places).await;
                scoped.unwrap();
                polled.push(view);
            }
            assert_eq!(json!(views), json!(polled), "{} over {label}", who.name);
        }
    }
}
