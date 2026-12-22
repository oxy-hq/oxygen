//! Driving the real executor over a queued run, with a fake host and a fixed entity list.

use std::sync::Arc;

use agentic_core::airconductor::ExecutingTask;
use agentic_core::delegation::{TaskAssignment, TaskOutcome, TaskSpec};
use agentic_core::task_executor::TaskExecutor;
use entity::{decision_run_scenario_metrics, decision_runs};
use oxy_api_decision::decision::detail::NoDetailSink;
use oxy_api_decision::decision::entities::EntityLister;
use oxy_api_decision::decision::{
    DECISION_RUN_KIND, DecisionRunExecutor, DecisionRunPayload, Mode, RequestBudgets,
    RunEnvironment, store,
};
use oxy_decision::entities::qualify;
use oxy_decision::spec::EntitiesSpec;
use sea_orm::{ColumnTrait, DatabaseConnection, EntityTrait, PaginatorTrait, QueryFilter};
use serde_json::Value;
use uuid::Uuid;

use super::fake::{FakeHost, Script};
use super::seed::{self, World};
use crate::common::{Schema, test_db_with};

/// 4 scenarios × 2 entities per candidate, so every batch is one candidate: 4 steps × 2
/// exports = 8 module calls per batch.
pub(super) const CALLS_PER_BATCH: usize = 8;

pub(crate) struct Lister;

/// A topic whose filter matches nothing.
pub(super) struct NoEntities;

#[async_trait::async_trait]
impl EntityLister for NoEntities {
    async fn list(&self, _: Uuid, _: Uuid, _: &EntitiesSpec) -> Result<Vec<String>, String> {
        Ok(vec![])
    }

    async fn key_member(&self, _: Uuid, _: Uuid, _: &EntitiesSpec) -> Result<String, String> {
        Err("a run with no entities records nothing".into())
    }
}

#[async_trait::async_trait]
impl EntityLister for Lister {
    async fn list(&self, _: Uuid, _: Uuid, e: &EntitiesSpec) -> Result<Vec<String>, String> {
        assert_eq!((e.topic.as_str(), e.key.as_str()), ("skus", "sku"));
        Ok(vec!["A".into(), "B".into()])
    }

    /// The bare `sku` qualified against the topic's view, as the production lister does.
    async fn key_member(&self, _: Uuid, _: Uuid, e: &EntitiesSpec) -> Result<String, String> {
        assert_eq!((e.topic.as_str(), e.key.as_str()), ("skus", "sku"));
        Ok(qualify(SKU_VIEW, &e.key))
    }
}

/// The view that owns the `skus` topic's key in [`Lister`]'s semantic model.
pub(crate) const SKU_VIEW: &str = "sku_days";

pub(super) async fn setup() -> (DatabaseConnection, World) {
    let db = test_db_with(Schema::Central).await;
    // SAFETY: nextest runs each test in its own process, before anything reads it.
    unsafe { std::env::set_var("OXY_DECISION_MAX_ROWS_PER_BATCH", "8") };
    let world = seed::world(&db).await;
    (db, world)
}

pub(crate) fn executor(db: &DatabaseConnection, script: &Arc<Script>) -> DecisionRunExecutor {
    executor_listing(db, script, Arc::new(Lister))
}

/// [`executor`] over another entity lister.
pub(crate) fn executor_listing(
    db: &DatabaseConnection,
    script: &Arc<Script>,
    lister: Arc<dyn EntityLister>,
) -> DecisionRunExecutor {
    DecisionRunExecutor::new(
        db.clone(),
        Arc::new(FakeHost(script.clone())),
        Arc::new(NoDetailSink),
        lister,
        crate::no_runtime::ports(),
    )
    .with_run_queue(crate::durable_run_queue::run_queue_arc())
}

pub(crate) fn payload(w: &World, run_id: Uuid, mode: Mode) -> DecisionRunPayload {
    DecisionRunPayload {
        run_id,
        workspace_id: w.workspace,
        org_id: w.org,
        revision_id: w.revision,
        decision_name: seed::DECISION.into(),
        mode,
        candidates: vec![],
        budgets: RequestBudgets::default(),
        environment: RunEnvironment::Production,
        keep_detail: false,
        window: None,
        parameters: None,
        hold: Vec::new(),
        comparison: None,
        series: None,
        apps: vec![],
    }
}

pub(super) async fn start(x: &DecisionRunExecutor, p: &DecisionRunPayload) -> ExecutingTask {
    start_claimed(x, p, agentic_core::NO_CLAIM).await
}

/// [`start`] as the queue's claim `claim_epoch` of the run's task.
pub(super) async fn start_claimed(
    x: &DecisionRunExecutor,
    p: &DecisionRunPayload,
    claim_epoch: agentic_core::delegation::ClaimEpoch,
) -> ExecutingTask {
    x.execute(TaskAssignment {
        task_id: p.run_id.to_string(),
        parent_task_id: None,
        run_id: p.run_id.to_string(),
        spec: TaskSpec::Custom {
            kind: DECISION_RUN_KIND.to_string(),
            payload: serde_json::to_value(p).unwrap(),
        },
        policy: None,
        claim_epoch,
    })
    .await
    .expect("the executor accepts the assignment")
}

pub(crate) async fn run(x: &DecisionRunExecutor, p: &DecisionRunPayload) -> TaskOutcome {
    let mut task = start(x, p).await;
    task.outcomes.recv().await.expect("an outcome")
}

pub(crate) async fn row(db: &DatabaseConnection, run_id: Uuid) -> decision_runs::Model {
    store::get_run(db, run_id)
        .await
        .unwrap()
        .expect("the run row")
}

/// A person's Stop, as the cancel route makes it: the row closed `cancelled` and the run's
/// durable cancel flag raised. The task's token is the caller's to cancel.
pub(super) async fn stop(db: &DatabaseConnection, run_id: Uuid) {
    let run = row(db, run_id).await;
    let done = oxy_api_decision::decision::read::cancel(db, &run)
        .await
        .unwrap();
    assert_eq!(done, oxy_api_decision::decision::read::Cancel::Cancelled);
}

/// The stored candidates, without their run id.
pub(super) async fn candidates(
    db: &DatabaseConnection,
    run_id: Uuid,
) -> Vec<(i32, String, Value, Value, Value)> {
    (store::list_candidates(db, run_id)
        .await
        .unwrap()
        .into_iter())
    .map(|c| (c.ordinal, c.role, c.parameters, c.score, c.metrics))
    .collect()
}

pub(super) async fn saved_totals(db: &DatabaseConnection, run_id: Uuid) -> u64 {
    decision_run_scenario_metrics::Entity::find()
        .filter(decision_run_scenario_metrics::Column::RunId.eq(run_id))
        .count(db)
        .await
        .unwrap()
}
