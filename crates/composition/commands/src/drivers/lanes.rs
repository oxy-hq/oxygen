//! Which lane each run kind is in, and the cloud tick's use of lane limits.
//!
//! The table is `internal-docs/airconductor-workloads.md` decision D2, plus
//! `sandbox`. It is declared here, beside the drive policy, because both
//! answer the same question for a process (which queued runs are mine to
//! take) and both key on `agentic_runs.source_type`.
//!
//! | lane | kinds | why they share a lane |
//! | --- | --- | --- |
//! | `interactive` | a custom app's agent ask and procedure run | a person is waiting |
//! | `heavy` | an Airway pipeline run, a backfill range, and a page from a built-in connector | hours long, memory-hungry |
//! | `js` | a custom-app function | runs in a V8 isolate |
//! | `pipeline` | a page from a pipeline's source function, and a pipeline's reset or rewind | a backfill queues thousands of pages, which must not take `js` places from function work |
//! | `sandbox` | an isolated agent run, the isolation probe | each holds one sandbox for its whole life |
//! | `compile` | the working-copy compile | needs the Factory's checkout |
//! | `default` | everything else, and any kind added later | |
//!
//! Today a lane is a name an operator can put a fleet-wide limit on
//! (`oxy_airconductor::crud::lanes`), and nothing else: which node takes a
//! run is still [`super::drive_policy`]'s answer. The preview Airway sample
//! is in `default`, as D2 has it, though the airway pool takes it.
//!
//! The pipeline kinds (`agentic_core::pipeline_task`, pipelines design §3.1)
//! are placed one release before anything queues them. A built-in page is in
//! `heavy` but not yet in the airway pool's kinds (`AIRWAY_KINDS`): the
//! built-in page adapter is a later phase, and the drive policy moves with it.

use std::sync::LazyLock;

use agentic_core::airconductor::StuckRun;
use agentic_core::app_function_task::APP_FUNCTION_KIND;
use agentic_core::lane::LaneMap;
use agentic_core::pipeline_task::{
    PIPELINE_CONTROL_KIND, PIPELINE_PAGE_BUILTIN_KIND, PIPELINE_PAGE_KIND,
};
use agentic_core::task_kind::{AIRWAY_SOURCE_TYPE, COMPILE_SOURCE_TYPE};
use agentic_runtime::airway::backfill::AIRWAY_BACKFILL_RANGE_KIND;

/// A custom app's agent ask (`oxy-api-custom-apps-agent`'s `AGENT_ASK_KIND`)
/// and procedure run (`PROCEDURE_RUN_KIND`), and the two isolation kinds
/// (`oxy-api-admin`'s). Written out because this crate is beside those
/// surfaces, not above them; `oxy-server`'s `lanes_name_the_real_kinds` test
/// holds each to its constant.
const AGENT_ASK_KIND: &str = "custom_app_agent_ask";
const PROCEDURE_RUN_KIND: &str = "custom_app_procedure_run";
const ISOLATION_AGENT_KIND: &str = "isolation_agent";
const ISOLATION_PROBE_KIND: &str = "isolation_probe";

static LANES: LazyLock<LaneMap> = LazyLock::new(|| {
    LaneMap::new(&[
        ("interactive", &[AGENT_ASK_KIND, PROCEDURE_RUN_KIND]),
        (
            "heavy",
            &[
                AIRWAY_SOURCE_TYPE,
                AIRWAY_BACKFILL_RANGE_KIND,
                PIPELINE_PAGE_BUILTIN_KIND,
            ],
        ),
        ("js", &[APP_FUNCTION_KIND]),
        ("pipeline", &[PIPELINE_PAGE_KIND, PIPELINE_CONTROL_KIND]),
        ("sandbox", &[ISOLATION_AGENT_KIND, ISOLATION_PROBE_KIND]),
        ("compile", &[COMPILE_SOURCE_TYPE]),
    ])
});

/// The process's one lane map.
pub fn lane_map() -> &'static LaneMap {
    &LANES
}

/// The cloud tick's probe: drop the runs whose lane or concurrency group has
/// no room, and say
/// which workspaces to visit, in order.
///
/// With no limit set, every run is kept and the workspaces come in no order,
/// as before. With one, the workspace with the fewest runs in flight in the
/// limited lanes is visited first, because the gate behind this probe
/// (`recover_pending_global_runs`) leases one workspace's runs at a time and
/// the first visited gets the places.
///
/// A snapshot, like the gate's own: the lease is what holds the limit. A read
/// of the lane limits that fails keeps everything, so a failing statement
/// cannot stop the queue; a count of a concurrency group that fails holds that
/// group's runs (`oxy_airconductor::crud::groups`).
pub(super) async fn admit(
    db: &sea_orm::DatabaseConnection,
    pending: Vec<StuckRun>,
) -> (Vec<StuckRun>, Vec<uuid::Uuid>) {
    let lanes = lane_map();
    let mut room = oxy_airconductor::crud::groups::selection_room(db, lanes, &pending).await;
    // Read before `admit` counts what it takes: the order is by what each
    // workspace already has running.
    let workspaces: std::collections::HashSet<uuid::Uuid> =
        pending.iter().map(|r| r.workspace_id).collect();
    let loads: Vec<(u32, uuid::Uuid)> = workspaces
        .into_iter()
        .map(|ws| (room.workspace_load(ws), ws))
        .collect();
    let (taken, left) = room.admit(pending, lanes);
    if !left.is_empty() {
        tracing::debug!(
            target: "recovery",
            count = left.len(),
            "latency worker: leaving runs queued, their lane or group is at its limit"
        );
    }
    let order = visit_order(loads, &taken, room.is_unlimited());
    (taken, order)
}

/// The workspaces of `taken`: fewest runs in flight first when a limit is
/// set, in no order otherwise.
fn visit_order(
    mut loads: Vec<(u32, uuid::Uuid)>,
    taken: &[StuckRun],
    unlimited: bool,
) -> Vec<uuid::Uuid> {
    let visited: std::collections::HashSet<uuid::Uuid> =
        taken.iter().map(|r| r.workspace_id).collect();
    loads.retain(|(_, ws)| visited.contains(ws));
    if !unlimited {
        loads.sort_unstable();
    }
    loads.into_iter().map(|(_, ws)| ws).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(workspace: u128) -> StuckRun {
        StuckRun {
            run_id: format!("run-{workspace}"),
            task_status: None,
            workspace_id: uuid::Uuid::from_u128(workspace),
            source_type: Some(AIRWAY_SOURCE_TYPE.to_string()),
            unclaimed_secs: 0,
            concurrency: None,
            available_for_secs: 0,
        }
    }

    #[test]
    fn every_kind_this_crate_can_name_is_in_its_lane() {
        let lanes = lane_map();
        assert_eq!(lanes.lane_of(Some(AIRWAY_SOURCE_TYPE)), "heavy");
        assert_eq!(lanes.lane_of(Some(AIRWAY_BACKFILL_RANGE_KIND)), "heavy");
        assert_eq!(lanes.lane_of(Some(APP_FUNCTION_KIND)), "js");
        assert_eq!(lanes.lane_of(Some(PIPELINE_PAGE_KIND)), "pipeline");
        assert_eq!(lanes.lane_of(Some(PIPELINE_CONTROL_KIND)), "pipeline");
        assert_eq!(lanes.lane_of(Some(PIPELINE_PAGE_BUILTIN_KIND)), "heavy");
        assert_eq!(lanes.lane_of(Some(COMPILE_SOURCE_TYPE)), "compile");
        assert_eq!(lanes.lane_of(Some("workflow")), "default");
        assert_eq!(lanes.lane_of(None), "default");
        assert_eq!(
            lanes.lanes(),
            vec![
                "compile",
                "default",
                "heavy",
                "interactive",
                "js",
                "pipeline",
                "sandbox"
            ]
        );
    }

    #[test]
    fn the_least_loaded_workspace_is_visited_first_and_only_taken_ones_are_visited() {
        let ws = uuid::Uuid::from_u128;
        let loads = vec![(4, ws(1)), (0, ws(2)), (2, ws(3)), (0, ws(4))];
        let taken = vec![run(1), run(3), run(4)];
        assert_eq!(visit_order(loads, &taken, false), vec![ws(4), ws(3), ws(1)]);
    }

    #[test]
    fn with_no_limit_every_taken_workspace_is_visited_once() {
        let ws = uuid::Uuid::from_u128;
        let loads = vec![(0, ws(1)), (0, ws(2))];
        let mut order = visit_order(loads, &[run(2), run(1), run(1)], true);
        order.sort_unstable();
        assert_eq!(order, vec![ws(1), ws(2)]);
    }
}
