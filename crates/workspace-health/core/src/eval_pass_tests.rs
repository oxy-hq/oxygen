//! `eval_pass`'s tests, in their own file to keep the module under the size
//! limit (`bca.toml`).

use super::*;
use crate::evaluator::{DimensionResult, HealthDimension};
use crate::reconcile::{VerdictMeta, unreachable_verdict};
use crate::test_support::{SKIP_MSG, test_db};
use sea_orm::EntityTrait;

/// No reconcile checks and no smoke probes — what the live runners return
/// for a workspace with no project context, which every test workspace here
/// is (a random id with no `workspaces` row).
struct NoChecks;

/// No compiled revision, as the live reader answers for these test
/// workspaces (random ids with no `workspaces` row): the smoke config falls
/// through to the working copy, which `SmokeRunner`'s default reads as none.
struct NoCompiledConfig;

#[async_trait::async_trait]
impl CompiledConfigReader for NoCompiledConfig {
    async fn workspace_config(
        &self,
        _workspace_id: uuid::Uuid,
    ) -> Result<Option<serde_json::Value>, sea_orm::DbErr> {
        Ok(None)
    }
}

#[async_trait::async_trait]
impl ReconcileRunner for NoChecks {
    async fn run_checks(&self, _workspace_id: uuid::Uuid) -> Vec<DriftVerdict> {
        Vec::new()
    }
}

#[async_trait::async_trait]
impl SmokeRunner for NoChecks {
    async fn run_smoke(
        &self,
        _workspace_id: uuid::Uuid,
        _settings: &crate::smoke::SmokeSettings,
    ) -> Vec<SmokeVerdict> {
        Vec::new()
    }
}

/// No availability measured, as the live reader answers in a process with no
/// observability store: the dimension reports nothing.
struct NotMeasured;

#[async_trait::async_trait]
impl AppAvailabilityReader for NotMeasured {
    fn is_measured(&self) -> bool {
        false
    }

    async fn app_windows(
        &self,
        _org_id: &str,
        _app_id: &str,
        _windows_minutes: &[u32],
    ) -> Result<Vec<oxy_shared::burn_rate::AppAvailabilityWindow>, oxy_shared::errors::OxyError>
    {
        Ok(Vec::new())
    }
}

/// The alert port's fake: records each post, and refuses them all when
/// `fail` is set, the way the live poster answers a Slack outage.
#[derive(Default)]
struct RecordingPoster {
    fail: bool,
    posts: std::sync::Mutex<Vec<(String, String, String)>>,
}

#[async_trait::async_trait]
impl AlertPoster for RecordingPoster {
    async fn post_alert(
        &self,
        bot_token: &str,
        channel: &str,
        text: &str,
    ) -> Result<(), oxy_shared::errors::OxyError> {
        self.posts
            .lock()
            .unwrap()
            .push((bot_token.into(), channel.into(), text.into()));
        if self.fail {
            return Err(oxy_shared::errors::OxyError::RuntimeError(
                "slack chat.postMessage: channel_not_found".into(),
            ));
        }
        Ok(())
    }
}

#[tokio::test]
async fn single_eval_persists_healthy_row_for_idle_workspace() {
    let Some(db) = test_db().await else {
        eprintln!("{SKIP_MSG}");
        return;
    };
    let ws = uuid::Uuid::new_v4();
    let alerts = RecordingPoster::default();
    let runners = EvalRunners {
        reconcile: &NoChecks,
        smoke: &NoChecks,
        config: &NoCompiledConfig,
        alerts: &alerts,
        availability: &NotMeasured,
        admin_base_url: None,
        now: chrono::Utc::now(),
    };
    let summary = run_eval_pass_single(&db, ws, false, runners).await.unwrap();
    assert_eq!(summary, "evaluated=1 alerted=0");
    let row = entity::workspace_health_state::Entity::find_by_id(ws)
        .one(&db)
        .await
        .unwrap()
        .expect("a state row should be persisted for the idle workspace");
    assert_eq!(row.status, "healthy");
    assert!(
        alerts.posts.lock().unwrap().is_empty(),
        "a healthy first eval posts nothing"
    );
}

/// A [`SmokeRunner`] that records the workspace's persisted `last_smoke_at`
/// *at the moment the probe is invoked*. That is the only observable that
/// distinguishes "stamp committed before the probe" from "stamp committed
/// after it", and the former is what stops a probe that kills the process
/// from being retried forever.
struct StampObservingRunner {
    db: DatabaseConnection,
    seen: std::sync::Arc<std::sync::Mutex<Option<Option<chrono::DateTime<chrono::FixedOffset>>>>>,
}

#[async_trait::async_trait]
impl SmokeRunner for StampObservingRunner {
    async fn run_smoke(
        &self,
        workspace_id: uuid::Uuid,
        _settings: &crate::smoke::SmokeSettings,
    ) -> Vec<SmokeVerdict> {
        let stamp = entity::workspace_health_state::Entity::find_by_id(workspace_id)
            .one(&self.db)
            .await
            .unwrap()
            .and_then(|r| r.last_smoke_at);
        *self.seen.lock().unwrap() = Some(stamp);
        Vec::new()
    }
}

/// A smoke probe that hard-crashes the process (the MotherDuck connector
/// SIGSEGV) must not leave the workspace due forever. The only thing that
/// survives a crash is a committed row, so the stamp has to be written
/// *before* the probe is handed control — otherwise every restart re-runs the
/// same fatal probe and the pod never stays up.
#[tokio::test]
async fn smoke_stamp_is_committed_before_the_probe_runs() {
    let Some(db) = test_db().await else {
        eprintln!("{SKIP_MSG}");
        return;
    };
    let ws = uuid::Uuid::new_v4();
    let seen = std::sync::Arc::new(std::sync::Mutex::new(None));
    let runner = StampObservingRunner {
        db: db.clone(),
        seen: seen.clone(),
    };
    let reconcile = NoChecks;
    let slack = None;
    let labels = HashMap::new();
    let thresholds = HealthThresholds::from_env();
    let alerts = RecordingPoster::default();
    let ctx = EvalCtx {
        db: &db,
        reconcile: &reconcile,
        smoke: &runner,
        config: &NoCompiledConfig,
        admin_base_url: None,
        alerts: &alerts,
        availability: &NotMeasured,
        slack: &slack,
        labels: &labels,
        thresholds: &thresholds,
        now: chrono::Utc::now(),
        force_smoke: true,
    };

    let _ = resolve_smoke(&ctx, ws, &PrevState::default()).await;

    let observed = seen
        .lock()
        .unwrap()
        .expect("the smoke runner should have been invoked");
    assert!(
        observed.is_some(),
        "last_smoke_at must already be persisted when the probe is invoked, \
             or a probe that crashes the process is retried on every restart"
    );
}

/// Guard on the *narrowness* of the claim write, not on new behavior: the
/// claim runs mid-pass, when the status and payload it could restate are
/// already stale. Two regressions are pinned here: writing `status`/`reasons`/
/// `changed_at` (which would resurrect a stale status on every smoke pass),
/// and replacing `payload` wholesale rather than merging one key into it
/// (which would drop the verdicts the UI carries forward between smoke runs).
#[tokio::test]
async fn smoke_claim_touches_only_the_stamp_on_an_existing_row() {
    let Some(db) = test_db().await else {
        eprintln!("{SKIP_MSG}");
        return;
    };
    let ws = uuid::Uuid::new_v4();
    // A fixed instant with no sub-microsecond component, not `Utc::now()`:
    // Postgres `timestamptz` resolves to microseconds while `chrono` carries
    // nanoseconds, so a clock-derived fixture fails the round-trip comparison
    // below on any host whose clock is nanosecond-granular (Linux CI) while
    // passing on one that is microsecond-granular (macOS).
    let earlier = chrono::DateTime::from_timestamp(1_760_000_000, 0)
        .expect("valid fixed timestamp")
        .fixed_offset();
    entity::workspace_health_state::Entity::insert(entity::workspace_health_state::ActiveModel {
        workspace_id: Set(ws),
        status: Set("unhealthy".to_string()),
        reasons: Set(json!(["warehouse unreachable"])),
        changed_at: Set(earlier),
        updated_at: Set(earlier),
        payload: Set(Some(json!({"marker": "original"}))),
        last_smoke_at: Set(None),
        last_alerted_at: Set(Some(earlier)),
        alerted_failures: Set(None),
    })
    .exec(&db)
    .await
    .unwrap();

    let now = chrono::Utc::now().fixed_offset();
    claim_smoke_attempt(&db, ws, now, &SmokeTestConfig::default()).await;

    let row = entity::workspace_health_state::Entity::find_by_id(ws)
        .one(&db)
        .await
        .unwrap()
        .expect("row should still exist");
    assert!(row.last_smoke_at.is_some(), "the stamp must be claimed");
    assert_eq!(row.status, "unhealthy", "claim must not restate status");
    assert_eq!(
        row.reasons,
        json!(["warehouse unreachable"]),
        "claim must not restate reasons"
    );
    assert_eq!(
        row.changed_at, earlier,
        "claim must not disturb the transition time"
    );

    let payload = row.payload.expect("payload should still be present");
    assert_eq!(
        payload.get("marker"),
        Some(&json!("original")),
        "claim must merge into the payload, never replace it"
    );
    assert!(
        payload.get("smoke_attempted_config").is_some(),
        "claim must record the config it is about to run, or the cadence gate \
             short-circuits on a config difference and the probe repeats forever"
    );
    assert_eq!(
        payload.as_object().map(|o| o.len()),
        Some(2),
        "claim must add exactly one key — every other part of the payload \
             belongs to the pass that completes"
    );
}

/// Counts invocations; the probe itself does nothing. Stands in for a probe
/// that killed the process: it returns without the surrounding pass ever
/// reaching `upsert_state`.
struct CountingRunner {
    calls: std::sync::Arc<std::sync::atomic::AtomicUsize>,
}

#[async_trait::async_trait]
impl SmokeRunner for CountingRunner {
    async fn run_smoke(
        &self,
        _workspace_id: uuid::Uuid,
        _settings: &crate::smoke::SmokeSettings,
    ) -> Vec<SmokeVerdict> {
        self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Vec::new()
    }
}

/// The actual regression, on the **scheduled** path.
///
/// `force_smoke: true` bypasses `smoke_due` entirely, so a forced pass cannot
/// observe this: the crash loop lives in the cadence gate. A probe that kills
/// the process leaves `upsert_state` unrun, so nothing it would have written
/// survives — only what the claim committed. The next pass must therefore see
/// enough state to decline, or every restart re-runs the same fatal probe.
#[tokio::test]
async fn a_crashed_probe_is_not_retried_on_the_next_scheduled_pass() {
    let Some(db) = test_db().await else {
        eprintln!("{SKIP_MSG}");
        return;
    };
    let ws = uuid::Uuid::new_v4();
    let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let runner = CountingRunner {
        calls: calls.clone(),
    };
    let reconcile = NoChecks;
    let slack = None;
    let labels = HashMap::new();
    let thresholds = HealthThresholds::from_env();
    let alerts = RecordingPoster::default();
    let ctx = EvalCtx {
        db: &db,
        reconcile: &reconcile,
        smoke: &runner,
        config: &NoCompiledConfig,
        admin_base_url: None,
        alerts: &alerts,
        availability: &NotMeasured,
        slack: &slack,
        labels: &labels,
        thresholds: &thresholds,
        now: chrono::Utc::now(),
        // The scheduled path — this is the whole point of the test.
        force_smoke: false,
    };

    // Pass 1: nothing persisted yet, so the probes are due and run. The pass
    // then "crashes": we simply never call `upsert_state`.
    let prev1 = load_prev_state(&db, ws).await;
    let _ = resolve_smoke(&ctx, ws, &prev1).await;
    assert_eq!(
        calls.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "the first scheduled pass should run the probes"
    );

    // Pass 2: a fresh process re-reads state from the database — only the
    // claim survived.
    let prev2 = load_prev_state(&db, ws).await;
    let _ = resolve_smoke(&ctx, ws, &prev2).await;
    assert_eq!(
        calls.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "a probe that killed the process must not be retried on the next \
             scheduled pass — that is the crash loop"
    );

    // Pass 3: a *completing* pass. This is the one that rebuilds `payload`
    // wholesale, so it is where the claim's key is at risk of being erased —
    // and a skipped smoke run carries the produced-under config, which is
    // still null here because no pass has ever finished the probes.
    let mut signals = WorkspaceSignals::empty(ws);
    let _ = eval_and_persist(&ctx, &mut signals).await;
    assert_eq!(
        calls.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "the completing pass is inside the cadence and must not probe either"
    );

    // Pass 4: the loop closes here or it doesn't. If pass 3 dropped the
    // attempted config, the gate sees a config difference again and re-runs
    // the fatal probe — a crash every couple of eval passes rather than once
    // per smoke interval.
    let prev4 = load_prev_state(&db, ws).await;
    let _ = resolve_smoke(&ctx, ws, &prev4).await;
    assert_eq!(
        calls.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "a completing pass must not erase the attempted config the claim \
             wrote, or the next pass re-runs the probe that killed the process"
    );
}

/// A rollup whose failing dimensions are `dims`, each with a reason string
/// carrying the kind of live count that drifts between passes.
fn health_of(status: HealthStatus, dims: &[(HealthDimension, HealthStatus)]) -> WorkspaceHealth {
    let dimensions: Vec<DimensionResult> = dims
        .iter()
        .map(|(dimension, status)| DimensionResult {
            dimension: *dimension,
            status: *status,
            reason: Some(format!("{dimension:?} is {}", status.as_str())),
        })
        .collect();
    WorkspaceHealth {
        workspace_id: uuid::Uuid::nil(),
        status,
        reasons: dimensions.iter().filter_map(|d| d.reason.clone()).collect(),
        dimensions,
    }
}

fn failures(dims: &[(HealthDimension, HealthStatus)]) -> Vec<DimensionFailure> {
    dims.iter()
        .map(|(dimension, status)| DimensionFailure {
            dimension: *dimension,
            status: *status,
        })
        .collect()
}

fn alerted_prev(hours_ago: i64, dims: &[(HealthDimension, HealthStatus)]) -> PrevState {
    PrevState {
        status: Some(HealthStatus::Unhealthy),
        last_alerted_at: Some(
            (chrono::Utc::now() - chrono::Duration::hours(hours_ago)).fixed_offset(),
        ),
        alerted_failures: Some(failures(dims)),
        ..PrevState::default()
    }
}

#[test]
fn a_silent_pass_carries_the_alert_clock_forward() {
    // The reminder must be measured from the last page, not from the last eval
    // pass — those are 10 minutes apart, so re-stamping here would mean the 6h
    // reminder never comes due.
    let broken = [(HealthDimension::JobLiveness, HealthStatus::Unhealthy)];
    let prev = alerted_prev(2, &broken);
    let next = next_alert_state(
        &health_of(HealthStatus::Unhealthy, &broken),
        &prev,
        false,
        chrono::Utc::now(),
    );
    assert_eq!(next.last_alerted_at, prev.last_alerted_at);
    assert_eq!(next.failures, prev.alerted_failures);
}

#[test]
fn a_pushed_message_stamps_the_clock_and_the_failing_dimensions() {
    let now = chrono::Utc::now();
    let broken = [
        (HealthDimension::JobLiveness, HealthStatus::Unhealthy),
        (HealthDimension::Queue, HealthStatus::Unhealthy),
    ];
    let next = next_alert_state(
        &health_of(HealthStatus::Unhealthy, &broken),
        &alerted_prev(7, &broken[..1]),
        true,
        now,
    );
    assert_eq!(next.last_alerted_at, Some(now.fixed_offset()));
    assert_eq!(next.failures, Some(failures(&broken)));
}

#[test]
fn what_we_persist_is_dimensions_not_reason_text() {
    // The alert-storm regression, at the storage end: persisting reason
    // strings would make the next pass compare against text that has already
    // moved on ("3/10 runs failed (30%)" → "4/12 … (33%)") and page again.
    let broken = [(HealthDimension::JobLiveness, HealthStatus::Unhealthy)];
    let next = next_alert_state(
        &health_of(HealthStatus::Unhealthy, &broken),
        &alerted_prev(7, &broken),
        true,
        chrono::Utc::now(),
    );
    let stored = json!(next.failures.unwrap());
    assert_eq!(
        stored,
        json!([{ "dimension": "job_liveness", "status": "unhealthy" }])
    );
    // And it round-trips back through the column into the same value.
    let back: Vec<DimensionFailure> = serde_json::from_value(stored).unwrap();
    assert_eq!(back, failures(&broken));
}

#[test]
fn leaving_unhealthy_clears_the_alert_clock() {
    // So the next outage pages immediately instead of inheriting a clock that
    // says "we already told them 20 minutes ago".
    for status in [HealthStatus::Healthy, HealthStatus::Degraded] {
        let next = next_alert_state(
            &health_of(status, &[]),
            &alerted_prev(
                1,
                &[(HealthDimension::JobLiveness, HealthStatus::Unhealthy)],
            ),
            false,
            chrono::Utc::now(),
        );
        assert_eq!(next.last_alerted_at, None);
        assert_eq!(next.failures, None);
    }
}

fn empty_signals() -> WorkspaceSignals {
    WorkspaceSignals {
        workspace_id: uuid::Uuid::nil(),
        failed_runs: 0,
        timed_out_runs: 0,
        total_runs: 0,
        airway_last_run_failed: false,
        airway_completed_with_errors: false,
        open_high_anomalies: 0,
        open_medium_anomalies: 0,
        dead_letter_count: 0,
        failing_anomaly_scan: None,
        reconciliation: Vec::new(),
        smoke: Vec::new(),
        custom_apps: Vec::new(),
    }
}

#[test]
fn apply_reconciliation_sets_verdicts() {
    let mut s = empty_signals();
    let meta = VerdictMeta {
        check: "c".to_string(),
        description: None,
        actual_label: "Actual".to_string(),
        expected_label: "Expected".to_string(),
        window: crate::reconcile::ResolvedWindow {
            dates: ["2026-07-12".to_string(), "2026-07-18".to_string()],
            timezone: "UTC".to_string(),
        },
    };
    apply_reconciliation(&mut s, vec![unreachable_verdict(&meta, "toast")]);
    assert_eq!(s.reconciliation.len(), 1);
    assert_eq!(s.reconciliation[0].status, HealthStatus::Degraded);
}

#[test]
fn cached_smoke_verdicts_survive_a_payload_round_trip() {
    // This is the carry-forward path: on the ~35 eval passes between two 6h
    // smoke runs, the dimension's value comes from here.
    use crate::smoke::{SmokeProbeKind, failed};
    let stored = json!({
        "smoke": [ failed(SmokeProbeKind::Semantic, "orders", "boom".into(), 7) ]
    });
    let back = cached_smoke_verdicts(Some(&stored));
    assert_eq!(back.len(), 1);
    assert_eq!(back[0].check, "semantic:orders");
    assert_eq!(back[0].status, HealthStatus::Unhealthy);
}

#[test]
fn missing_or_malformed_smoke_payload_yields_no_verdicts() {
    // A row written before the smoke dimension existed, and a corrupted one:
    // both must read as "hasn't run yet" rather than wedging the pass.
    assert!(cached_smoke_verdicts(None).is_empty());
    assert!(cached_smoke_verdicts(Some(&json!({ "reconciliation": [] }))).is_empty());
    assert!(cached_smoke_verdicts(Some(&json!({ "smoke": "not-an-array" }))).is_empty());
}

#[test]
fn cached_smoke_config_round_trips_and_fails_safe() {
    let cfg = SmokeTestConfig {
        semantic: oxy_config::health_check::SemanticProbeConfig::Sweep(true),
        ..SmokeTestConfig::default()
    };
    let back = cached_smoke_config(Some(&json!({ "smoke_config": cfg })));
    assert_eq!(back.as_ref().map(|c| c.semantic.enabled()), Some(true));

    // A row from before this key existed, a null (smoke switched off), and a
    // corrupted value all read as "unknown" → the probes re-run. Never as an
    // empty config, which would silently match nothing and freeze the tab.
    assert!(cached_smoke_config(None).is_none());
    assert!(cached_smoke_config(Some(&json!({ "smoke": [] }))).is_none());
    assert!(cached_smoke_config(Some(&json!({ "smoke_config": null }))).is_none());
    assert!(cached_smoke_config(Some(&json!({ "smoke_config": "nonsense" }))).is_none());
}

/// `notify` over the alert port: what reaches the ops channel, and that a post
/// which did not land reports `false`, so `last_alerted_at` is not stamped.
async fn notify_with(alerts: &RecordingPoster, decision: AlertDecision) -> bool {
    let db = DatabaseConnection::default(); // never queried by `notify`
    let slack = Some(("xoxb-ops".to_string(), "C-OPS".to_string()));
    let labels = HashMap::new();
    let thresholds = HealthThresholds::from_env();
    let ctx = EvalCtx {
        db: &db,
        reconcile: &NoChecks,
        smoke: &NoChecks,
        config: &NoCompiledConfig,
        admin_base_url: None,
        alerts,
        availability: &NotMeasured,
        slack: &slack,
        labels: &labels,
        thresholds: &thresholds,
        now: chrono::Utc::now(),
        force_smoke: false,
    };
    let health = WorkspaceHealth {
        workspace_id: uuid::Uuid::new_v4(),
        status: HealthStatus::Unhealthy,
        dimensions: Vec::new(),
        reasons: vec!["reconcile drift on orders".into()],
    };
    notify(&ctx, &health, &PrevState::default(), decision).await
}

#[tokio::test]
async fn a_landed_alert_reports_sent_with_the_ops_target_and_reasons() {
    let alerts = RecordingPoster::default();
    assert!(notify_with(&alerts, AlertDecision::Alert).await);
    let posts = alerts.posts.lock().unwrap();
    let [(token, channel, text)] = posts.as_slice() else {
        panic!("expected one post, got {posts:?}");
    };
    assert_eq!((token.as_str(), channel.as_str()), ("xoxb-ops", "C-OPS"));
    assert!(text.starts_with(":rotating_light: Workspace "), "{text}");
    assert!(text.ends_with("\n• reconcile drift on orders"), "{text}");
}

#[tokio::test]
async fn a_failed_post_is_not_reported_as_sent() {
    let alerts = RecordingPoster {
        fail: true,
        ..Default::default()
    };
    assert!(!notify_with(&alerts, AlertDecision::Alert).await);
    assert_eq!(alerts.posts.lock().unwrap().len(), 1, "the post was tried");
}

#[tokio::test]
async fn a_silent_decision_posts_nothing() {
    let alerts = RecordingPoster::default();
    assert!(!notify_with(&alerts, AlertDecision::Silent).await);
    assert!(alerts.posts.lock().unwrap().is_empty());
}
