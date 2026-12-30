//! Keep a custom app's `function` schedule rows equal to what a build
//! declares, one environment at a time.
//!
//! **Each reconcile touches its own rows and no others.** Production's — at a
//! promoting publish — are the two-segment refs `<app_id>/<function>`; an
//! environment's are `<app_id>/<env>/<function>`
//! (`agentic_runtime::function_schedule`). Production's used to retire
//! everything under `<app_id>/`, which would erase every environment's rows
//! on each promote; it now reads the ref and leaves a three-segment one alone.
//!
//! An environment's rows follow three facts: its schedules switch, whether it
//! is being deleted, and the build it serves. Switch off, deleting or no build
//! → no rows. Reconciled on every publish to the environment and every flip of
//! the switch, under a lock per `(app, environment)` so the two never write a
//! row twice. The runner decides again when a row fires
//! (`custom_apps_functions::queued_admission`), so a row this left a moment
//! too long never runs where the rule says it may not.
//!
//! **An app pipeline's cron rows follow the same facts**
//! (`target_kind = 'pipeline'`, `agentic_runtime::pipeline_schedule`;
//! pipelines design §5.4): one per pipeline of the build that declares a
//! `schedule`, `<app_id>[/<env>]/<pipeline>`, carrying the source function and
//! the resources in run order. Each kind is reconciled apart, so a function
//! row is never retired for a pipeline's sake. Production's pipelines follow
//! the build production serves once the pointer moved; a reconcile given no
//! functions (an app's removal) retires them too, since a pipeline's source is
//! a function and a build with pipelines always has one.

use std::collections::HashSet;

use agentic_core::pipeline_manifest::{PipelineSpec, pipeline_from_manifest};
use agentic_runtime::entity::schedule;
use agentic_runtime::function_schedule::FunctionScheduleRef;
use agentic_runtime::pipeline_schedule::{
    FireVariables, PIPELINE_TARGET_KIND, PipelineScheduleRef,
};
use agentic_runtime::schedules::{self as scheduler, ScheduleInput};
use entity::{app_builds, app_environments, app_functions, apps};
use oxy_surface_core::custom_app_environment::AppEnvironment;
use sea_orm::{ColumnTrait, DatabaseConnection, DbErr, EntityTrait, QueryFilter};
use uuid::Uuid;

use oxy_access::platform_access::PlatformActionSpecs;
use oxy_custom_apps::env_resolve::resolve_function_environment;
use oxy_custom_apps_runtime::function_manifest::{function_concurrency, function_task_policy};
use oxy_custom_apps_runtime::function_trigger::declared_schedule;

/// Whose rows one reconcile owns: production's, or one environment's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Scope<'a> {
    Production,
    Environment(&'a str),
}

impl<'a> Scope<'a> {
    fn environment(&self) -> Option<&'a str> {
        match self {
            Scope::Production => None,
            Scope::Environment(name) => Some(name),
        }
    }

    pub(super) fn owns(&self, app_id: &str, target: &FunctionScheduleRef<'_>) -> bool {
        target.app_id == app_id && target.environment == self.environment()
    }

    pub(super) fn owns_pipeline(&self, app_id: &str, target: &PipelineScheduleRef<'_>) -> bool {
        target.app_id == app_id && target.environment == self.environment()
    }
}

/// Which rows one apply keeps: a function's crons or a pipeline's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Function,
    Pipeline,
}

impl Kind {
    fn target_kind(self) -> &'static str {
        match self {
            Kind::Function => "function",
            Kind::Pipeline => PIPELINE_TARGET_KIND,
        }
    }

    fn owns(self, scope: Scope<'_>, app_id: &str, target_ref: &str) -> bool {
        match self {
            Kind::Function => {
                FunctionScheduleRef::parse(target_ref).is_some_and(|t| scope.owns(app_id, &t))
            }
            Kind::Pipeline => PipelineScheduleRef::parse(target_ref)
                .is_some_and(|t| scope.owns_pipeline(app_id, &t)),
        }
    }
}

/// The rows the pipelines of a build's manifest want in `scope`: one per
/// pipeline with a function source that declares a `schedule` (module docs).
///
/// The manifest is stored, so a newer release may have written it: each
/// pipeline is read as `pipeline_from_manifest` reads it, past keys this
/// release does not know. One this release cannot read at all is an error,
/// never "no pipelines": the caller then registers and retires nothing, and
/// every pipeline keeps the cadence it had.
pub(super) fn wanted_pipelines(
    app_id: Uuid,
    scope: Scope<'_>,
    manifest: Option<&serde_json::Value>,
) -> Result<Vec<ScheduleInput>, String> {
    let app = app_id.to_string();
    let names = match manifest.and_then(|m| m.get("pipelines")) {
        None | Some(serde_json::Value::Null) => return Ok(Vec::new()),
        Some(serde_json::Value::Object(block)) => block.keys(),
        Some(_) => return Err("the build's `pipelines` block is not an object".into()),
    };
    let mut rows = Vec::new();
    for name in names {
        let spec = pipeline_from_manifest(manifest, name)
            .map_err(|problem| problem.message)?
            .ok_or_else(|| format!("pipeline {name:?} vanished from the manifest"))?;
        rows.extend(pipeline_row(&app, scope, name, &spec));
    }
    Ok(rows)
}

/// The warning when a build's pipelines cannot be read for their schedules.
fn unreadable_pipelines(why: &str) -> String {
    tracing::warn!("pipeline schedules: the build's pipelines cannot be read: {why}");
    format!(
        "this app's pipelines could not be read for their schedules ({why}), so no pipeline \
         schedule was registered or retired; they keep their previous cadence"
    )
}

fn pipeline_row(
    app: &str,
    scope: Scope<'_>,
    name: &str,
    spec: &PipelineSpec,
) -> Option<ScheduleInput> {
    let cron = spec.schedule.as_deref()?;
    let target = PipelineScheduleRef {
        app_id: app,
        environment: scope.environment(),
        pipeline: name,
    };
    let variables = FireVariables {
        source_function: spec.source_function()?.to_string(),
        resources: spec
            .resource_order()
            .into_iter()
            .map(str::to_string)
            .collect(),
    };
    Some(ScheduleInput {
        name: target.schedule_name(),
        target_kind: PIPELINE_TARGET_KIND.to_string(),
        target_ref: target.target_ref(),
        question: None,
        variables: serde_json::to_value(&variables).ok(),
        cron_expr: cron.to_string(),
        timezone: spec.timezone.as_deref().unwrap_or("UTC").to_string(),
        enabled: true,
    })
}

/// What one reconcile did: its warnings, and how many rows it retired.
#[derive(Debug, Default)]
pub(crate) struct Applied {
    pub warnings: Vec<String>,
    pub retired: usize,
}

/// The rows `specs` — `(function name, manifest entry)` — want in `scope`:
/// one per function that declares a `schedule`, carrying its retry policy so
/// the entity-free fire arm can attach it to the queued task.
pub(super) fn wanted(
    app_id: Uuid,
    scope: Scope<'_>,
    specs: &[(String, serde_json::Value)],
) -> Vec<ScheduleInput> {
    let app = app_id.to_string();
    specs
        .iter()
        .filter_map(|(name, spec)| {
            let cron = declared_schedule(spec)?;
            let target = FunctionScheduleRef {
                app_id: &app,
                environment: scope.environment(),
                function_name: name,
            };
            let timezone = spec.get("timezone").and_then(|v| v.as_str());
            let variables = fire_variables(spec);
            Some(ScheduleInput {
                name: target.schedule_name(),
                target_kind: "function".to_string(),
                target_ref: target.target_ref(),
                question: None,
                variables,
                cron_expr: cron.to_string(),
                timezone: timezone.unwrap_or("UTC").to_string(),
                enabled: true,
            })
        })
        .collect()
}

/// What a function's row carries for its entity-free fire
/// (`agentic_runtime::function_schedule::fire`): its retry policy
/// (`task_policy`) and its concurrency group (`concurrency`), each only when
/// the manifest declares one. `None` when it declares neither, as a row
/// without retries always was.
fn fire_variables(spec: &serde_json::Value) -> Option<serde_json::Value> {
    let mut variables = serde_json::Map::new();
    if let Some(policy) = function_task_policy::<PlatformActionSpecs>(spec)
        .and_then(|p| serde_json::to_value(&p).ok())
    {
        variables.insert("task_policy".to_string(), policy);
    }
    if let Some(group) = function_concurrency::<PlatformActionSpecs>(spec)
        .and_then(|g| serde_json::to_value(&g).ok())
    {
        variables.insert("concurrency".to_string(), group);
    }
    (!variables.is_empty()).then_some(serde_json::Value::Object(variables))
}

/// Production's publish reconcile: register or update a row for every
/// function of the promoted build that declares a `schedule`, and retire
/// production's rows whose function no longer does — two-segment refs only.
/// Best-effort: a failure is a publish warning, never a failed publish. When
/// the rows cannot even be read, nothing is written — creating them blind
/// would duplicate every one that exists — and the warning says so.
pub async fn reconcile_production(
    db: &DatabaseConnection,
    app_id: Uuid,
    workspace_id: Uuid,
    specs: &[(String, serde_json::Value)],
) -> Vec<String> {
    let rows = wanted(app_id, Scope::Production, specs);
    let mut warnings = match apply(
        db,
        (workspace_id, app_id),
        (Scope::Production, Kind::Function),
        rows,
    )
    .await
    {
        Ok(applied) => applied.warnings,
        Err(e) => vec![format!(
            "this app's schedules could not be read ({e}), so none was registered or \
                 retired; they keep their previous cadence until the next successful publish"
        )],
    };
    warnings
        .extend(reconcile_production_pipelines(db, app_id, workspace_id, specs.is_empty()).await);
    warnings
}

/// Production's pipeline rows, from the build production serves (module
/// docs); none when `retire_all`.
async fn reconcile_production_pipelines(
    db: &DatabaseConnection,
    app_id: Uuid,
    workspace_id: Uuid,
    retire_all: bool,
) -> Vec<String> {
    let manifest = if retire_all {
        Ok(None)
    } else {
        served_manifest(db, app_id, &AppEnvironment::Production).await
    };
    let applied = match manifest {
        Ok(manifest) => match wanted_pipelines(app_id, Scope::Production, manifest.as_ref()) {
            Ok(rows) => {
                apply(
                    db,
                    (workspace_id, app_id),
                    (Scope::Production, Kind::Pipeline),
                    rows,
                )
                .await
            }
            Err(why) => return vec![unreadable_pipelines(&why)],
        },
        Err(e) => Err(e),
    };
    match applied {
        Ok(applied) => applied.warnings,
        Err(e) => vec![format!(
            "this app's pipeline schedules could not be read ({e}), so none was registered or \
             retired; they keep their previous cadence until the next successful publish"
        )],
    }
}

/// The manifest of the build `environment` serves, if any.
async fn served_manifest(
    db: &DatabaseConnection,
    app_id: Uuid,
    environment: &AppEnvironment,
) -> Result<Option<serde_json::Value>, DbErr> {
    let Some(app) = apps::Entity::find_by_id(app_id).one(db).await? else {
        return Ok(None);
    };
    let resolved = resolve_function_environment(db, &app, environment).await?;
    let Some(build_id) = resolved.build_id else {
        return Ok(None);
    };
    Ok(app_builds::Entity::find_by_id(build_id)
        .one(db)
        .await?
        .and_then(|b| b.manifest_json))
}

/// An environment's reconcile: the rows its switch, its state and its build
/// call for (module docs). The warnings are the publish's or the switch's.
pub async fn reconcile_environment(
    db: &DatabaseConnection,
    app: &apps::Model,
    environment: &AppEnvironment,
) -> Result<Vec<String>, DbErr> {
    let name = environment.name();
    let lock = super::lock::ReconcileLock::acquire(db, app.id, &name).await?;
    let applied = reconcile_environment_locked(db, app, environment, &name).await;
    lock.release().await;
    applied
}

async fn reconcile_environment_locked(
    db: &DatabaseConnection,
    app: &apps::Model,
    environment: &AppEnvironment,
    name: &str,
) -> Result<Vec<String>, DbErr> {
    let scope = Scope::Environment(name);
    let (specs, manifest) = wanted_specs(db, app, environment).await?;
    let rows = wanted(app.id, scope, &specs);
    let mut warnings = apply(db, (app.project_id, app.id), (scope, Kind::Function), rows)
        .await?
        .warnings;
    match wanted_pipelines(app.id, scope, manifest.as_ref()) {
        Ok(rows) => warnings.extend(
            apply(db, (app.project_id, app.id), (scope, Kind::Pipeline), rows)
                .await?
                .warnings,
        ),
        Err(why) => warnings.push(unreadable_pipelines(&why)),
    }
    Ok(warnings)
}

/// The functions an environment's rows should follow, as `(name,
/// manifest)`, and the build's manifest for its pipelines: none while its
/// switch is off, it is being deleted, or it serves no build; otherwise those
/// of the build it serves.
async fn wanted_specs(
    db: &DatabaseConnection,
    app: &apps::Model,
    environment: &AppEnvironment,
) -> Result<(Vec<(String, serde_json::Value)>, Option<serde_json::Value>), DbErr> {
    let row = app_environments::Entity::find_by_id((app.id, environment.name()))
        .one(db)
        .await?;
    if !row.is_some_and(|row| row.schedules_enabled && row.deleting_at.is_none()) {
        return Ok((Vec::new(), None));
    }
    let resolved = resolve_function_environment(db, app, environment).await?;
    let Some(build_id) = resolved.build_id else {
        return Ok((Vec::new(), None));
    };
    let functions = app_functions::Entity::find()
        .filter(app_functions::Column::BuildId.eq(build_id))
        .all(db)
        .await?;
    let manifest = app_builds::Entity::find_by_id(build_id)
        .one(db)
        .await?
        .and_then(|b| b.manifest_json);
    let specs = functions
        .into_iter()
        .filter_map(|f| Some((f.name, f.manifest_json?)))
        .collect();
    Ok((specs, manifest))
}

/// Remove every row of `environment` of `app_id`: its teardown, which runs
/// whether or not the app row is still there. `Err` — rows that could not be
/// read, or one that could not be deleted — fails the teardown's step, so the
/// sandbox stays `deleting` and its teardown is retried rather than leaving
/// rows nothing else can remove.
pub async fn retire_environment(
    db: &DatabaseConnection,
    workspace_id: Uuid,
    app_id: Uuid,
    environment: &AppEnvironment,
) -> Result<usize, String> {
    let name = environment.name();
    let lock = super::lock::ReconcileLock::acquire(db, app_id, &name)
        .await
        .map_err(|e| e.to_string())?;
    let scope = Scope::Environment(&name);
    let functions = apply(
        db,
        (workspace_id, app_id),
        (scope, Kind::Function),
        Vec::new(),
    )
    .await;
    let pipelines = apply(
        db,
        (workspace_id, app_id),
        (scope, Kind::Pipeline),
        Vec::new(),
    )
    .await;
    lock.release().await;
    let mut retired = 0;
    for applied in [functions, pipelines] {
        let applied = applied.map_err(|e| format!("could not read its schedules: {e}"))?;
        if let Some(first) = applied.warnings.into_iter().next() {
            return Err(first);
        }
        retired += applied.retired;
    }
    Ok(retired)
}

/// The `function` rows of `workspace_id` that `scope` of `app_id` owns.
pub(super) async fn owned(
    db: &DatabaseConnection,
    workspace_id: Uuid,
    app_id: Uuid,
    scope: Scope<'_>,
) -> Result<Vec<schedule::Model>, DbErr> {
    owned_of(db, workspace_id, app_id, scope, Kind::Function).await
}

/// The `kind` rows of `workspace_id` that `scope` of `app_id` owns.
async fn owned_of(
    db: &DatabaseConnection,
    workspace_id: Uuid,
    app_id: Uuid,
    scope: Scope<'_>,
    kind: Kind,
) -> Result<Vec<schedule::Model>, DbErr> {
    let app = app_id.to_string();
    let rows = schedule::Entity::find()
        .filter(schedule::Column::WorkspaceId.eq(workspace_id))
        .filter(schedule::Column::TargetKind.eq(kind.target_kind()))
        .all(db)
        .await?;
    Ok(rows
        .into_iter()
        .filter(|row| kind.owns(scope, &app, &row.target_ref))
        .collect())
}

/// Make `scope`'s rows exactly `rows`: update the one already there for a
/// ref, create a missing one, and delete every row whose ref is no longer
/// wanted. An update keeps the row's `enabled`: a build declares a cadence,
/// not whether it runs, so a row someone paused in the Jobs list stays paused
/// across every publish, promote and rollback. A new row starts enabled.
/// In an environment, where only this module writes rows, a second
/// row for one ref is deleted too; production's are left as they always
/// were. A row that cannot be written is a warning; rows that cannot be
/// **read** are `Err`, and nothing is written — reading "no rows" there would
/// create duplicates and retire nothing.
async fn apply(
    db: &DatabaseConnection,
    (workspace_id, app_id): (Uuid, Uuid),
    (scope, kind): (Scope<'_>, Kind),
    rows: Vec<ScheduleInput>,
) -> Result<Applied, DbErr> {
    let existing = owned_of(db, workspace_id, app_id, scope, kind)
        .await
        .inspect_err(|e| {
            tracing::warn!(%app_id, error = %e, "function schedules: could not list the rows");
        })?;
    let mut applied = Applied::default();
    let wanted_refs: HashSet<String> = rows.iter().map(|r| r.target_ref.clone()).collect();
    let mut kept: HashSet<&str> = HashSet::new();
    for input in rows {
        let target_ref = input.target_ref.clone();
        let found = existing.iter().find(|s| s.target_ref == target_ref);
        let result = match found {
            Some(s) => {
                kept.insert(s.id.as_str());
                let input = ScheduleInput {
                    enabled: s.enabled,
                    ..input
                };
                scheduler::update_schedule(db, workspace_id, &s.id, input).await
            }
            None => scheduler::create_schedule(db, workspace_id, input).await,
        };
        if let Err(e) = result {
            applied
                .warnings
                .push(register_warning(kind, &target_ref, scope, &e.to_string()));
        }
    }
    let duplicates_go = matches!(scope, Scope::Environment(_));
    let stale = existing.iter().filter(|s| {
        !kept.contains(s.id.as_str()) && (duplicates_go || !wanted_refs.contains(&s.target_ref))
    });
    for row in stale {
        match scheduler::delete_schedule(db, workspace_id, &row.id).await {
            Ok(()) => applied.retired += 1,
            Err(e) => applied
                .warnings
                .push(retire_warning(&row.target_ref, &e.to_string())),
        }
    }
    Ok(applied)
}

fn register_warning(kind: Kind, target_ref: &str, scope: Scope<'_>, error: &str) -> String {
    let what = kind.target_kind();
    tracing::warn!("{what} schedules: failed to register {target_ref}: {error}");
    let function = target_ref.rsplit('/').next().unwrap_or(target_ref);
    let place = scope
        .environment()
        .map_or(String::new(), |name| format!(" in {name}"));
    format!(
        "{what} '{function}' was published but its schedule{place} could not be registered \
         ({error}); it will not fire on its cron until the next successful publish"
    )
}

fn retire_warning(target_ref: &str, error: &str) -> String {
    tracing::warn!("function schedules: failed to retire {target_ref}: {error}");
    format!(
        "a stale schedule for '{target_ref}' could not be retired ({error}); it may keep firing \
         against a function that no longer exists"
    )
}

#[cfg(test)]
#[path = "reconcile_tests.rs"]
mod tests;
