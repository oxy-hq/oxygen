//! The route table: every kind a stored task can carry has exactly one route.

use super::*;

/// Every [`TaskKind`] a `TaskSpec` can carry is routed, each once. A kind
/// missing here would fail its tasks as unregistered; one listed twice would
/// make [`task_registry`] refuse to build.
#[test]
fn routes_name_every_kind_once() {
    let mut routed: Vec<TaskKind> = ROUTES.iter().map(|(kind, _)| kind.clone()).collect();
    routed.sort();
    let before = routed.len();
    routed.dedup();
    assert_eq!(routed.len(), before, "a kind is routed twice");

    let mut all = TaskKind::ALL.to_vec();
    all.sort();
    assert_eq!(routed, all, "the routes and TaskKind::ALL disagree");
}

/// One task of every kind, as minimal as the stored form allows.
fn one_of_each() -> Vec<TaskSpec> {
    use agentic_core::delegation::ChildCompletion;
    use agentic_core::human_input::SuspendedRunData;
    use serde_json::json;
    let specs = vec![
        TaskSpec::Agent {
            agent_id: "a.agentic.yml".into(),
            question: "q".into(),
            extra: None,
        },
        TaskSpec::Resume {
            run_id: "r".into(),
            resume_data: SuspendedRunData {
                from_state: "clarifying".into(),
                original_input: "q".into(),
                trace_id: "t".into(),
                stage_data: json!({}),
                question: "which?".into(),
                suggestions: Vec::new(),
            },
            answer: "this".into(),
        },
        TaskSpec::Automation {
            workflow_ref: "a.automation.yml".into(),
            variables: None,
            retry_from_run_id: None,
            cache_enabled: false,
            body: None,
            initial_render_context: None,
        },
        TaskSpec::AutomationStep {
            step_config: json!({}),
            render_context: json!({}),
            workflow_context: json!({}),
        },
        TaskSpec::AutomationDecision {
            run_id: "r".into(),
            pending_child_answer: Some(ChildCompletion {
                child_task_id: "r.1".into(),
                step_index: 0,
                step_name: "s".into(),
                status: "done".into(),
                answer: "ok".into(),
            }),
        },
        TaskSpec::Airway {
            pipeline_ref: "p.airway.yml".into(),
            variables: None,
            resources: Vec::new(),
            backfill_from: None,
            backfill_to: None,
            contract_policy: None,
            environment: None,
        },
        TaskSpec::Compile {
            workspace_id: uuid::Uuid::nil(),
            git_sha: None,
            branch: None,
            promote: false,
            kind: None,
            owner_user_id: None,
            from_git: false,
        },
        TaskSpec::Custom {
            kind: "preagg_cycle".into(),
            payload: json!({}),
        },
    ];
    let mut kinds: Vec<TaskKind> = specs.iter().map(TaskSpec::kind).collect();
    kinds.sort();
    let mut all = TaskKind::ALL.to_vec();
    all.sort();
    assert_eq!(kinds, all, "one task of every kind");
    specs
}

/// Each route runs only its own kind: handed a task of any other kind, it
/// refuses it as misrouted before touching the executor. With every kind
/// routed once (`routes_name_every_kind_once`), a kind paired with another
/// kind's arm in `ROUTES` fails here, because that arm would accept the task.
#[tokio::test]
async fn each_route_refuses_every_other_kind() {
    use crate::executor::preview_hold_tests::{PreviewAirwayPlatform, executor};
    use agentic_core::delegation::NO_CLAIM;

    let exec = Arc::new(executor(Arc::new(PreviewAirwayPlatform {
        scope: None,
        request_preview: false,
        yaml_reads: Default::default(),
    })));
    let mut refused = 0;
    for (route_kind, arm) in ROUTES {
        let route = Route {
            exec: exec.clone(),
            arm,
        };
        for spec in one_of_each() {
            let kind = spec.kind();
            if kind == route_kind {
                continue;
            }
            let assignment = TaskAssignment {
                task_id: "r".into(),
                parent_task_id: None,
                run_id: "r".into(),
                spec,
                policy: None,
                claim_epoch: NO_CLAIM,
            };
            let err = match route.execute(assignment).await {
                Ok(_) => panic!("the `{route_kind}` route started a `{kind}` task"),
                Err(e) => e,
            };
            assert_eq!(
                err,
                format!("a `{kind}` task was routed to the `{route_kind}` executor")
            );
            refused += 1;
        }
    }
    assert_eq!(refused, 8 * 7);
}

/// An Airway run's execution limit is its pipeline lease's TTL. The lease is
/// not renewed during a run, so an attempt that ran past it could run beside
/// the lease's next holder: raise one and the other has to follow.
#[test]
fn an_airway_run_is_limited_to_its_pipeline_lease() {
    use agentic_airway::extension::pipeline_lease::LEASE_TTL_SECS;
    use agentic_core::execution_limit::{AIRWAY_EXECUTION_LIMIT, ExecutionLimits};
    use agentic_core::task_kind::AIRWAY_SOURCE_TYPE;

    assert_eq!(AIRWAY_EXECUTION_LIMIT.as_secs(), LEASE_TTL_SECS as u64);
    let limit = ExecutionLimits::builtin()
        .limit_of(AIRWAY_SOURCE_TYPE)
        .expect("an airway run has a limit");
    assert_eq!(limit.limit, AIRWAY_EXECUTION_LIMIT);
}
