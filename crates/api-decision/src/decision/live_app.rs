//! A decision's live values and hand overrides, read and written by an app's own function
//! (`ctx.math.liveParameters` / `setLiveParameters`), through the app-core seam
//! (`FunctionProjectContext::{read_decision_live, write_decision_live}`).
//!
//! The same store and the same rules as the `PUT …/live-parameters` route
//! ([`super::live`]): the app's production build must list the decision (else not found),
//! and it writes only the levers it owns. Two differences, both because the caller is the
//! app's code rather than a person: it writes for every entity (a function runs as the
//! workspace, as a loader reads), and it may also write hand overrides and remove its own
//! rows. A nightly job sets per-entity values, clears ones gone stale, and mirrors the
//! app's hand overrides so a run holds those entities at them.

use std::collections::BTreeSet;

use oxy_decision::DecisionSpec;
use oxy_decision_wire::listing::{Listing, owner_of};
use oxy_oltp::decision_live::{self, LiveChange, LiveError, LiveKind, LiveValue};
use oxy_surface_core::function_seam::{DecisionLiveTarget, DecisionRunError};
use sea_orm::DatabaseConnection;
use serde::Deserialize;
use serde_json::{Value, json};

use super::from_function::seam_error;
use super::live::{
    LiveKey, LiveRow, LiveWrite, MAX_ROWS, check, not_found, override_refused, resolve,
};
use super::reach::EntityScope;

/// `setLiveParameters`' body: rows to upsert and keys to remove, of either kind.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AppWrite {
    #[serde(default)]
    pub values: Vec<LiveRow>,
    #[serde(default)]
    pub overrides: Vec<LiveRow>,
    #[serde(default)]
    pub remove: Removals,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Removals {
    #[serde(default)]
    pub values: Vec<KeyRow>,
    #[serde(default)]
    pub overrides: Vec<KeyRow>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KeyRow {
    pub entity: String,
    pub parameter: String,
}

/// What a checked [`AppWrite`] stores and removes.
#[derive(Debug, Default)]
pub struct Checked {
    pub values: Vec<LiveValue>,
    pub overrides: Vec<LiveValue>,
    pub remove_values: Vec<(String, String)>,
    pub remove_overrides: Vec<(String, String)>,
}

/// The rows `app` may write and remove under `apps` (the production listing). Every
/// problem is listed.
pub fn check_app_write(
    apps: &[Listing],
    spec: &DecisionSpec,
    app: &str,
    w: &AppWrite,
) -> Result<Checked, String> {
    let total =
        w.values.len() + w.overrides.len() + w.remove.values.len() + w.remove.overrides.len();
    if total > MAX_ROWS {
        return Err(format!("at most {MAX_ROWS} rows per call, got {total}"));
    }
    let mut problems = vec![];
    let mut out = Checked::default();
    if !w.values.is_empty() {
        let values = LiveWrite {
            app: app.to_string(),
            values: w.values.iter().map(LiveRow::clone).collect(),
        };
        match check(apps, spec, &EntityScope::All, &values) {
            Ok(rows) => out.values = rows,
            Err(why) => problems.push(why),
        }
    }
    for (i, r) in w.overrides.iter().enumerate() {
        match override_row(apps, spec, app, i, r) {
            Ok(v) => out.overrides.push(v),
            Err(why) => problems.push(why),
        }
    }
    out.remove_values = removals(apps, app, "remove.values", &w.remove.values, &mut problems);
    out.remove_overrides = removals(
        apps,
        app,
        "remove.overrides",
        &w.remove.overrides,
        &mut problems,
    );
    both_ways(&w.values, &out.remove_values, "values", &mut problems);
    both_ways(
        &w.overrides,
        &out.remove_overrides,
        "overrides",
        &mut problems,
    );
    match problems.is_empty() {
        true => Ok(out),
        false => Err(problems.join("; ")),
    }
}

/// Override row `i`, or why not.
fn override_row(
    apps: &[Listing],
    spec: &DecisionSpec,
    app: &str,
    i: usize,
    r: &LiveRow,
) -> Result<LiveValue, String> {
    if r.entity.is_empty() {
        return Err(format!("overrides[{i}].entity is empty"));
    }
    if !spec.parameters.contains_key(&r.parameter) {
        return Err(format!(
            "overrides[{i}]: `{}` is not a parameter",
            r.parameter
        ));
    }
    owned_by(apps, app, &r.parameter).map_err(|why| format!("overrides[{i}]: {why}"))?;
    if let Some(why) = override_refused(spec, &r.parameter, &r.value) {
        return Err(format!("overrides[{i}] (entity `{}`): {why}", r.entity));
    }
    Ok(LiveValue {
        entity: r.entity.clone(),
        parameter: r.parameter.clone(),
        value: r.value.clone(),
        owner_app: app.to_string(),
        updated_at: None,
    })
}

/// Whether `app` owns `lever` in `apps`, or why not.
fn owned_by(apps: &[Listing], app: &str, lever: &str) -> Result<(), String> {
    match owner_of(apps, lever) {
        Some(owner) if owner == app => Ok(()),
        Some(owner) => Err(format!("`{lever}` is owned by app `{owner}`, not `{app}`")),
        None => Err(format!(
            "`{lever}` is owned by no app: list it under `levers` in the owning app's \
             oxy-app.json `decisions` block"
        )),
    }
}

/// The keys `app` may remove. A lever another app owns is refused; one the file no longer
/// has (owned by none) is allowed, so a writer can clear rows a removed lever left, and the
/// store deletes only rows `app` wrote.
fn removals(
    apps: &[Listing],
    app: &str,
    what: &str,
    keys: &[KeyRow],
    problems: &mut Vec<String>,
) -> Vec<(String, String)> {
    let mut out = vec![];
    for (i, k) in keys.iter().enumerate() {
        match owner_of(apps, &k.parameter) {
            Some(owner) if owner != app => problems.push(format!(
                "{what}[{i}]: `{}` is owned by app `{owner}`, not `{app}`",
                k.parameter
            )),
            _ => out.push((k.entity.clone(), k.parameter.clone())),
        }
    }
    out
}

/// A key both written and removed in one call says two things; refuse it.
fn both_ways(
    rows: &[LiveRow],
    removed: &[(String, String)],
    what: &str,
    problems: &mut Vec<String>,
) {
    let removed: BTreeSet<_> = removed.iter().collect();
    for r in rows {
        if removed.contains(&(r.entity.clone(), r.parameter.clone())) {
            problems.push(format!(
                "{what}: `{}`.`{}` is both written and removed",
                r.entity, r.parameter
            ));
        }
    }
}

/// The read as the function sees it: each row with who wrote it and when.
pub fn render(values: &[LiveValue], overrides: &[LiveValue]) -> Value {
    let rows = |rows: &[LiveValue]| -> Vec<Value> {
        rows.iter()
            .map(|r| {
                json!({
                    "entity": r.entity,
                    "parameter": r.parameter,
                    "value": r.value,
                    "app": r.owner_app,
                    "updatedAt": r.updated_at.map(|t| t.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)),
                })
            })
            .collect()
    };
    json!({ "values": rows(values), "overrides": rows(overrides) })
}

/// Every stored row of `t`'s decision, for an app that lists it.
pub async fn read_for_app(
    apps: &dyn oxy_surface_core::decision_ports::DecisionApps,
    db: &DatabaseConnection,
    t: DecisionLiveTarget,
) -> Result<Value, DecisionRunError> {
    listed(apps, db, &t).await?;
    let key = key(&t);
    let read = |kind| decision_live::read(db, key.of(kind));
    let values = read(LiveKind::Value).await.map_err(store_error)?;
    let overrides = read(LiveKind::Override).await.map_err(store_error)?;
    Ok(render(&values, &overrides))
}

/// Check `body` as [`AppWrite`] and apply it in one transaction: upserts, then removals.
pub async fn write_for_app(
    apps: &dyn oxy_surface_core::decision_ports::DecisionApps,
    db: &DatabaseConnection,
    t: DecisionLiveTarget,
    body: Value,
) -> Result<Value, DecisionRunError> {
    let w: AppWrite = serde_json::from_value(body)
        .map_err(|e| DecisionRunError::BadRequest(format!("ctx.math.setLiveParameters: {e}")))?;
    let (apps, spec) = listed(apps, db, &t).await?;
    let c = check_app_write(&apps, &spec, &t.app_slug, &w).map_err(DecisionRunError::BadRequest)?;
    let change = LiveChange {
        values: &c.values,
        overrides: &c.overrides,
        remove_values: &c.remove_values,
        remove_overrides: &c.remove_overrides,
    };
    // One transaction: a call that fails part way leaves the store as it was.
    let removed = decision_live::apply(
        db,
        (t.org_id, t.workspace_id, &t.decision_name),
        change,
        &t.app_slug,
    )
    .await
    .map_err(store_error)?;
    Ok(json!({ "written": c.values.len() + c.overrides.len(), "removed": removed }))
}

fn key(t: &DecisionLiveTarget) -> LiveKey<'_> {
    LiveKey {
        org_id: t.org_id,
        workspace_id: t.workspace_id,
        decision: &t.decision_name,
    }
}

/// The decision's listing and spec, when `t`'s app lists it in production; else not found.
async fn listed(
    apps: &dyn oxy_surface_core::decision_ports::DecisionApps,
    db: &DatabaseConnection,
    t: &DecisionLiveTarget,
) -> Result<(Vec<Listing>, DecisionSpec), DecisionRunError> {
    let (apps, def) = resolve(apps, db, t.workspace_id, &t.decision_name)
        .await
        .map_err(seam_error)?;
    if !apps.iter().any(|l| l.app == t.app_slug) {
        return Err(seam_error(not_found(&t.decision_name)));
    }
    Ok((apps, def.spec))
}

fn store_error(e: LiveError) -> DecisionRunError {
    match e {
        LiveError::NotProvisioned => DecisionRunError::BadRequest(e.to_string()),
        LiveError::Store(m) => DecisionRunError::Internal(format!("live parameters: {m}")),
    }
}

#[cfg(test)]
#[path = "live_app_tests.rs"]
mod tests;
