//! `/admin/internal-jobs/workers`, `/scheduled`, `/run-reaper`, `/run-retention` —
//! the worker fleet, the registry of periodic system jobs, and the two fleet-wide
//! actions an operator can run on demand.
//!
//! Split out of `internal_jobs.rs` by responsibility; the routes are mounted there.

use axum::Json;
use axum::http::StatusCode;
use axum::response::Response;
use chrono::{DateTime, FixedOffset, Utc};
use sea_orm::{DatabaseBackend, FromQueryResult, Statement};
use serde::Serialize;
use serde_json::json;

use super::internal_jobs_audit::{REAPER_RUN, RETENTION_RUN};
use super::internal_jobs_reach::{deny_out_of_scope_fleet, run_scope_clause};
use oxy_access::staff::admin_scope::AdminScope;
use oxy_surface_core::admin_db::{connect, db_err};
use oxy_surface_core::audit::{AuditEntry, RequestActor, record_best_effort};

// Worker fleet

/// One worker: what the queue says it did, and what it says about itself.
///
/// `state` is `live`, `lost` (registered, not stopped, silent for longer than
/// `oxy_airconductor::crud::WORKER_LIVE_SECS`), `stopped` (it shut down cleanly) or
/// `unregistered` (it appears in queue rows but never announced itself). The
/// registry fields are `None` for an unregistered worker.
#[derive(Serialize, Debug)]
pub struct WorkerDto {
    pub worker_id: String,
    pub last_claim_at: Option<DateTime<FixedOffset>>,
    pub inflight_count: i64,
    pub state: &'static str,
    pub role: Option<String>,
    pub host: Option<String>,
    pub version: Option<String>,
    pub commit_sha: Option<String>,
    pub max_inflight: Option<i32>,
    pub started_at: Option<DateTime<FixedOffset>>,
    pub last_seen_at: Option<DateTime<FixedOffset>>,
    pub stopped_at: Option<DateTime<FixedOffset>>,
}

#[derive(Serialize, Debug)]
pub struct WorkersResponse {
    pub supported: bool,
    pub workers: Vec<WorkerDto>,
}

#[derive(Debug, FromQueryResult)]
struct WorkerRow {
    worker_id: String,
    last_claim_at: Option<DateTime<FixedOffset>>,
    inflight_count: i64,
    role: Option<String>,
    host: Option<String>,
    version: Option<String>,
    commit_sha: Option<String>,
    max_inflight: Option<i32>,
    started_at: Option<DateTime<FixedOffset>>,
    last_seen_at: Option<DateTime<FixedOffset>>,
    stopped_at: Option<DateTime<FixedOffset>>,
}

/// Where a worker stands, from its registry row and the time `now`. The clock is an
/// argument so the boundary can be tested; a worker is lost only once it has been
/// silent for MORE than the live window.
pub(super) fn worker_state(
    stopped_at: Option<&DateTime<FixedOffset>>,
    last_seen_at: Option<&DateTime<FixedOffset>>,
    now: DateTime<FixedOffset>,
) -> &'static str {
    if stopped_at.is_some() {
        return "stopped";
    }
    let Some(seen) = last_seen_at else {
        return "unregistered";
    };
    let silent = now.signed_duration_since(*seen);
    if silent > chrono::Duration::seconds(oxy_airconductor::crud::WORKER_LIVE_SECS) {
        "lost"
    } else {
        "live"
    }
}

impl WorkerRow {
    fn into_dto(self, now: DateTime<FixedOffset>) -> WorkerDto {
        let state = worker_state(self.stopped_at.as_ref(), self.last_seen_at.as_ref(), now);
        WorkerDto {
            worker_id: self.worker_id,
            last_claim_at: self.last_claim_at,
            inflight_count: self.inflight_count,
            state,
            role: self.role,
            host: self.host,
            version: self.version,
            commit_sha: self.commit_sha,
            max_inflight: self.max_inflight,
            started_at: self.started_at,
            last_seen_at: self.last_seen_at,
            stopped_at: self.stopped_at,
        }
    }
}

/// The workers query. `in_scope` is the grant's run clause (empty when unbounded).
///
/// `agg` is what the queue says: per worker, the rows it touched in the last 24 h or
/// still holds, and how many are in flight. An unbounded grant FULL JOINs it to the
/// registry rows seen in the last 24 h, so an idle worker with no claims appears and a
/// worker only the queue knows appears unregistered. A bounded grant keeps its old
/// reach (only workers that touched its orgs' tasks, counted over those tasks) and
/// LEFT JOINs the registry for the extra fields.
///
/// Live and lost workers come first, then the most recently active.
fn workers_sql(bounded: bool, in_scope: &str) -> String {
    let join = if bounded {
        "LEFT JOIN agentic_workers wk ON wk.worker_id = agg.worker_id"
    } else {
        "FULL OUTER JOIN (SELECT * FROM agentic_workers \
             WHERE last_seen_at > now() - interval '24 hours') wk \
             ON wk.worker_id = agg.worker_id"
    };
    format!(
        "WITH agg AS ( \
             SELECT worker_id, \
                    MAX(claimed_at) AS last_claim_at, \
                    COUNT(*) FILTER (WHERE queue_status = 'claimed') AS inflight_count \
             FROM agentic_task_queue \
             WHERE worker_id IS NOT NULL \
               AND (queue_status = 'claimed' OR claimed_at > now() - interval '24 hours')\
               {in_scope} \
             GROUP BY worker_id) \
         SELECT COALESCE(wk.worker_id, agg.worker_id) AS worker_id, \
                agg.last_claim_at AS last_claim_at, \
                COALESCE(agg.inflight_count, 0) AS inflight_count, \
                wk.role AS role, wk.host AS host, wk.version AS version, \
                wk.commit_sha AS commit_sha, wk.max_inflight AS max_inflight, \
                wk.started_at AS started_at, wk.last_seen_at AS last_seen_at, \
                wk.stopped_at AS stopped_at \
         FROM agg {join} \
         ORDER BY (wk.worker_id IS NOT NULL AND wk.stopped_at IS NULL) DESC, \
                  GREATEST(wk.last_seen_at, agg.last_claim_at) DESC NULLS LAST, \
                  COALESCE(wk.worker_id, agg.worker_id)"
    )
}

pub async fn list_workers(scope: AdminScope) -> Result<Json<WorkersResponse>, Response> {
    let db = connect(&oxy_platform::ProcessPlatformDb).await?;
    // A bounded grant sees the workers that touched ITS orgs' tasks, counted
    // over those tasks only — not the fleet's whole in-flight load.
    let mut values: Vec<sea_orm::Value> = Vec::new();
    let in_scope = run_scope_clause("run_id", scope.orgs(), &mut values);
    let sql = workers_sql(scope.orgs().is_some(), &in_scope);
    let rows = WorkerRow::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        sql,
        values,
    ))
    .all(&db)
    .await
    .map_err(db_err)?;

    let now = Utc::now().fixed_offset();
    Ok(Json(WorkersResponse {
        supported: true,
        workers: rows.into_iter().map(|r| r.into_dto(now)).collect(),
    }))
}

// Scheduled jobs registry (static for now)

#[derive(Serialize, Debug)]
pub struct ScheduledJobDto {
    pub name: &'static str,
    pub interval_secs: u64,
    pub description: &'static str,
    pub last_known_run_at: Option<DateTime<FixedOffset>>,
    pub trigger_path: Option<&'static str>,
}

/// The registry names the platform's own loops, not any tenant's: ruled
/// platform-wide (2026-10-03, `roles-and-authorization.md`), so a bounded grant is refused.
pub(super) async fn list_scheduled(
    scope: AdminScope,
) -> Result<Json<Vec<ScheduledJobDto>>, StatusCode> {
    scope.require_platform()?;
    Ok(Json(scheduled_jobs()))
}

/// Static registry — wiring real `last_known_run_at` is future work; for
/// now this lets the UI surface the periodic loops that exist in the
/// runtime so on-call knows what's supposed to be running.
pub(crate) fn scheduled_jobs() -> Vec<ScheduledJobDto> {
    vec![
        ScheduledJobDto {
            name: "reaper",
            interval_secs: 30,
            description: "Resets stale claims so dead workers' work can be re-claimed (or dead-lettered when claim_count >= max_claims).",
            last_known_run_at: None,
            trigger_path: Some("/api/admin/internal-jobs/run-reaper"),
        },
        ScheduledJobDto {
            name: "matcher_health_probe",
            interval_secs: 60,
            description: "Self-NOTIFYs on the task router's health channel so listeners can observe LISTEN/NOTIFY stalls.",
            last_known_run_at: None,
            trigger_path: None,
        },
        ScheduledJobDto {
            name: "worker_recovery_loop",
            interval_secs: 30,
            description: "Pre-pass reaper tick from the standalone `oxy worker` process (in addition to the in-server reaper).",
            last_known_run_at: None,
            trigger_path: None,
        },
        ScheduledJobDto {
            name: "task_queue_retention",
            // Reflect the live (env-tunable) sweep cadence so the operator sees
            // the real interval, not a hardcoded guess.
            interval_secs: oxy_airconductor::background::RetentionConfig::from_env()
                .interval
                .as_secs(),
            description: "Prunes old terminal task-queue rows (completed/cancelled after OXY_TASK_QUEUE_RETENTION_DAYS, failed/dead after OXY_TASK_QUEUE_DEAD_RETENTION_DAYS) so internal-job history doesn't clutter the DB.",
            last_known_run_at: None,
            trigger_path: Some("/api/admin/internal-jobs/run-retention"),
        },
    ]
}

// Run reaper now

#[derive(Serialize, Debug)]
pub struct RunReaperResponse {
    pub rows_affected: u64,
}

pub async fn run_reaper(
    axum::extract::State(observers): axum::extract::State<agentic_runtime::state::RunObservers>,
    scope: AdminScope,
    actor: RequestActor,
) -> Result<Json<RunReaperResponse>, Response> {
    let db = connect(&oxy_platform::ProcessPlatformDb).await?;
    deny_out_of_scope_fleet(&scope)?;
    let dead_letter = oxy_airconductor::crud::DeadLetterPorts::new(
        std::sync::Arc::new(agentic_runtime::run_ledger::DurableRunLedger),
        observers,
    );
    let transport = oxy_airconductor::transport::DurableTransport::new(db.clone(), &dead_letter);
    let rows_affected = transport.run_reaper().await.total();
    let entry = AuditEntry::for_request(&actor, REAPER_RUN)
        .target("queue_job", "reaper", "reaper")
        .metadata(json!({ "rows_affected": rows_affected }));
    record_best_effort(&db, entry).await;
    Ok(Json(RunReaperResponse { rows_affected }))
}

// Run retention prune now

#[derive(Serialize, Debug)]
pub struct RunRetentionResponse {
    pub rows_deleted: u64,
}

/// Manually sweep old terminal task-queue rows using the same retention
/// windows the periodic loop uses (read from the environment). Lets an
/// operator reclaim space immediately instead of waiting for the next cycle.
pub async fn run_retention(
    scope: AdminScope,
    actor: RequestActor,
) -> Result<Json<RunRetentionResponse>, Response> {
    let db = connect(&oxy_platform::ProcessPlatformDb).await?;
    deny_out_of_scope_fleet(&scope)?;
    let cfg = oxy_airconductor::background::RetentionConfig::from_env();
    // Retention deletes terminal queue rows; it ends no run, so nobody is told.
    let dead_letter = oxy_airconductor::crud::DeadLetterPorts::new(
        std::sync::Arc::new(agentic_runtime::run_ledger::DurableRunLedger),
        agentic_runtime::state::RunObservers::none(),
    );
    let transport = oxy_airconductor::transport::DurableTransport::new(db.clone(), &dead_letter);
    let rows_deleted = transport
        .run_retention(cfg.completed_ttl, cfg.dead_ttl)
        .await;
    let entry = AuditEntry::for_request(&actor, RETENTION_RUN)
        .target("queue_job", "retention", "retention")
        .metadata(json!({ "rows_deleted": rows_deleted }));
    record_best_effort(&db, entry).await;
    Ok(Json(RunRetentionResponse { rows_deleted }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(rfc3339: &str) -> DateTime<FixedOffset> {
        DateTime::parse_from_rfc3339(rfc3339).unwrap()
    }

    const NOW: &str = "2026-12-19T12:00:00Z";

    #[test]
    fn a_stopped_worker_is_stopped_however_recently_it_was_seen() {
        let now = at(NOW);
        let seen = at("2026-12-19T11:59:59Z");
        assert_eq!(worker_state(Some(&seen), Some(&seen), now), "stopped");
    }

    #[test]
    fn a_worker_with_no_registry_row_is_unregistered() {
        assert_eq!(worker_state(None, None, at(NOW)), "unregistered");
    }

    #[test]
    fn a_worker_seen_inside_the_window_is_live() {
        let now = at(NOW);
        assert_eq!(
            worker_state(None, Some(&at("2026-12-19T11:59:30Z")), now),
            "live"
        );
    }

    #[test]
    fn the_window_boundary_is_live_and_one_second_past_it_is_lost() {
        let now = at(NOW);
        // WORKER_LIVE_SECS (45) exactly: not yet older than the window.
        assert_eq!(
            worker_state(None, Some(&at("2026-12-19T11:59:15Z")), now),
            "live"
        );
        assert_eq!(
            worker_state(None, Some(&at("2026-12-19T11:59:14Z")), now),
            "lost"
        );
    }

    #[test]
    fn a_long_silent_unstopped_worker_is_lost() {
        let now = at(NOW);
        assert_eq!(
            worker_state(None, Some(&at("2026-12-18T12:00:00Z")), now),
            "lost"
        );
    }

    #[test]
    fn a_bounded_grant_left_joins_the_registry_and_an_unbounded_one_full_joins_it() {
        let bounded = workers_sql(true, " AND run_id IN (SELECT 1)");
        assert!(
            bounded.contains("LEFT JOIN agentic_workers wk"),
            "{bounded}"
        );
        assert!(!bounded.contains("FULL OUTER JOIN"), "{bounded}");
        assert!(bounded.contains("AND run_id IN (SELECT 1)"), "{bounded}");

        let unbounded = workers_sql(false, "");
        assert!(unbounded.contains("FULL OUTER JOIN"), "{unbounded}");
        assert!(
            !unbounded.contains("LEFT JOIN agentic_workers"),
            "{unbounded}"
        );
    }
}
