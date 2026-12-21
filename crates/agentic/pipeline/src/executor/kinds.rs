//! The task kinds this crate runs, registered by kind (domain AC0a).
//!
//! [`task_registry`] builds the [`TaskRegistry`] a queue-draining worker hands
//! each claimed task to: one route per [`TaskKind`], grouped below by the
//! domain whose work it starts. Each route runs one arm of what used to be
//! `PipelineTaskExecutor::execute`'s single `match`, unchanged, so the worker
//! dispatches by kind and a kind with no route fails the task
//! (`agentic_core::task_executor::unregistered_kind`).
//!
//! Every route shares one [`PipelineTaskExecutor`], because the platform is
//! chosen per run (`with_platform`, the run resolver): a registry is built
//! per executor, never once per process.
//!
//! `custom` is one route. Its inner kinds are the host's `CustomTaskRegistry`,
//! consulted after this crate's own `airway_backfill_range`, exactly as before.

use std::sync::Arc;

use agentic_core::airconductor::ExecutingTask;
use agentic_core::delegation::{TaskAssignment, TaskSpec};
use agentic_core::execution_limit::ExecutionLimit;
use agentic_core::task_executor::{TaskExecutor, TaskRegistry};
use agentic_core::task_kind::TaskKind;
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

    fn execution_limit(&self, assignment: &TaskAssignment) -> Option<ExecutionLimit> {
        self.exec.execution_limit(assignment)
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

/// An automation's payload is `agentic-automation`'s (domain AC0b); a stored
/// form that does not decode fails the task with the reason.
fn automation(e: &PipelineTaskExecutor, a: TaskAssignment) -> BoxFuture<'_, Started> {
    Box::pin(async move {
        if a.spec.kind() != TaskKind::AUTOMATION {
            return misrouted(TaskKind::AUTOMATION, &a);
        }
        let run: agentic_automation::task::AutomationTask =
            a.spec.decode().map_err(|e| e.to_string())?;
        e.execute_automation(
            &a.run_id,
            &run.workflow_ref,
            run.variables,
            run.retry_from_run_id,
            run.cache_enabled,
            run.body,
            run.initial_render_context,
        )
        .await
    })
}

/// A step's payload is `agentic-automation`'s (domain AC0a part 2); a stored
/// form that does not decode fails the task with the reason.
fn automation_step(e: &PipelineTaskExecutor, a: TaskAssignment) -> BoxFuture<'_, Started> {
    Box::pin(async move {
        if a.spec.kind() != TaskKind::AUTOMATION_STEP {
            return misrouted(TaskKind::AUTOMATION_STEP, &a);
        }
        let step: agentic_automation::task::AutomationStepTask =
            a.spec.decode().map_err(|e| e.to_string())?;
        e.execute_automation_step(step.step_config, step.render_context, step.workflow_context)
            .await
    })
}

/// A decision's payload is `agentic-automation`'s (domain AC0a part 2).
fn automation_decision(e: &PipelineTaskExecutor, a: TaskAssignment) -> BoxFuture<'_, Started> {
    Box::pin(async move {
        if a.spec.kind() != TaskKind::AUTOMATION_DECISION {
            return misrouted(TaskKind::AUTOMATION_DECISION, &a);
        }
        let decision: agentic_automation::task::AutomationDecisionTask =
            a.spec.decode().map_err(|e| e.to_string())?;
        e.execute_automation_decision(
            &decision.run_id,
            decision.pending_child_answer,
            a.claim_epoch,
        )
        .await
    })
}

fn airway(e: &PipelineTaskExecutor, a: TaskAssignment) -> BoxFuture<'_, Started> {
    Box::pin(async move {
        if a.spec.kind() != TaskKind::AIRWAY {
            return misrouted(TaskKind::AIRWAY, &a);
        }
        // Decoded here, at the decode site, so a stored form that is not an
        // airway run's, or an unknown admission spelling, surfaces with this
        // run's context rather than deep inside the worker. The payload is
        // `agentic-airway`'s (domain AC0a part 2).
        //
        // The explicit `match` rather than `?` is load-bearing: this runs
        // BEFORE `execute_airway`, so an early return would skip the release
        // below and strand the single-flight lease for its full TTL — the
        // exact failure that release exists to prevent.
        let (task, admission) = match decode_airway(&a) {
            Ok(decoded) => decoded,
            Err(err) => {
                tracing::warn!(
                    run_id = %a.run_id, error = %err,
                    "airway task decode failed; releasing any \
                     single-flight lease held by this run"
                );
                crate::airway_run::release_airway_lease(&e.db, &a.run_id).await;
                return Err(err);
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
                &task.pipeline_ref,
                task.variables.as_ref(),
                &task.resources,
                task.backfill_from.as_deref(),
                task.backfill_to.as_deref(),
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

/// An airway task's payload and the admission it is run under: the payload
/// is `agentic-airway`'s ([`agentic_airway::task_spec::AirwayTaskSpec`]), and
/// the admission strings are parsed here, so either failing is one error the
/// route releases the lease on.
fn decode_airway(
    a: &TaskAssignment,
) -> Result<
    (
        agentic_airway::task_spec::AirwayTaskSpec,
        agentic_airway::AirwayAdmission,
    ),
    String,
> {
    let task = agentic_airway::task_spec::AirwayTaskSpec::from_task_spec(&a.spec)
        .map_err(|e| format!("airway: {e}"))?;
    let admission = agentic_airway::AirwayAdmission::from_strings(
        task.contract_policy.as_deref(),
        task.environment.as_deref(),
    )
    .map_err(|e| e.to_string())?;
    Ok((task, admission))
}

/// A compile's payload is `oxy-compile-runtime`'s, not this crate's (domain
/// AC0a part 2): the route checks the kind and hands the whole task to the
/// run's compile dispatcher, which decodes it.
fn compile(e: &PipelineTaskExecutor, a: TaskAssignment) -> BoxFuture<'_, Started> {
    Box::pin(async move {
        if a.spec.kind() != TaskKind::COMPILE {
            return misrouted(TaskKind::COMPILE, &a);
        }
        e.execute_compile(&a).await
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
            return crate::backfill_task::execute_for(e, payload);
        }
        let handler = e.custom_executors.get(kind);
        if let Some(handler) = handler {
            return handler.execute(a).await;
        }
        Err(agentic_core::task_executor::no_custom_executor(kind))
    })
}

#[cfg(test)]
#[path = "kinds_tests.rs"]
mod tests;
