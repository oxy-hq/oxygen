//! The task kinds a worker runs for experiments, each with the executor that
//! runs it, for `SurfaceSeams::tasks`.
//!
//! `oxy-api-experiment`'s own `tasks()` until domain S3-3: the jobs open their
//! workspace through the surface's port ([`ExperimentPorts`]), whose adapters
//! only this root can build, and a seam's `build` is a plain function of
//! `TaskDeps`, which cannot carry a surface's port. So the list is here, built
//! from the same deps.
//!
//! The kind strings are the persisted task-queue contract (`agentic_task_queue`
//! rows), so they never change with the code that registers them. A kind
//! absent from the registry fails its tasks as unknown; `tests.rs`'
//! `the_composition_runs_every_experiment_kind` holds the composition to them.

use std::sync::Arc;

use oxy_api_experiment::ports::ExperimentPorts;
use oxy_api_experiment::{experiment, simulation};
use oxy_surface_core::seams::TaskSeam;

/// The five experiment kinds, in the order the fleet knew them.
pub fn tasks() -> Vec<TaskSeam> {
    vec![
        // One declared world, one policy, one replicate: minutes of warehouse
        // queries, so queued rather than spawned.
        TaskSeam {
            kind: simulation::SIMULATION_RUN_KIND,
            build: |deps| {
                Arc::new(simulation::SimulationTaskExecutor {
                    db: deps.db.clone(),
                })
            },
        },
        // The price job: one per candidate design, settling a `pending`
        // proposal row.
        TaskSeam {
            kind: experiment::EXPERIMENT_PRICE_KIND,
            build: |deps| {
                Arc::new(experiment::ExperimentPriceExecutor {
                    db: deps.db.clone(),
                    ports: ports(),
                })
            },
        },
        // Read-back and guardrails: the warehouse reads the tick must not make
        // itself. Context rebuilt per task from the run's workspace.
        TaskSeam {
            kind: experiment::jobs::CHECK_KIND,
            build: |deps| {
                Arc::new(experiment::check::executor::ExperimentCheckExecutor {
                    db: deps.db.clone(),
                    ports: ports(),
                })
            },
        },
        // The sealed report of a closed or aborted run: the tick enqueues one
        // per run.
        TaskSeam {
            kind: experiment::jobs::ESTIMATE_KIND,
            build: |deps| {
                Arc::new(experiment::estimate::ExperimentEstimateExecutor::warehouse(
                    deps.db.clone(),
                    ports(),
                ))
            },
        },
        // The interim reading of a live or closing run: on demand, and once a
        // day by the tick.
        TaskSeam {
            kind: experiment::interim::store::INTERIM_KIND,
            build: |deps| {
                Arc::new(experiment::interim::ExperimentInterimExecutor::warehouse(
                    deps.db.clone(),
                    ports(),
                ))
            },
        },
    ]
}

/// What an experiment job opens its workspace and queries its warehouse
/// through: this binary's runtime host, and the compile ports and DuckDB pool
/// it is built from (`TaskDeps` carried them until domain S2-h1).
fn ports() -> ExperimentPorts {
    ExperimentPorts {
        workspaces: crate::surface_contexts::experiment::ExperimentWorkspacesAdapter::port(
            crate::drivers::driver_tasks::host(),
        ),
        executors: crate::workspace_metric_executors::WorkspaceMetricExecutorsAdapter::port(
            crate::runtime_host::compile_host(),
            crate::workspace_ports::local_duckdb(),
        ),
        anomaly_scans: crate::surface_contexts::experiment::AnomalyScansAdapter::port(),
        tree_fits: crate::surface_contexts::experiment::TreeFitsAdapter::port(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The persisted task-queue contract: these strings are in
    /// `agentic_task_queue` rows, so a change here strands queued work.
    #[test]
    fn the_task_kinds_are_the_five_the_fleet_knew() {
        let kinds: Vec<&str> = tasks().iter().map(|t| t.kind).collect();
        assert_eq!(
            kinds,
            [
                "simulation_run",
                "experiment_price",
                "experiment_check",
                "experiment_estimate",
                "experiment_interim",
            ]
        );
    }
}
