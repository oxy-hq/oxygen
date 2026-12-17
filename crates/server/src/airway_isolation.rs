//! Where an Airway run executes: the `airway_sandbox` gate and its boot
//! install (`internal-docs/2026-12-16-agent-sandbox-workloads-design.md`,
//! step 4).
//!
//! `agentic-airway` (T1) names neither the flag vocabulary nor `entity`, so it
//! asks through its driven port [`IsolatedRunGate`]; this is the one
//! implementation. With the flag on for the workspace's org, the worker runs
//! the pipeline in `oxy airway-runner` inside an environment the isolation
//! port grants; with it off, in process as before.

use std::sync::Arc;

use agentic_airway::ports::IsolatedRunGate;
use agentic_airway::runner::isolated::{self, IsolatedRuns};
use async_trait::async_trait;
use oxy_shared::feature_flags::{FeatureFlags, FlagScope};
use sea_orm::{DatabaseConnection, EntityTrait};
use uuid::Uuid;

/// Hand the airway worker the isolation port and the gate, at boot, after
/// the port is installed. A second call keeps the first.
pub(crate) fn install(isolation: Arc<dyn oxy_isolation::Isolation>) {
    let gate = Arc::new(AirwaySandboxGate {
        flags: oxy_feature_flags::port(),
    });
    if !isolated::install(IsolatedRuns { isolation, gate }) {
        tracing::debug!("airway isolated runs were already installed; keeping the first");
    }
}

/// `airway_sandbox`, read with the workspace's org.
struct AirwaySandboxGate {
    flags: &'static dyn FeatureFlags,
}

#[async_trait]
impl IsolatedRunGate for AirwaySandboxGate {
    async fn isolated_for(
        &self,
        db: &DatabaseConnection,
        workspace_id: Uuid,
    ) -> Result<Option<Uuid>, String> {
        let workspace = entity::workspaces::Entity::find_by_id(workspace_id)
            .one(db)
            .await
            .map_err(|e| format!("reading workspace {workspace_id}: {e}"))?;
        Ok(gate(self.flags, workspace.and_then(|w| w.org_id)))
    }
}

/// The org to isolate the run for, when the flag is on for it. A workspace
/// with no org (or no row) has no per-org flag to read, so it runs in process.
fn gate(flags: &dyn FeatureFlags, org: Option<Uuid>) -> Option<Uuid> {
    org.filter(|org| flags.enabled(oxy_feature_flags::AIRWAY_SANDBOX, FlagScope::Org(*org)))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct OnFor(Uuid);

    impl FeatureFlags for OnFor {
        fn enabled(&self, key: &'static str, scope: FlagScope) -> bool {
            key == "airway_sandbox" && matches!(scope, FlagScope::Org(org) if org == self.0)
        }

        fn rollout_on(&self, _flag: &'static str) -> bool {
            false
        }
    }

    #[test]
    fn the_flag_on_for_the_org_isolates_the_run() {
        let org = Uuid::new_v4();
        assert_eq!(gate(&OnFor(org), Some(org)), Some(org));
    }

    #[test]
    fn another_org_or_no_org_runs_in_process() {
        let org = Uuid::new_v4();
        assert_eq!(gate(&OnFor(org), Some(Uuid::new_v4())), None);
        assert_eq!(gate(&OnFor(org), None), None);
    }
}
