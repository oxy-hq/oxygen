//! The task kinds this crate runs, registered by kind (domain AC0a).
//!
//! [`task_registry`] builds the [`TaskRegistry`] a queue-draining worker hands
//! each claimed task to: one route per [`TaskKind`], grouped below by the
//! domain whose work it starts. Each route runs one arm of what used to be
//! `PipelineTaskExecutor::execute`'s single `match`, unchanged, so the worker
//! dispatches by kind and a kind with no route fails the task
//! (`agentic_runtime::worker::unregistered_kind`).
//!
//! Every route shares one [`PipelineTaskExecutor`], because the platform is
//! chosen per run (`with_platform`, the run resolver): a registry is built
//! per executor, never once per process.
//!
//! `custom` is one route. Its inner kinds are the host's `CustomTaskRegistry`,
//! consulted after this crate's own `airway_backfill_range`, exactly as before.

use std::sync::Arc;

use agentic_core::delegation::{TaskAssignment, TaskSpec};
use agentic_core::task_kind::TaskKind;
use agentic_runtime::worker::{ExecutingTask, TaskExecutor, TaskRegistry};
use async_trait::async_trait;
use futures::future::BoxFuture;

use super::PipelineTaskExecutor;

type Started = Result<ExecutingTask, String>;

/// One kind's arm: start the task on the shared executor.
type Arm = for<'a> fn(&'a PipelineTaskExecutor, TaskAssignment) -> BoxFuture<'a, Started>;

/// Every kind this crate runs and the arm that runs it, by domain.
const ROUTES: [(TaskKind, Arm); 8] = [
    // Analytics.
    (TaskKind::AGENT, agent),
    (TaskKind::RESUME, resume),
    // Automation.
    (TaskKind::AUTOMATION, automation),
    (TaskKind::AUTOMATION_STEP, automation_step),
    (TaskKind::AUTOMATION_DECISION, automation_decision),
    // Airway.
    (TaskKind::AIRWAY, airway),
    // Compile.
    (TaskKind::COMPILE, compile),
    // The host's kinds, after this crate's own backfill range.
    (TaskKind::CUSTOM, custom),
];

/// The registry a worker draining `exec`'s runs dispatches through: a route
/// for every kind in `ROUTES`, which covers `TaskKind::ALL`.
pub fn task_registry(exec: Arc<PipelineTaskExecutor>) -> TaskRegistry {
    let mut reg = TaskRegistry::new();
    for (kind, arm) in ROUTES {
        // `ROUTES` names each kind once (`routes_name_every_kind_once`), so a
        // refusal here is a broken table, not a runtime condition.
        if let Err(e) = reg.register(
            kind,
            Arc::new(Route {
                exec: exec.clone(),
                arm,
            }),
        ) {
            panic!("the pipeline's route table is broken: {e}");
        }
    }
    reg
}

/// [`task_registry`] for an executor the caller keeps no other handle to.
pub fn task_registry_for(exec: PipelineTaskExecutor) -> Arc<TaskRegistry> {
    Arc::new(task_registry(Arc::new(exec)))
}

/// One registered kind: the shared executor and its arm.
struct Route {
    exec: Arc<PipelineTaskExecutor>,
    arm: Arm,
}

#[async_trait]
impl TaskExecutor for Route {
    async fn execute(&self, assignment: TaskAssignment) -> Started {
        (self.arm)(&self.exec, assignment).await
    }
}

/// A task that reached an arm for another kind. The registry keys on
/// `TaskSpec::kind` and [`ROUTES`] pairs each kind with its own arm, so this is
/// unreachable; it fails the task rather than guess.
fn misrouted(expected: TaskKind, assignment: &TaskAssignment) -> Started {
    Err(format!(
        "a `{}` task was routed to the `{expected}` executor",
        assignment.spec.kind()
    ))
}

fn agent(e: &PipelineTaskExecutor, a: TaskAssignment) -> BoxFuture<'_, Started> {
    Box::pin(async move {
        let TaskSpec::Agent {
            agent_id,
            question,
            extra,
        } = &a.spec
        else {
            return misrouted(TaskKind::AGENT, &a);
        };
        // When this task has a parent, it's a delegation child — the
        // coordinator already created the run row, so pass the run_id
        // through to skip the duplicate insert.
        let is_child = a.parent_task_id.is_some();
        // Top-level scheduled agent runs pre-seed the run row in
        // `start_agent_run` (mirrors the automation / airway pattern). Detect
        // that case by checking the DB and pass `existing_run_id` so the
        // analytics builder doesn't try to insert a duplicate row.
        let pre_seeded = if is_child {
            false
        } else {
            match agentic_runtime::crud::get_run(&e.db, &a.run_id).await {
                Ok(run) => run.is_some(),
                Err(err) => return Err(format!("failed to load run: {err}")),
            }
        };
        let existing_run_id = if is_child || pre_seeded {
            Some(a.run_id.clone())
        } else {
            None
        };
        e.execute_agent(agent_id, question, existing_run_id, extra.as_ref())
            .await
    })
}

fn resume(e: &PipelineTaskExecutor, a: TaskAssignment) -> BoxFuture<'_, Started> {
    Box::pin(async move {
        let TaskSpec::Resume {
            run_id,
            resume_data,
            answer,
        } = &a.spec
        else {
            return misrouted(TaskKind::RESUME, &a);
        };
        e.execute_resume(run_id, resume_data.clone(), answer.clone())
            .await
    })
}

fn automation(e: &PipelineTaskExecutor, a: TaskAssignment) -> BoxFuture<'_, Started> {
    Box::pin(async move {
        let TaskSpec::Automation {
            workflow_ref,
            variables,
            retry_from_run_id,
            cache_enabled,
            body,
            initial_render_context,
        } = &a.spec
        else {
            return misrouted(TaskKind::AUTOMATION, &a);
        };
        e.execute_automation(
            &a.run_id,
            workflow_ref,
            variables.clone(),
            retry_from_run_id.clone(),
            *cache_enabled,
            body.clone(),
            initial_render_context.clone(),
        )
        .await
    })
}

fn automation_step(e: &PipelineTaskExecutor, a: TaskAssignment) -> BoxFuture<'_, Started> {
    Box::pin(async move {
        let TaskSpec::AutomationStep {
            step_config,
            render_context,
            workflow_context,
        } = &a.spec
        else {
            return misrouted(TaskKind::AUTOMATION_STEP, &a);
        };
        e.execute_automation_step(
            step_config.clone(),
            render_context.clone(),
            workflow_context.clone(),
        )
        .await
    })
}

fn automation_decision(e: &PipelineTaskExecutor, a: TaskAssignment) -> BoxFuture<'_, Started> {
    Box::pin(async move {
        let TaskSpec::AutomationDecision {
            run_id,
            pending_child_answer,
        } = &a.spec
        else {
            return misrouted(TaskKind::AUTOMATION_DECISION, &a);
        };
        e.execute_automation_decision(run_id, pending_child_answer.clone(), a.claim_epoch)
            .await
    })
}

fn airway(e: &PipelineTaskExecutor, a: TaskAssignment) -> BoxFuture<'_, Started> {
    Box::pin(async move {
        let TaskSpec::Airway {
            pipeline_ref,
            variables,
            resources,
            backfill_from,
            backfill_to,
            contract_policy,
            environment,
        } = &a.spec
        else {
            return misrouted(TaskKind::AIRWAY, &a);
        };
        // Parsed here, at the decode site, so an unknown spelling surfaces
        // with this run's context rather than deep inside the worker.
        //
        // The explicit `match` rather than `?` is load-bearing: this runs
        // BEFORE `execute_airway`, so an early return would skip the release
        // below and strand the single-flight lease for its full TTL — the
        // exact failure that release exists to prevent.
        let admission = match agentic_airway::AirwayAdmission::from_strings(
            contract_policy.as_deref(),
            environment.as_deref(),
        ) {
            Ok(admission) => admission,
            Err(err) => {
                tracing::warn!(
                    run_id = %a.run_id, error = %err,
                    "airway admission decode failed; releasing any \
                     single-flight lease held by this run"
                );
                crate::airway_run::release_airway_lease(&e.db, &a.run_id).await;
                return Err(err.to_string());
            }
        };
        // The lease is taken inside `execute_airway`, at claim time, and
        // released by `agentic_airway`'s worker when execution ends. Between
        // those two points sit the failures this arm covers — unresolvable
        // secrets, an unresolvable destination — where the lease is held but
        // no worker exists yet to release it. Without this the run goes
        // terminal with its lease held for the full TTL; observed in dev as a
        // run that reached `failed` 38ms after creation and blocked its
        // pipeline for 27 minutes.
        //
        // A DEFERRED task returns `Ok`, not `Err`, and holds no lease — so it
        // correctly does not reach this release.
        //
        // Release is `run_id`-scoped and idempotent, so this is safe even when
        // a later path would have released too.
        let started = e
            .execute_airway(
                &a.run_id,
                pipeline_ref,
                variables.as_ref(),
                resources,
                backfill_from.as_deref(),
                backfill_to.as_deref(),
                admission,
            )
            .await;
        if let Err(err) = &started {
            tracing::warn!(
                run_id = %a.run_id, error = %err,
                // "any lease HELD BY THIS RUN" — inline automation airway
                // steps never acquire at submit, so for those the DELETE is a
                // correct no-op and the old wording was a false statement in
                // the log.
                "airway dispatch failed; releasing any single-flight lease held by this run"
            );
            crate::airway_run::release_airway_lease(&e.db, &a.run_id).await;
        }
        started
    })
}

fn compile(e: &PipelineTaskExecutor, a: TaskAssignment) -> BoxFuture<'_, Started> {
    Box::pin(async move {
        let TaskSpec::Compile {
            workspace_id,
            git_sha,
            branch,
            promote,
            kind,
            owner_user_id,
            from_git,
        } = &a.spec
        else {
            return misrouted(TaskKind::COMPILE, &a);
        };
        e.execute_compile(
            *workspace_id,
            git_sha.clone(),
            branch.clone(),
            *promote,
            kind.as_deref(),
            *owner_user_id,
            *from_git,
            &a.task_id,
        )
        .await
    })
}

fn custom(e: &PipelineTaskExecutor, a: TaskAssignment) -> BoxFuture<'_, Started> {
    Box::pin(async move {
        let TaskSpec::Custom { kind, payload } = &a.spec else {
            return misrouted(TaskKind::CUSTOM, &a);
        };
        // The chunked airway backfill is this crate's own kind: it needs the
        // run's workspace platform, which only this executor holds.
        if kind == crate::backfill_task::AIRWAY_BACKFILL_RANGE_KIND {
            return crate::backfill_task::execute_backfill_range(
                e.db.clone(),
                e.platform.clone(),
                payload,
            );
        }
        let handler = e.custom_executors.as_ref().and_then(|r| r.get(kind));
        if let Some(handler) = handler {
            return handler.execute(a).await;
        }
        Err(format!(
            "PipelineTaskExecutor: no registered executor for Custom kind {kind:?}"
        ))
    })
}

#[cfg(test)]
#[path = "kinds_tests.rs"]
mod tests;
