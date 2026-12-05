//! Live parameter values kept by the platform (design §3): per (decision, entity,
//! parameter), in the org's OLTP store (`oxy_oltp::decision_live`), each written only by
//! the app that owns the lever: the one whose production build lists it under `levers` in
//! its `oxy-app.json` `decisions` block.
//!
//! A run folds them into `currentParameters`' answer before pinning it, as `entity_values`
//! rows the loader did not already give: what the app's own loader computes wins, and the
//! folded answer is what the run's `current_parameters` hash pins, so a re-claim that reads
//! different rows refuses like any other changed input.

use std::collections::BTreeSet;

use entity::apps;
use oxy_authz::RequestPrincipal;
use oxy_decision::DecisionSpec;
use oxy_decision_wire::listing::{Listing, owner_of};
use oxy_oltp::decision_live::{self, LiveError, LiveKind, LiveValue};
use oxy_server_authz::Caller;
use sea_orm::{ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter};
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use super::definition;
use super::entities::{load_layer, topic_view};
use super::payload::RunEnvironment;
use super::reach::{EntityScope, bound_system};
use super::start::{StartError, listing, may_open, promoted_revision};

/// The live rows `rows` adds to `current` (the loader's answer): one `entity_values` row per
/// (entity, parameter) of the spec the loader did not answer itself. A row naming a
/// parameter the spec no longer has is skipped, so a lever removed from the file does not
/// fail every run of it, and so is one written by an app that no longer owns its lever
/// (`apps`, the run's listing, says another app or none owns it now). So is one the engine
/// would refuse now: a lever no longer `per_entity`, or a value outside bounds the file has
/// narrowed since the write.
pub fn fold(apps: &[Listing], spec: &DecisionSpec, current: &mut Value, rows: &[LiveValue]) {
    if rows.is_empty() {
        return;
    }
    let Some(list) = rows_of(current, "entity_values") else {
        return;
    };
    let given = keys(list);
    for r in rows {
        let key = (r.entity.clone(), r.parameter.clone());
        let owned = owner_of(apps, &r.parameter) == Some(r.owner_app.as_str());
        if !spec.parameters.contains_key(&r.parameter) || !owned || given.contains(&key) {
            continue;
        }
        if let Some(why) = refused(spec, r) {
            tracing::warn!(entity = %r.entity, parameter = %r.parameter, %why, "stored live value skipped");
            continue;
        }
        list.push(json!({ "entity": r.entity, "parameter": r.parameter, "value": r.value }));
    }
}

/// Why a run would refuse stored row `r` under today's spec, if it would.
fn refused(spec: &DecisionSpec, r: &LiveValue) -> Option<String> {
    match super::codec::encode_value(spec, &r.parameter, &r.value) {
        Ok(v) => oxy_decision::entity_live_problem(spec, &r.parameter, v),
        Err(why) => Some(why),
    }
}

/// The stored hand overrides `rows` adds to `current`'s `overrides`: one row per
/// (entity, parameter) the loader did not override itself, for an entity in the run
/// (`entities`: the engine refuses an override it cannot place) and a lever its writer
/// still owns. An override is exempt from bounds and from `per_entity`, as the engine
/// treats one, but must still be a value of its lever's type.
pub fn fold_overrides(
    apps: &[Listing],
    spec: &DecisionSpec,
    entities: &[String],
    current: &mut Value,
    rows: &[LiveValue],
) {
    if rows.is_empty() {
        return;
    }
    let Some(list) = rows_of(current, "overrides") else {
        return;
    };
    let given = keys(list);
    let in_run: BTreeSet<&str> = entities.iter().map(String::as_str).collect();
    for r in rows {
        let key = (r.entity.clone(), r.parameter.clone());
        let owned = owner_of(apps, &r.parameter) == Some(r.owner_app.as_str());
        if !owned || given.contains(&key) || !in_run.contains(r.entity.as_str()) {
            continue;
        }
        if let Some(why) = override_refused(spec, &r.parameter, &r.value) {
            tracing::warn!(entity = %r.entity, parameter = %r.parameter, %why, "stored override skipped");
            continue;
        }
        list.push(json!({ "entity": r.entity, "parameter": r.parameter, "value": r.value }));
    }
}

/// Why the engine would refuse `value` as an override of `parameter`, if it would.
pub(super) fn override_refused(
    spec: &DecisionSpec,
    parameter: &str,
    value: &Value,
) -> Option<String> {
    match super::codec::encode_value(spec, parameter, value) {
        Ok(v) => oxy_decision::override_problem(spec, parameter, v),
        Err(why) => Some(why),
    }
}

/// `current[key]` as a list to push to, made one when absent or null. `None` when the
/// answer or the field is some other shape: decoding refuses it, naming the loader's.
fn rows_of<'v>(current: &'v mut Value, key: &str) -> Option<&'v mut Vec<Value>> {
    if current.is_null() {
        *current = json!({});
    }
    let entry = current
        .as_object_mut()?
        .entry(key)
        .or_insert_with(|| json!([]));
    if entry.is_null() {
        *entry = json!([]);
    }
    entry.as_array_mut()
}

/// The (entity, parameter) keys the loader already answered in `list`.
fn keys(list: &[Value]) -> BTreeSet<(String, String)> {
    (list.iter())
        .filter_map(|r| {
            let text = |k: &str| r.get(k)?.as_str().map(String::from);
            Some((text("entity")?, text("parameter")?))
        })
        .collect()
}

/// Whether a run of `spec` reads the store: only when some app owns a lever, since a
/// stored row of a lever no app owns is never folded.
pub fn reads_store(apps: &[Listing], spec: &DecisionSpec) -> bool {
    (apps.iter().flat_map(|l| &l.levers)).any(|lever| spec.parameters.contains_key(lever))
}

/// The run's decision and where it lives.
pub struct LiveKey<'a> {
    pub org_id: Uuid,
    pub workspace_id: Uuid,
    pub decision: &'a str,
}

impl LiveKey<'_> {
    /// The store's key for this decision's rows of `kind`.
    pub fn of(&self, kind: LiveKind) -> decision_live::LiveKey<'_> {
        decision_live::LiveKey {
            org_id: self.org_id,
            workspace_id: self.workspace_id,
            decision: self.decision,
            kind,
        }
    }
}

/// The decision's stored live values and overrides, folded into `current` (the run's
/// `entities`, for the overrides). A decision whose listing owns no lever has nothing to
/// fold, so its store is not read at all.
pub async fn fold_stored(
    db: &DatabaseConnection,
    key: LiveKey<'_>,
    (apps, spec): (&[Listing], &DecisionSpec),
    entities: &[String],
    current: &mut Value,
) -> Result<(), String> {
    if !reads_store(apps, spec) {
        return Ok(());
    }
    let read = |kind| decision_live::read(db, key.of(kind));
    let values = read(LiveKind::Value)
        .await
        .map_err(|e| format!("reading the decision's live parameters: {e}"))?;
    let overrides = read(LiveKind::Override)
        .await
        .map_err(|e| format!("reading the decision's live overrides: {e}"))?;
    fold(apps, spec, current, &values);
    fold_overrides(apps, spec, entities, current, &overrides);
    Ok(())
}

/// `PUT …/decisions/{name}/live-parameters`: an app's live values of the levers it owns.
#[derive(Debug, Deserialize)]
pub struct LiveWrite {
    /// The app writing, which must list the decision and own every lever written.
    pub app: String,
    pub values: Vec<LiveRow>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct LiveRow {
    pub entity: String,
    pub parameter: String,
    pub value: Value,
}

/// At most this many rows per write.
pub const MAX_ROWS: usize = 10_000;

/// The rows `w` may write: each names an entity inside `scope` (the caller's reach) and a
/// parameter of the decision that `w.app` owns in `apps` (the production listing), with a
/// value the parameter encodes. Every problem is listed.
pub fn check(
    apps: &[Listing],
    spec: &DecisionSpec,
    scope: &EntityScope,
    w: &LiveWrite,
) -> Result<Vec<LiveValue>, String> {
    if w.values.len() > MAX_ROWS {
        return Err(format!(
            "at most {MAX_ROWS} values per write, got {}",
            w.values.len()
        ));
    }
    let mut problems = vec![];
    let mut out = Vec::with_capacity(w.values.len());
    for (i, r) in w.values.iter().enumerate() {
        if r.entity.is_empty() {
            problems.push(format!("values[{i}].entity is empty"));
            continue;
        }
        if !scope.allows(&r.entity) {
            problems.push(format!(
                "values[{i}]: entity `{}` is outside your reach",
                r.entity
            ));
            continue;
        }
        if !spec.parameters.contains_key(&r.parameter) {
            problems.push(format!("values[{i}]: `{}` is not a parameter", r.parameter));
            continue;
        }
        match owner_of(apps, &r.parameter) {
            Some(owner) if owner == w.app => {}
            Some(owner) => {
                problems.push(format!(
                    "values[{i}]: `{}` is owned by app `{owner}`, not `{}`",
                    r.parameter, w.app
                ));
                continue;
            }
            None => {
                problems.push(format!(
                    "values[{i}]: `{}` is owned by no app: list it under `levers` in the \
                     owning app's oxy-app.json `decisions.{}` block",
                    r.parameter, spec.name
                ));
                continue;
            }
        }
        let encoded = match super::codec::encode_value(spec, &r.parameter, &r.value) {
            Ok(v) => v,
            Err(why) => {
                problems.push(format!("values[{i}] (entity `{}`): {why}", r.entity));
                continue;
            }
        };
        // What a run would refuse is refused here, so one write cannot fail every run.
        if let Some(why) = oxy_decision::entity_live_problem(spec, &r.parameter, encoded) {
            problems.push(format!("values[{i}] (entity `{}`): {why}", r.entity));
            continue;
        }
        out.push(LiveValue {
            entity: r.entity.clone(),
            parameter: r.parameter.clone(),
            value: r.value.clone(),
            owner_app: w.app.clone(),
            updated_at: None,
        });
    }
    match problems.is_empty() {
        true => Ok(out),
        false => Err(problems.join("; ")),
    }
}

/// The promoted revision's decision `name` and the production apps that list it; a
/// decision that does not exist is not found.
pub(super) async fn resolve(
    ports: &dyn oxy_surface_core::decision_ports::DecisionApps,
    db: &DatabaseConnection,
    workspace_id: Uuid,
    name: &str,
) -> Result<(Vec<Listing>, definition::Definition), StartError> {
    let revision = promoted_revision(db, workspace_id)
        .await
        .map_err(|e| internal("reading the promoted revision", e.to_string()))?
        .ok_or_else(|| {
            StartError::NotCompiled(
                "the workspace has no compiled revision yet; retry once its compile lands".into(),
            )
        })?;
    let (row, control) = match crate::decision::compiled::resolve_decision_at(revision, name).await
    {
        Ok(Some(rows)) => rows,
        Ok(None) => return Err(not_found(name)),
        Err(e) => return Err(internal("reading the decision", e.to_string())),
    };
    let apps = listing(ports, db, workspace_id, RunEnvironment::Production, name)
        .await
        .map_err(|e| internal("reading the apps that list the decision", e.to_string()))?;
    let def = definition::from_rows(
        revision,
        name,
        &row.definition,
        control.map(|c| c.definition),
    )
    .map_err(StartError::BadRequest)?;
    Ok((apps, def))
}

pub(super) fn not_found(name: &str) -> StartError {
    StartError::NotFound(format!("decision `{name}` not found"))
}

pub(super) fn internal(what: &str, e: String) -> StartError {
    StartError::Internal(format!("{what}: {e}"))
}

/// Who writes live values, and where: the signed-in user in `org_id`'s workspace, and the
/// ports their reach and the decision's listings are resolved through.
#[derive(Clone, Copy)]
pub struct Writer<'a> {
    pub org_id: Uuid,
    pub workspace_id: Uuid,
    pub user: &'a RequestPrincipal,
    pub ports: &'a oxy_surface_core::decision_ports::DecisionPorts,
}

/// Store `w` for the promoted revision's decision `name`: `caller` must be able to open
/// `w.app`, whose production build must list the decision (else the same not-found as a
/// decision that does not exist), and own every lever written. Returns the rows written.
pub async fn put(
    db: &DatabaseConnection,
    who: &Writer<'_>,
    name: &str,
    w: LiveWrite,
) -> Result<usize, StartError> {
    let Writer {
        org_id,
        workspace_id,
        user,
        ..
    } = *who;
    let caller = &Caller::from_user(user);
    let ports = who.ports.apps.as_ref();
    let (apps, def) = resolve(ports, db, workspace_id, name).await?;
    let at = (workspace_id, RunEnvironment::Production);
    let open = may_open(ports, db, caller, &w.app, at)
        .await
        .map_err(|e| internal("checking access to the app", e.to_string()))?;
    if !apps.iter().any(|l| l.app == w.app) || !open {
        return Err(not_found(name));
    }
    let scope = writer_scope(db, who, &w.app, &def.spec)
        .await
        .map_err(|e| internal("resolving the caller's reach", e))?;
    let rows = check(&apps, &def.spec, &scope, &w).map_err(StartError::BadRequest)?;
    let key = LiveKey {
        org_id,
        workspace_id,
        decision: name,
    };
    match decision_live::write(db, key.of(LiveKind::Value), &rows).await {
        Ok(()) => Ok(rows.len()),
        Err(e @ LiveError::NotProvisioned) => Err(StartError::BadRequest(e.to_string())),
        Err(LiveError::Store(e)) => Err(internal("writing live parameters", e)),
    }
}

/// The entities `user` may write live values for, as the read routes scope a run's rows
/// (`reach::entity_scope`): every entity when they reach everywhere through `app`, else the
/// keys of their locations when the decision's entities are bound to the registry, else none.
async fn writer_scope(
    db: &DatabaseConnection,
    who: &Writer<'_>,
    app: &str,
    spec: &DecisionSpec,
) -> Result<EntityScope, String> {
    let Writer {
        org_id,
        workspace_id,
        user,
        ports,
    } = *who;
    let app_id = apps::Entity::find()
        .filter(apps::Column::ProjectId.eq(workspace_id))
        .filter(apps::Column::Slug.eq(app))
        .one(db)
        .await
        .map_err(|e| format!("looking up app `{app}`: {e}"))?
        .map(|a| a.id);
    let reach = super::reach::reach_for_viewer(
        ports.apps.as_ref(),
        db,
        org_id,
        user,
        (workspace_id, app_id),
    )
    .await;
    if reach.everywhere {
        return Ok(EntityScope::All);
    }
    let layer = load_layer(db, workspace_id, ports).await?;
    let view = topic_view(&layer, &spec.entities)?;
    let bound = oxy_airlayer_compat::bound_views(&layer);
    let Some(system) = bound_system(&bound, &view, &spec.entities) else {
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

#[cfg(test)]
#[path = "live_tests.rs"]
mod tests;
