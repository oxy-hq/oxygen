//! The root's side of an app pipeline's control routes
//! (`oxy_api_custom_apps_operate::pipelines`; pipelines design §8.1, phase
//! 2d): [`QueuedPipelineControls`] resolves the pipeline from the build the
//! environment serves, checks the request against it and the state rows, and
//! queues the `pipeline_control` task (`agentic_runtime::pipeline_control_store`).
//!
//! - **Reset**: every declared resource; the executor adds every stored row.
//! - **Rewind**: the named resources must be declared. Unless `force`, each
//!   table the resources' rows name must converge on a re-pull
//!   (`agentic_airway::reset::table_converges_on_repull`): an `append` table,
//!   or a keyed disposition with no key, would land every re-pulled row a
//!   second time. A resource with no tables yet has nothing to duplicate. A
//!   cursor larger than the pipeline's cursor limit is refused.
//! - **Backfill**: refused, `replace` first (module docs of the route).

use std::sync::Arc;

use agentic_airway::pages::key::PipelineRef;
use agentic_airway::pages::state::load_resource;
use agentic_airway::reset::{NonConvergentTable, table_converges_on_repull};
use agentic_core::pipeline_manifest::Disposition;
use agentic_core::pipeline_task::PipelineControlAction;
use agentic_core::task_queue::TaskQueue;
use agentic_runtime::pipeline_control_store::{ControlStart, NewControl, start_control_run};
use async_trait::async_trait;
use axum::http::StatusCode;
use entity::apps;
use oxy_api_custom_apps_functions::pipeline_source::{
    ResolveError, ResolvedPipeline, resolve_pipeline,
};
use oxy_api_custom_apps_operate::pipelines::{
    ControlAccepted, ControlAsk, ControlRefusal, PipelineControls,
};
use oxy_surface_core::custom_app_environment::AppEnvironment;
use sea_orm::{DatabaseConnection, DatabaseTransaction};

/// [`PipelineControls`] over the build, the state rows and the kernel queue.
pub struct QueuedPipelineControls {
    pub queue: Arc<dyn TaskQueue<DatabaseTransaction>>,
}

/// The port the operate state carries: the adapter over the runtime's queue.
pub fn queued() -> Arc<dyn PipelineControls> {
    Arc::new(QueuedPipelineControls {
        queue: crate::runtime_host::task_queue(),
    })
}

fn refuse(status: StatusCode, code: &'static str, message: impl Into<String>) -> ControlRefusal {
    ControlRefusal::new(status, code, message)
}

#[async_trait]
impl PipelineControls for QueuedPipelineControls {
    async fn ask(
        &self,
        db: &DatabaseConnection,
        app: &apps::Model,
        environment: &AppEnvironment,
        pipeline: &str,
        ask: ControlAsk,
    ) -> Result<ControlAccepted, ControlRefusal> {
        let env = environment.name();
        let resolved = match resolve_pipeline(db, app.id, &env, pipeline).await {
            Ok(r) => r,
            Err(ResolveError::Gone(why)) => {
                return Err(refuse(StatusCode::NOT_FOUND, "pipeline_not_found", why));
            }
            Err(ResolveError::Transient(why)) => {
                tracing::warn!(target: "pipelines", app_id = %app.id, "{why}");
                return Err(refuse(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "pipeline_lookup_failed",
                    "the pipeline could not be read; retry shortly",
                ));
            }
        };
        let (action, resources, cursor) = match ask {
            ControlAsk::Backfill { resources } => {
                return Err(backfill_refusal(&resolved, &resources));
            }
            ControlAsk::Reset => (PipelineControlAction::Reset, declared(&resolved), None),
            ControlAsk::Rewind {
                resources,
                cursor,
                force,
            } => {
                let named = named_or_all(&resolved, resources)?;
                check_cursor(&resolved, cursor.as_ref())?;
                if !force {
                    converges(db, app, (&env, pipeline), &resolved, &named).await?;
                }
                (PipelineControlAction::Rewind, named, cursor)
            }
        };
        let new = NewControl {
            workspace_id: resolved.workspace_id,
            app_id: app.id,
            environment: &env,
            pipeline,
            action,
            trigger: "manual",
            resources: &resources,
            cursor: cursor.as_ref(),
            source_function: &resolved.source_function,
        };
        let kind = match action {
            PipelineControlAction::Reset => "reset",
            PipelineControlAction::Rewind => "rewind",
        };
        match start_control_run(db, self.queue.as_ref(), new).await {
            Ok(ControlStart::Queued(run_id)) => Ok(ControlAccepted {
                run_id,
                kind,
                pipeline: pipeline.to_string(),
                environment: env,
            }),
            Ok(ControlStart::Busy(run_id)) => Err(refuse(
                StatusCode::CONFLICT,
                "control_in_progress",
                format!(
                    "a reset or rewind of {pipeline:?} is already queued or running ({run_id})"
                ),
            )),
            Err(e) => {
                tracing::error!(target: "pipelines", app_id = %app.id, error = %e, "control enqueue failed");
                Err(refuse(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "internal",
                    "the request could not be queued; retry shortly",
                ))
            }
        }
    }
}

fn declared(resolved: &ResolvedPipeline) -> Vec<String> {
    resolved.spec.resources.keys().cloned().collect()
}

/// The named resources, each declared, or every declared one when none is
/// named.
fn named_or_all(
    resolved: &ResolvedPipeline,
    named: Vec<String>,
) -> Result<Vec<String>, ControlRefusal> {
    if named.is_empty() {
        return Ok(declared(resolved));
    }
    if let Some(unknown) = named
        .iter()
        .find(|r| !resolved.spec.resources.contains_key(*r))
    {
        return Err(refuse(
            StatusCode::BAD_REQUEST,
            "unknown_resource",
            format!("the pipeline declares no resource named {unknown:?}"),
        ));
    }
    let mut named = named;
    named.sort();
    named.dedup();
    Ok(named)
}

/// A rewind's cursor must fit the pipeline's cursor limit, as a page's does.
fn check_cursor(
    resolved: &ResolvedPipeline,
    cursor: Option<&serde_json::Value>,
) -> Result<(), ControlRefusal> {
    let Some(cursor) = cursor else {
        return Ok(());
    };
    let size = serde_json::to_vec(cursor).map_or(0, |v| v.len()) as u64;
    let limit = resolved.spec.limits().cursor_bytes;
    if size > limit {
        return Err(refuse(
            StatusCode::BAD_REQUEST,
            "cursor_too_large",
            format!("the cursor is {size} bytes; the pipeline's limit is {limit}"),
        ));
    }
    Ok(())
}

/// Refuse a rewind whose re-pull would duplicate rows in a table the named
/// resources already landed.
async fn converges(
    db: &DatabaseConnection,
    app: &apps::Model,
    (env, pipeline): (&str, &str),
    resolved: &ResolvedPipeline,
    named: &[String],
) -> Result<(), ControlRefusal> {
    let pref = PipelineRef::new(app.id, env, pipeline);
    for resource in named {
        let row = load_resource(db, resolved.workspace_id, &pref, resource)
            .await
            .map_err(|e| {
                tracing::error!(target: "pipelines", error = %e, "rewind: state read failed");
                refuse(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "state_read_failed",
                    "the pipeline's state could not be read; retry shortly",
                )
            })?;
        let Some(schema) = row.schema else { continue };
        for table in schema.tables.values() {
            if let Err(reason) = table_converges_on_repull(table) {
                let why = NonConvergentTable {
                    table: table.name.clone(),
                    reason,
                };
                return Err(refuse(
                    StatusCode::CONFLICT,
                    "rewind_would_duplicate",
                    format!(
                        "rewinding {resource:?} would land rows again: {why}; pass \"force\": \
                         true to rewind anyway"
                    ),
                ));
            }
        }
    }
    Ok(())
}

/// Backfill is refused: `replace` resources with their own code, the rest
/// until the page contract carries a window.
fn backfill_refusal(resolved: &ResolvedPipeline, named: &[String]) -> ControlRefusal {
    let named = match named_or_all(resolved, named.to_vec()) {
        Ok(n) => n,
        Err(refusal) => return refusal,
    };
    let replace: Vec<&String> = named
        .iter()
        .filter(|r| {
            resolved
                .spec
                .resources
                .get(*r)
                .is_some_and(|s| s.disposition == Disposition::Replace)
        })
        .collect();
    if !replace.is_empty() {
        return refuse(
            StatusCode::CONFLICT,
            "replace_backfill_unsupported",
            format!(
                "{replace:?} use the replace disposition; a backfill of one needs a per-chunk \
                 window swap, which Airway does not have yet"
            ),
        );
    }
    refuse(
        StatusCode::NOT_IMPLEMENTED,
        "backfill_not_supported",
        "backfill is not available yet: a pipeline source receives no window until the SDK's \
         definePipelineSource (phase 3); nothing was queued",
    )
}

#[cfg(test)]
#[path = "custom_apps_pipeline_controls_tests.rs"]
mod tests;
