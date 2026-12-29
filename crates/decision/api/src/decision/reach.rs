//! Per-entity run data is filtered by the caller's location reach (ruling R32, review I6).
//!
//! The loaders run as the app with system reach (R-a5), so a run's detail holds every entity
//! they read. Product rule: reach over the location registry is resolved before app code
//! runs, and app helpers may only narrow it. So the detail route, and the poll route's
//! per-entity override echoes, hand a caller only the entities inside their reach:
//!
//! - a caller who reaches everywhere sees every entity, unchanged;
//! - a narrowed caller sees the entities whose key is what the bound system calls one of
//!   their places, when the run's entity key is a view's key bound to the locations registry
//!   (the mapping `scope: "reach"` semantic queries use, `operating_graph::binding`);
//! - a narrowed caller of a run whose entities are not bound sees none, and is told why.
//!
//! A backtest's `per_entity` rows are per-entity data too (ruling B2), and so is its
//! `skipped` list (ruling B14): the poll route keeps only those inside the caller's reach,
//! as it does detail.
//!
//! The poll route's cross-entity aggregates (candidates' `score` / `metrics` /
//! `vs_baseline` and their ranking, ruling B15: order, `ordinal` and `role`; sensitivity's
//! parameter, edge and floor-hit entries, a backtest's `total` and `counterfactual`) are
//! computed over every
//! entity of the run, so they cannot be filtered: a narrowed caller sees them only when every
//! entity of the run is shown to be inside their reach, and otherwise gets
//! [`NOTE_AGGREGATES_HIDDEN`] in their place; when the run's entities cannot be listed to
//! tell, [`NOTE_AGGREGATES_UNCONFIRMED`].
//!
//! The reach is `reach_for_viewer` (the custom-app surfaces' resolver): fail-closed, so a
//! lookup that errors narrows to nowhere, never widens.

use std::cmp::Ordering;
use std::collections::BTreeSet;

use async_trait::async_trait;
use entity::{apps, decision_runs};
use oxy_airlayer_compat::BoundView;
use oxy_authz::Principal;
use oxy_decision::entities::qualify;
use oxy_decision::spec::EntitiesSpec;
use oxy_surface_core::operating_graph::reach::Reach;
use sea_orm::{ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter};
use serde_json::Value;
use uuid::Uuid;

use super::detail::DetailStatus;
use super::entities::{load_layer, topic_view};
use super::read::{CandidateView, RunView};

mod coverage;
mod scopes;
pub use coverage::{Coverage, coverage};
pub use scopes::Scopes;

/// The entities of a run a caller may see in per-entity data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EntityScope {
    /// The caller reaches everywhere: every entity.
    All,
    /// Narrowed, over a bound entity key: these keys only (possibly none).
    Within(BTreeSet<String>),
    /// Narrowed, and the run's entities are not bound to the locations registry: none.
    Unbound,
}

pub const NOTE_WITHIN: &str = "limited to the entities at your locations";
pub const NOTE_UNBOUND: &str = "this run's entities are not bound to the locations registry, \
     so a caller whose reach is limited to some locations sees none of them";
pub const NOTE_AGGREGATES_HIDDEN: &str = "candidates' score, metrics, vs_baseline and \
     ranking (their ordinal, role and scenarios_scored; the baseline is listed first, the rest \
     by their parameters), every candidate's detail but the baseline's, the detail row count, \
     the sensitivity entries and a backtest's totals are hidden: they are computed over every \
     entity of the run, and the run covers entities outside your access";
pub const NOTE_AGGREGATES_UNCONFIRMED: &str = "candidates' score, metrics, vs_baseline and \
     ranking (their ordinal, role and scenarios_scored; the baseline is listed first, the rest \
     by their parameters), every candidate's detail but the baseline's, the detail row count, \
     the sensitivity entries and a backtest's totals are hidden: they are computed over every \
     entity of the run, and we couldn't confirm which entities the run covers";

impl EntityScope {
    pub fn allows(&self, entity: &str) -> bool {
        match self {
            Self::All => true,
            Self::Within(keys) => keys.contains(entity),
            Self::Unbound => false,
        }
    }

    /// The entities a detail read is limited to: `None` for every entity, an empty list
    /// when the scope allows none (answered without a read).
    pub fn within(&self) -> Option<Vec<String>> {
        match self {
            Self::All => None,
            Self::Within(keys) => Some(keys.iter().cloned().collect()),
            Self::Unbound => Some(Vec::new()),
        }
    }

    /// What the response says about the filter; `None` when nothing was filtered.
    pub fn note(&self) -> Option<String> {
        match self {
            Self::All => None,
            Self::Within(_) => Some(NOTE_WITHIN.to_string()),
            Self::Unbound => Some(NOTE_UNBOUND.to_string()),
        }
    }
}

/// The system whose external ids a run's entity keys are: the binding of the view that owns
/// the key, when the key is that bound view's primary-entity key. `None` otherwise.
pub fn bound_system(bound: &[BoundView], view: &str, entities: &EntitiesSpec) -> Option<String> {
    let key = qualify(view, &entities.key);
    (bound.iter())
        .find(|b| key == format!("{}.{}", b.view, b.key))
        .map(|b| b.binding.system.clone())
}

/// Where a run's entity keys sit in the locations registry.
#[async_trait]
pub trait EntityPlaces: Send + Sync {
    /// The bound system ([`bound_system`]) for `run`, or `None` when its entities are not
    /// bound. `Err` when it cannot be told.
    async fn system_of(&self, run: &decision_runs::Model) -> Result<Option<String>, String>;

    /// The run's entity keys, as it pinned them. `Err` when they cannot be read.
    async fn entities_of(&self, run: &decision_runs::Model) -> Result<Vec<String>, String>;

    /// The custom-app domain's answers reach also needs: who may publish or open an app,
    /// a viewer's standing.
    fn apps(&self) -> &dyn oxy_surface_core::decision_ports::DecisionApps;
}

/// The production [`EntityPlaces`]: the run's compiled definition and the semantic model the
/// entity lister reads ([`load_layer`]) for the binding, the run row for its entities.
pub struct SemanticEntityPlaces {
    pub db: DatabaseConnection,
    pub ports: oxy_surface_core::decision_ports::DecisionPorts,
}

#[async_trait]
impl EntityPlaces for SemanticEntityPlaces {
    async fn system_of(&self, run: &decision_runs::Model) -> Result<Option<String>, String> {
        let def = super::definition::load(run.revision_id, &run.decision_name).await?;
        system_in(&self.db, run.workspace_id, &self.ports, &def.spec.entities).await
    }

    /// The keys the run pinned on its first start (`decision_runs.entities`): the entities
    /// it simulated, not the ones the topic holds today, and no warehouse read on a poll.
    /// A run not yet pinned (queued, or prepared by an older deploy) cannot be told.
    async fn entities_of(&self, run: &decision_runs::Model) -> Result<Vec<String>, String> {
        crate::decision::store::pinned_entities(run)?
            .ok_or_else(|| "the run's entities are not pinned yet".to_string())
    }

    fn apps(&self) -> &dyn oxy_surface_core::decision_ports::DecisionApps {
        self.ports.apps.as_ref()
    }
}

/// The bound system ([`bound_system`]) of `entities` in the workspace's promoted semantic
/// model.
pub(super) async fn system_in(
    db: &DatabaseConnection,
    workspace_id: Uuid,
    ports: &oxy_surface_core::decision_ports::DecisionPorts,
    entities: &EntitiesSpec,
) -> Result<Option<String>, String> {
    let layer = load_layer(db, workspace_id, ports).await?;
    let view = topic_view(&layer, entities)?;
    Ok(bound_system(
        &oxy_airlayer_compat::bound_views(&layer),
        &view,
        entities,
    ))
}

/// What `user` may see of `run`'s entities: [`Scopes::of`] for one run.
pub async fn entity_scope(
    db: &DatabaseConnection,
    org_id: Uuid,
    user: &impl Principal,
    run: &decision_runs::Model,
    places: &dyn EntityPlaces,
) -> Result<EntityScope, String> {
    Scopes::new(db, (org_id, user), places).of(run).await
}

/// `user`'s reach through the app `app` (a slug) of `workspace_id`: the app a run ran, or
/// the one a live value is written through. `Err` only when the app cannot be looked up;
/// the reach itself fails closed to nowhere ([`reach_for_viewer`]).
pub(super) async fn caller_reach(
    apps: &dyn oxy_surface_core::decision_ports::DecisionApps,
    db: &DatabaseConnection,
    org_id: Uuid,
    user: &impl Principal,
    (workspace_id, app): (Uuid, Option<&str>),
) -> Result<Reach, String> {
    let app_id = match app {
        Some(slug) => apps::Entity::find()
            .filter(apps::Column::ProjectId.eq(workspace_id))
            .filter(apps::Column::Slug.eq(slug))
            .one(db)
            .await
            .map_err(|e| format!("looking up app `{slug}`: {e}"))?
            .map(|a| a.id),
        None => None,
    };
    Ok(reach_for_viewer(apps, db, org_id, user, (workspace_id, app_id)).await)
}

/// The entities of `run` a caller with `reach` may see. A narrowed caller's needs the bound
/// system, which loads the semantic layer.
pub(super) async fn scope_for(
    db: &DatabaseConnection,
    org_id: Uuid,
    run: &decision_runs::Model,
    reach: &Reach,
    places: &dyn EntityPlaces,
) -> Result<EntityScope, String> {
    scope_with(db, org_id, reach, async || places.system_of(run).await).await
}

/// The entities a caller with `reach` may name, when `system` answers the system their keys
/// are bound to (`None` when they are not). Asked only for a narrowed caller.
pub(super) async fn scope_with(
    db: &DatabaseConnection,
    org_id: Uuid,
    reach: &Reach,
    system: impl AsyncFnOnce() -> Result<Option<String>, String>,
) -> Result<EntityScope, String> {
    if reach.everywhere {
        return Ok(EntityScope::All);
    }
    let Some(system) = system().await? else {
        return Ok(EntityScope::Unbound);
    };
    let keys = oxy_surface_core::operating_graph::binding::external_ids_for_locations(
        db,
        org_id,
        &system,
        &reach.locations,
    )
    .await
    .map_err(|e| format!("reading the caller's location ids: {e}"))?;
    Ok(EntityScope::Within(keys.into_iter().collect()))
}

/// Scope the poll view to what `user` may see: the per-entity rows (`sensitivity.overridden`)
/// to their reach, and the cross-entity aggregates withheld unless every entity of the run is
/// inside it ([`scope_aggregates`]). The run's entity count (`run.span.entities`) is a count
/// over every entity and goes with the aggregates; when it is the only thing to scope (a
/// running run), a narrowed caller loses it on the reach alone, without the semantic layer,
/// so a progress poll does not load it (review F5). The layer is loaded, and the run's entities read, only when there are
/// per-entity rows or aggregates to scope. When the scope or that listing cannot be told,
/// the aggregates are withheld under [`NOTE_AGGREGATES_UNCONFIRMED`] and the rest of the
/// view (status, progress, error) is still answered. [`Scopes::view`] for one run.
pub async fn scope_view(
    db: &DatabaseConnection,
    (org_id, user): (Uuid, &impl Principal),
    run: &decision_runs::Model,
    view: &mut RunView,
    places: &dyn EntityPlaces,
) -> Result<(), String> {
    let mut scopes = Scopes::new(db, (org_id, user), places);
    scopes.view(run, view).await
}

/// [`scope_view`] once the caller's reach is resolved (or failed to be); `resolve` turns it
/// into the run's [`EntityScope`] ([`scope_for`]), asked only when there is something to
/// scope beyond the span count.
pub(super) async fn scope_view_for(
    run: &decision_runs::Model,
    view: &mut RunView,
    places: &dyn EntityPlaces,
    reach: Result<Reach, String>,
    resolve: impl AsyncFnOnce(&Reach) -> Result<EntityScope, String>,
) -> Result<(), String> {
    let scope = match reach {
        // With nothing else to scope, the count is hidden from a narrowed caller without
        // resolving the scope (review F5). Otherwise it goes with the aggregates: shown when
        // the caller's places cover the run, hidden with them when not (review F6).
        Ok(reach) if !needs_scope(view) => {
            if !reach.everywhere {
                hide_span_count(view);
            }
            return Ok(());
        }
        Ok(reach) => resolve(&reach).await,
        Err(e) => Err(e),
    };
    let scope = match scope {
        Ok(scope) => scope,
        Err(e) => {
            tracing::warn!(run_id = %run.run_id, error = %e, "decision poll: reach scope unknown");
            // Not knowing the caller's scope shows them no entity's rows (review F7).
            scope_sensitivity(&mut view.sensitivity, &EntityScope::Unbound);
            scope_backtest(&mut view.backtest, &EntityScope::Unbound);
            hide_aggregates(view, NOTE_AGGREGATES_UNCONFIRMED);
            return Ok(());
        }
    };
    scope_sensitivity(&mut view.sensitivity, &scope);
    scope_backtest(&mut view.backtest, &scope);
    if let Some(note) = coverage(run, &scope, places).await.note() {
        hide_aggregates(view, note);
    }
    Ok(())
}

fn needs_scope(view: &RunView) -> bool {
    has_entity_rows(&view.sensitivity) || has_aggregates(view)
}

fn has_span_count(view: &RunView) -> bool {
    (view.run.span.as_ref()).is_some_and(|s| s.entities.is_some())
}

/// How many entities the run covered is a count over every one of them.
fn hide_span_count(view: &mut RunView) {
    if let Some(span) = view.run.span.as_mut() {
        span.entities = None;
    }
}

/// Whether `view` carries any cross-entity aggregate. The span's entity count is scoped on
/// its own, by the reach alone ([`scope_view`]).
pub fn has_aggregates(view: &RunView) -> bool {
    !view.candidates.is_empty()
        || view.sensitivity.is_some()
        || view.backtest.is_some()
        || has_note_aggregates(view)
}

/// Whether an input note carries a total over every entity ([`NOTE_AGGREGATES`]).
fn has_note_aggregates(view: &RunView) -> bool {
    let notes = view.run.input_notes.as_ref().and_then(Value::as_object);
    (notes.into_iter().flat_map(|n| n.values()))
        .filter_map(Value::as_object)
        .any(|note| NOTE_AGGREGATES.iter().any(|k| note.contains_key(*k)))
}

/// Withhold each input note's [`NOTE_AGGREGATES`]; its grid (`history_steps`,
/// `observable_steps`) and how its error was modelled stay.
fn hide_note_aggregates(notes: &mut Option<Value>) {
    let Some(notes) = notes.as_mut().and_then(Value::as_object_mut) else {
        return;
    };
    for note in notes.values_mut().filter_map(Value::as_object_mut) {
        for key in NOTE_AGGREGATES {
            note.remove(key);
        }
    }
}

/// Withhold `view`'s cross-entity aggregates, with [`NOTE_AGGREGATES_HIDDEN`] in their place,
/// unless `scope` covers every one of the run's `entities`.
pub fn scope_aggregates(view: &mut RunView, scope: &EntityScope, entities: &[String]) {
    if !covers(scope, entities) {
        hide_aggregates(view, NOTE_AGGREGATES_HIDDEN);
    }
}

/// Withhold `view`'s cross-entity aggregates, with `note` in their place.
fn hide_aggregates(view: &mut RunView, note: &str) {
    for c in &mut view.candidates {
        c.score = Value::Null;
        c.metrics = Value::Null;
        c.vs_baseline = None;
    }
    hide_ranking(&mut view.candidates);
    hide_span_count(view);
    hide_note_aggregates(&mut view.run.input_notes);
    let status = view.run.detail_status.take();
    view.run.detail_status = DetailStatus::uncounted(status);
    if let Some(s) = view.sensitivity.as_mut().and_then(Value::as_object_mut) {
        for key in SENSITIVITY_AGGREGATES {
            s.remove(key);
        }
        hide_fits(s);
        if let Some(pe) = s.get_mut("per_entity").and_then(Value::as_object_mut) {
            for key in PER_ENTITY_AGGREGATES {
                pe.remove(key);
            }
        }
    }
    if let Some(b) = view.backtest.as_mut().and_then(Value::as_object_mut) {
        for key in BACKTEST_AGGREGATES {
            if let Some(v) = b.get_mut(key) {
                *v = Value::Null;
            }
        }
        hide_fits(b);
    }
    view.reach = Some(note.to_string());
}

/// Withhold each `edges_used` entry's `fit`: a fitted coefficient, its standard error and
/// observation count are read from every entity's history, and a measured one from an
/// experiment over the org's units. Which edge and its `source` stay.
fn hide_fits(report: &mut serde_json::Map<String, Value>) {
    let Some(used) = report.get_mut("edges_used").and_then(Value::as_array_mut) else {
        return;
    };
    for entry in used.iter_mut().filter_map(Value::as_object_mut) {
        entry.remove("fit");
    }
}

/// Withhold the ranking (ruling B15): an optimize run stores its candidates best first,
/// numbered in that order, and `role` tells the top from the infeasible, so both come from
/// scores over every entity. The baseline keeps ordinal 0 and its role, and stays first:
/// it is the then-live parameters, fixed by construction, not ranked. Every other candidate
/// loses both and is listed by its `parameters` ([`by_value`]), never by score.
fn hide_ranking(candidates: &mut [CandidateView]) {
    let baseline = |c: &CandidateView| c.role.as_deref() == Some("baseline");
    for c in candidates.iter_mut().filter(|c| !baseline(c)) {
        c.ordinal = None;
        c.role = None;
        // A halving search cuts candidates by rank, so fewer scenarios is a lower rank and
        // fewer than every scenario is `infeasible` (review I2).
        c.scenarios_scored = None;
    }
    candidates.sort_by(|a, b| {
        (baseline(b).cmp(&baseline(a))).then_with(|| by_value(&a.parameters, &b.parameters))
    });
}

/// A neutral order over parameter values: numbers by value, objects key by key, anything
/// else by its JSON text.
fn by_value(a: &Value, b: &Value) -> Ordering {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => {
            let f = |n: &serde_json::Number| n.as_f64().unwrap_or(f64::NAN);
            f(x).total_cmp(&f(y))
        }
        (Value::Object(x), Value::Object(y)) => {
            let keys: BTreeSet<&String> = x.keys().chain(y.keys()).collect();
            (keys.into_iter())
                .map(|k| match (x.get(k), y.get(k)) {
                    (Some(p), Some(q)) => by_value(p, q),
                    (p, q) => p.is_some().cmp(&q.is_some()),
                })
                .find(|o| o.is_ne())
                .unwrap_or(Ordering::Equal)
        }
        (x, y) => x.to_string().cmp(&y.to_string()),
    }
}

/// The sensitivity entries that are totals over every entity. `edges_used` (which edges, and
/// where their coefficient came from) and the scoped `overridden` rows are not, though each
/// edge's `fit` is ([`hide_fits`]).
const SENSITIVITY_AGGREGATES: [&str; 3] = ["parameters", "edges", "causal_floor_hits"];

/// An input note's totals over every entity (DE-09): a `projection`'s `regressors` effects
/// are means over the entities, and `negative_draws` counts every entity's draws (its
/// `negative_draws_partial` says only whether that count is known).
const NOTE_AGGREGATES: [&str; 3] = ["regressors", "negative_draws", "negative_draws_partial"];

/// The per-entity suggestion's totals over every entity (the prediction and its gap to the
/// simulation too, DE-19); its `rows` are scoped ([`scope_sensitivity`]) and its `method`,
/// `passes` and `converged` are not data.
const PER_ENTITY_AGGREGATES: [&str; 5] = [
    "score",
    "metrics",
    "predicted",
    "additivity_gap",
    "vs_baseline",
];

/// A backtest's totals over every entity: withheld as `null`. Its `window` and
/// `edges_used` are not data, and its `per_entity` rows are scoped ([`scope_backtest`]).
const BACKTEST_AGGREGATES: [&str; 2] = ["total", "counterfactual"];

/// Whether `scope` is shown to hold every one of the run's `entities`. A narrowed scope over
/// no entities (none listed, or unbound) is not.
pub(super) fn covers(scope: &EntityScope, entities: &[String]) -> bool {
    match scope {
        EntityScope::All => true,
        EntityScope::Within(keys) => {
            !entities.is_empty() && entities.iter().all(|e| keys.contains(e))
        }
        EntityScope::Unbound => false,
    }
}

/// Drop the per-entity rows outside `scope`: the override echoes
/// (`sensitivity.overridden`) and the per-entity suggestion's `rows`.
pub fn scope_sensitivity(sensitivity: &mut Option<Value>, scope: &EntityScope) {
    let Some(s) = sensitivity.as_mut() else {
        return;
    };
    let keep = |o: &Value| {
        o.get("entity")
            .and_then(Value::as_str)
            .is_some_and(|e| scope.allows(e))
    };
    if let Some(list) = s.get_mut("overridden").and_then(Value::as_array_mut) {
        list.retain(keep);
    }
    if let Some(rows) = (s.get_mut("per_entity"))
        .and_then(|p| p.get_mut("rows"))
        .and_then(Value::as_array_mut)
    {
        rows.retain(keep);
    }
}

/// Whether `sensitivity` carries any per-entity rows, so a poll asks for the scope only then.
pub fn has_entity_rows(sensitivity: &Option<Value>) -> bool {
    let non_empty = |v: Option<&Value>| v.and_then(Value::as_array).is_some_and(|a| !a.is_empty());
    sensitivity.as_ref().is_some_and(|s| {
        non_empty(s.get("overridden")) || non_empty(s.get("per_entity").and_then(|p| p.get("rows")))
    })
}

/// Drop a backtest's `per_entity` rows (ruling B2, as detail is, review I6) and the
/// `skipped` entities it names (ruling B14) outside `scope`.
pub fn scope_backtest(backtest: &mut Option<Value>, scope: &EntityScope) {
    let Some(b) = backtest.as_mut() else {
        return;
    };
    for key in ["per_entity", "skipped"] {
        if let Some(rows) = b.get_mut(key).and_then(Value::as_array_mut) {
            rows.retain(|r| {
                r.get("entity")
                    .and_then(Value::as_str)
                    .is_some_and(|e| scope.allows(e))
            });
        }
    }
}

/// `user`'s reach through the app `app_id` of `project_id`: their standing
/// (`DecisionApps::viewer_standing`, the user WITH their credential) and the
/// positions they hold, then the rule (`reach_of`). A failed positions read is nowhere.
/// The same composition as `oxy-api-custom-apps`' `reach_of_viewer`, which a surface
/// cannot depend on.
async fn reach_for_viewer(
    apps: &dyn oxy_surface_core::decision_ports::DecisionApps,
    db: &DatabaseConnection,
    org_id: Uuid,
    user: &impl Principal,
    (project_id, app_id): (Uuid, Option<Uuid>),
) -> Reach {
    use oxy_surface_core::operating_graph::reach::{Caller, held_by, reach_of};
    let viewer = oxy_access::Caller::from_user(user);
    let (standing, held) = tokio::join!(
        apps.viewer_standing(db, org_id, viewer.as_contract(), project_id, app_id),
        held_by(db, org_id, user.user_id()),
    );
    match held {
        Ok(held) => reach_of(
            Caller {
                system: false,
                app_admin: standing.app_admin,
                member: standing.member,
            },
            &held,
        ),
        Err(e) => {
            tracing::error!("reach lookup failed: {e}");
            Reach::nowhere()
        }
    }
}
