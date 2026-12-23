use super::*;
use agentic_core::airconductor::ExecutingTask;
use agentic_core::delegation::TaskAssignment;

struct Dummy;

#[async_trait::async_trait]
impl TaskExecutor for Dummy {
    async fn execute(&self, _assignment: TaskAssignment) -> Result<ExecutingTask, String> {
        Err("dummy".to_string())
    }
}

fn task(kind: &'static str) -> TaskSeam {
    TaskSeam {
        kind,
        build: |_| Arc::new(Dummy),
    }
}

fn job(name: &'static str) -> BackgroundSeam {
    BackgroundSeam {
        name,
        start: |_| None,
    }
}

fn complete() -> SurfaceSeams {
    SurfaceSeams {
        tasks: CUSTOM_APP_TASK_KINDS
            .iter()
            .chain(NOTIFICATION_TASK_KINDS.iter())
            .chain(ANOMALY_TASK_KINDS.iter())
            .chain(PREVIEW_TASK_KINDS.iter())
            .map(|k| task(k))
            .collect(),
        background: CUSTOM_APP_BACKGROUND_JOBS
            .iter()
            .chain(PREVIEW_BACKGROUND_JOBS.iter())
            .chain(CHAT_BACKGROUND_JOBS.iter())
            .map(|n| job(n))
            .collect(),
        fleet_jobs: CUSTOM_APP_FLEET_JOBS
            .iter()
            .map(|&name| FleetJobSeam {
                name,
                start: |_| {},
            })
            .collect(),
        ..SurfaceSeams::empty()
    }
}

/// The persisted task-queue contract: these strings are in
/// `agentic_task_queue` rows, so a change here strands queued work.
#[test]
fn the_required_task_kinds_are_the_ones_the_fleet_knows() {
    assert_eq!(
        CUSTOM_APP_TASK_KINDS,
        [
            "custom_app_staging_migrations",
            "custom_app_sandbox_teardown",
            "custom_app_sandbox_migrations",
            "custom_app_sandbox_oltp",
            "custom_app_env_oltp_branch",
            "app_events_relay",
            "app_table_watch",
            "custom_app_build_checks",
            "custom_app_production_check_failed",
            "custom_app_build_checks_ai",
            "custom_app_insights_ai",
            "custom_app_replay_forget",
        ]
    );
}

/// The install is first-wins and the second list is ignored, so a router
/// built in a test (empty seams) cannot clear what the process installed —
/// and no caller can double-register a tick.
#[test]
fn global_ticks_install_once() {
    fn tick(name: &'static str) -> GlobalTickSeam {
        GlobalTickSeam {
            name,
            pass: TickPass::AfterSchedules,
            tick: |_, _| Box::pin(async { 0usize }),
        }
    }
    install_global_ticks(&[tick("first")]);
    install_global_ticks(&[tick("second")]);
    let names: Vec<&str> = global_ticks().iter().map(|t| t.name).collect();
    assert_eq!(names, ["first"]);
}

/// Each runner runs the ticks of its own pass and no other, in order: a
/// tick at the wrong pass runs on the wrong nodes, or not at all.
#[tokio::test]
async fn each_runner_runs_only_the_ticks_of_its_pass() {
    use std::sync::Mutex;
    static RAN: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());
    fn tick(name: &'static str, pass: TickPass) -> GlobalTickSeam {
        GlobalTickSeam {
            name,
            pass,
            tick: match name {
                "a" => |_, _| {
                    Box::pin(async {
                        RAN.lock().unwrap().push("a");
                        1usize
                    })
                },
                "b" => |_, _| {
                    Box::pin(async {
                        RAN.lock().unwrap().push("b");
                        2usize
                    })
                },
                _ => |_, _| {
                    Box::pin(async {
                        RAN.lock().unwrap().push("c");
                        4usize
                    })
                },
            },
        }
    }
    let ticks = [
        tick("a", TickPass::AfterSchedules),
        tick("b", TickPass::EveryLoop),
        tick("c", TickPass::AfterSchedules),
    ];
    let db = DatabaseConnection::default();
    let task_queue: Arc<dyn TaskQueue<DatabaseTransaction>> = Arc::new(NoQueue);
    let deps = TickDeps {
        db: &db,
        task_queue: &task_queue,
    };
    let now = Utc::now();
    assert_eq!(
        run_ticks(&ticks, TickPass::AfterSchedules, &deps, now).await,
        5
    );
    assert_eq!(std::mem::take(&mut *RAN.lock().unwrap()), ["a", "c"]);
    assert_eq!(run_ticks(&ticks, TickPass::EveryLoop, &deps, now).await, 2);
    assert_eq!(std::mem::take(&mut *RAN.lock().unwrap()), ["b"]);
}

#[test]
fn a_complete_composition_is_accepted() {
    assert_eq!(complete().require_custom_apps(), Ok(()));
}

/// No seams at all is what every router test builds, and not something a
/// process that serves custom apps may start with.
#[test]
fn an_empty_composition_is_refused() {
    let err = SurfaceSeams::empty().require_custom_apps().unwrap_err();
    assert!(err.contains("custom_app_staging_migrations"), "{err}");
}

#[test]
fn a_missing_task_kind_is_a_startup_error_that_names_it() {
    let mut seams = complete();
    seams.tasks.retain(|t| t.kind != "custom_app_sandbox_oltp");
    let err = seams.require_custom_apps().unwrap_err();
    assert!(err.contains("custom_app_sandbox_oltp"), "{err}");
    assert!(require_task_kinds(&seams.tasks).is_err());
}

#[test]
fn a_missing_notification_kind_is_a_startup_error_that_names_it() {
    let mut seams = complete();
    seams.tasks.retain(|t| t.kind != "notification_deliver");
    let err = require_task_kinds(&seams.tasks).unwrap_err();
    assert!(err.contains("notification_deliver"), "{err}");
}

/// The procedure run (custom apps) and the Airway sample (previews) left
/// the seams in depth agentic-4 B4, as the ask did in B3: `oxy-server`
/// registers them on every driver itself, so a composition without them
/// starts.
#[test]
fn the_procedure_run_and_sample_kinds_are_not_asked_of_the_seams() {
    let mut seams = complete();
    seams.tasks.retain(|t| {
        !matches!(
            t.kind,
            "custom_app_procedure_run"
                | "preview_airway_sample"
                | "preview_analyze"
                | "preview_compare"
        )
    });
    assert_eq!(require_task_kinds(&seams.tasks), Ok(()));
    assert!(!CUSTOM_APP_TASK_KINDS.contains(&"custom_app_procedure_run"));
    for kind in [
        "preview_airway_sample",
        "preview_analyze",
        "preview_compare",
    ] {
        assert!(!PREVIEW_TASK_KINDS.contains(&kind), "{kind}");
    }
}

/// The custom-app ask left the seams in depth agentic-4 B3, as the health
/// eval did in B2: `oxy-server` registers it on every driver itself
/// (`drivers::driver_tasks`), so a composition without it starts.
#[test]
fn the_ask_kind_is_not_asked_of_the_seams() {
    let mut seams = complete();
    seams.tasks.retain(|t| t.kind != "custom_app_agent_ask");
    assert_eq!(require_task_kinds(&seams.tasks), Ok(()));
    assert!(!CUSTOM_APP_TASK_KINDS.contains(&"custom_app_agent_ask"));
}

/// The health eval left the seams in depth agentic-4 B2: `oxy-server`
/// registers it on every driver itself, so a composition without it
/// starts.
#[test]
fn the_health_kind_is_not_asked_of_the_seams() {
    let mut seams = complete();
    seams.tasks.retain(|t| t.kind != "health_eval_workspace");
    assert_eq!(require_task_kinds(&seams.tasks), Ok(()));
}

/// Insights delivery is `oxy-api-metric-monitoring`'s since 2026-11-21. A
/// node without it would drain the queued deliveries and fail them as
/// unknown: the scan succeeds, and nobody is told. So it is a startup error.
#[test]
fn a_missing_anomaly_kind_is_a_startup_error_that_names_it() {
    let mut seams = complete();
    assert_eq!(require_task_kinds(&seams.tasks), Ok(()));
    seams.tasks.retain(|t| t.kind != "anomaly_notify");
    let err = require_task_kinds(&seams.tasks).unwrap_err();
    assert!(err.contains("anomaly_notify"), "{err}");
    assert!(seams.require_custom_apps().is_err());
}

/// The persisted task-queue contract for the insights delivery and the monitor backfill.
#[test]
fn the_anomaly_task_kinds_are_the_ones_the_queue_holds() {
    assert_eq!(
        ANOMALY_TASK_KINDS,
        ["anomaly_notify", "metric_monitor_backfill"]
    );
}

/// Workspace previews' kinds are `oxy-api-previews`' since 2026-11-14; a
/// node without one would fail the queued check, drop, compare or sample.
#[test]
fn a_missing_preview_kind_is_a_startup_error_that_names_it() {
    let mut seams = complete();
    // The schema drop: the one preview kind still handed in through the seams
    // (the change check and compare left them in domain S3-7).
    seams.tasks.retain(|t| t.kind != "preview_schema_drop");
    let err = require_task_kinds(&seams.tasks).unwrap_err();
    assert!(err.contains("preview_schema_drop"), "{err}");
}

/// Without the TTL sweep, expired preview schemas are never dropped.
#[test]
fn a_missing_preview_maintenance_job_is_a_startup_error() {
    let mut seams = complete();
    seams.background.retain(|b| b.name != "preview_maintenance");
    let err = seams.require_custom_apps().unwrap_err();
    assert!(err.contains("preview_maintenance"), "{err}");
}

/// Without chat's listener a message reaches only the streams on the
/// replica that took the POST, so it is a boot error.
#[test]
fn a_missing_chat_listener_is_a_startup_error() {
    let mut seams = complete();
    seams
        .background
        .retain(|b| b.name != "chat_delivery_listener");
    let err = seams.require_custom_apps().unwrap_err();
    assert!(err.contains("chat_delivery_listener"), "{err}");
}

/// No hooks means inbox rows with no delivery, so it is a boot error.
#[test]
fn missing_notification_hooks_are_a_startup_error() {
    assert!(SurfaceSeams::empty().require_notifications().is_err());
    let seams = SurfaceSeams {
        notifications: Some(NotificationsSeam {
            install: |_, _, _| false,
            after_migrations: || Box::pin(async {}),
        }),
        ..SurfaceSeams::empty()
    };
    assert_eq!(seams.require_notifications(), Ok(()));
}

#[test]
fn a_task_kind_registered_twice_is_refused() {
    let mut seams = complete();
    seams.tasks.push(task("custom_app_staging_migrations"));
    let err = seams.require_custom_apps().unwrap_err();
    assert!(err.contains("registered twice"), "{err}");
}

/// On a split fleet the worker is the only process that runs these.
#[test]
fn a_missing_fleet_job_is_a_startup_error() {
    let mut seams = complete();
    seams
        .fleet_jobs
        .retain(|j| j.name != "custom_app_storage_sweeper");
    let err = seams.require_custom_apps().unwrap_err();
    assert!(err.contains("custom_app_storage_sweeper"), "{err}");
}

/// The outer mount is not a seam since depth agentic-4 B4b (`serve`
/// builds it over the driver ports and cannot start without it), so only
/// the background job is asked of the seams here.
#[test]
fn a_missing_background_job_is_a_startup_error() {
    let mut seams = complete();
    seams
        .background
        .retain(|b| b.name != "custom_app_usage_drain");
    let err = seams.require_custom_apps().unwrap_err();
    assert!(err.contains("custom_app_usage_drain"), "{err}");
}

/// A queue these ticks never reach: they enqueue nothing.
struct NoQueue;

#[async_trait::async_trait]
impl TaskQueue<DatabaseTransaction> for NoQueue {
    async fn enqueue(
        &self,
        _: &DatabaseTransaction,
        task: agentic_core::task_queue::NewTask<'_>,
    ) -> Result<(), agentic_core::task_queue::QueueError> {
        unreachable!("no tick here enqueues {}", task.task_id)
    }

    async fn enqueue_once(
        &self,
        _: &DatabaseTransaction,
        task: agentic_core::task_queue::NewTask<'_>,
        _: &agentic_core::task_queue::DedupeKey,
    ) -> Result<agentic_core::task_queue::Enqueued, agentic_core::task_queue::QueueError> {
        unreachable!("no tick here enqueues {}", task.task_id)
    }

    async fn count_live_under(
        &self,
        _: &DatabaseTransaction,
        scope: &agentic_core::task_queue::DedupeKey,
    ) -> Result<u64, agentic_core::task_queue::QueueError> {
        unreachable!("no tick here counts {}", scope.as_str())
    }

    async fn entry(
        &self,
        _: &DatabaseTransaction,
        task_id: &str,
    ) -> Result<Option<agentic_core::task_queue::QueueEntry>, agentic_core::task_queue::QueueError>
    {
        unreachable!("no tick here reads {task_id}")
    }

    async fn cancel_for_run(
        &self,
        _: &DatabaseTransaction,
        run_id: &str,
    ) -> Result<u64, agentic_core::task_queue::QueueError> {
        unreachable!("no tick here cancels {run_id}")
    }
}
