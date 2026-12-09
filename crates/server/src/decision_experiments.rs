//! The decision surface's experiments port (`oxy_surface_core::decision_ports::DecisionExperiments`)
//! over the experiments surface: which runs a design froze its suggestion from
//! (`oxy_api_experiment::experiment::decision_links`). Decision retention (DE-12) keeps
//! those runs' detail. Outside `decision_ports.rs` so the test crates that `#[path]`-include
//! that file need not depend on the experiments surface.
//!
//! Also the retention fleet job that reads it ([`fleet_jobs`]), wired here because it is the
//! one place that can name both the port and the Airhouse detail sink.
use std::collections::HashSet;
use std::sync::Arc;

use async_trait::async_trait;
use oxy_surface_core::decision_ports::DecisionExperiments;
use oxy_surface_core::seams::FleetJobSeam;
use sea_orm::DatabaseConnection;
use uuid::Uuid;

/// The one production [`DecisionExperiments`].
pub struct OxyDecisionExperiments;

#[async_trait]
impl DecisionExperiments for OxyDecisionExperiments {
    async fn frozen_runs(
        &self,
        db: &DatabaseConnection,
        workspace_id: Uuid,
    ) -> Result<HashSet<Uuid>, String> {
        oxy_api_experiment::experiment::decision_links::frozen_decision_runs(db, workspace_id)
            .await
            .map_err(|e| e.to_string())
    }
}

pub fn port() -> Arc<dyn DecisionExperiments> {
    Arc::new(OxyDecisionExperiments)
}

/// The decision surface's fleet job: the hourly retention pass (DE-12), once per interval
/// across every process that runs singleton work (`crate::drivers::fleet_jobs`).
pub(crate) fn fleet_jobs() -> Vec<FleetJobSeam> {
    use oxy_api_decision::decision::{detail_airhouse::AirhouseDetailSink, retention};
    vec![FleetJobSeam {
        name: retention::JOB,
        start: |deps| {
            retention::spawn(
                deps.db.clone(),
                deps.shutdown.clone(),
                Arc::new(AirhouseDetailSink::production()),
                port(),
                oxy_surface_core::config::BootConfig::current().decision_retention,
            );
        },
    }]
}
