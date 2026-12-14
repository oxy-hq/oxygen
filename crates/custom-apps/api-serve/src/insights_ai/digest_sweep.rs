//! The digest every few hours, without anyone asking: once per window, queue a
//! digest for each app environment that recorded sessions in it.
//!
//! A fleet job (claimed per interval, so one replica queues), and only a
//! queuer: the digest itself is the same queued task an admin's button asks
//! for, keyed by the same window, so a button pressed in a window the sweep
//! already covered finds the run that is there.

use std::collections::HashMap;
use std::time::Duration;

use entity::prelude::Apps;
use sea_orm::{ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter};
use uuid::Uuid;

use super::routes::DIGEST_WINDOW_SECS;
use super::task::{InsightsAiTask, Subject, enqueue};

/// The `fleet_job_claims` row the sweep claims each interval.
pub const SWEEP_JOB: &str = "custom_app_insights_digest_sweep";
/// How far back a digest reads. Wider than the window, so a digest reads as
/// "the last day", not "the last six hours".
const DIGEST_HOURS: u32 = 24;

pub fn spawn_periodic_sweep(db: DatabaseConnection, shutdown: tokio_util::sync::CancellationToken) {
    let pass_db = db.clone();
    tokio::spawn(oxy_host_dispatch::fleet_claim::run_claimed(
        db,
        SWEEP_JOB,
        Duration::from_secs(DIGEST_WINDOW_SECS as u64),
        shutdown.cancelled_owned(),
        move || {
            let db = pass_db.clone();
            async move {
                if let Err(e) = sweep_once(&db).await {
                    tracing::warn!(error = %e, "session insights digest sweep failed");
                }
            }
        },
    ));
}

/// Queue this window's digests. Returns how many were newly queued.
pub async fn sweep_once(db: &DatabaseConnection) -> Result<usize, String> {
    let Some(store) = oxy_observability::global::get_global().and_then(|s| s.session_insights())
    else {
        return Ok(0);
    };
    // The rows privacy deletes masked since the last pass leave the disk: one
    // rewrite for all of them, queued without a wait (`purge_deleted_rows`).
    if let Err(e) = store.purge_deleted_rows().await {
        tracing::warn!(error = %e, "masked session rows not queued for removal");
    }
    let recent = store
        .apps_with_recent_replays(DIGEST_WINDOW_SECS as u32 / 3600)
        .await
        .map_err(|e| e.to_string())?;
    if recent.is_empty() {
        return Ok(0);
    }
    let ids: Vec<Uuid> = recent
        .iter()
        .filter_map(|(_, app, _)| Uuid::parse_str(app).ok())
        .collect();
    let apps: HashMap<Uuid, entity::apps::Model> = Apps::find()
        .filter(entity::apps::Column::Id.is_in(ids))
        .all(db)
        .await
        .map_err(|e| e.to_string())?
        .into_iter()
        .map(|a| (a.id, a))
        .collect();
    let now = chrono::Utc::now().timestamp();
    let window = now - now.rem_euclid(DIGEST_WINDOW_SECS);
    let mut queued = 0;
    for (_, app_id, environment) in recent {
        let Some(app) = Uuid::parse_str(&app_id).ok().and_then(|id| apps.get(&id)) else {
            continue;
        };
        // A digest reads stored screens, already stripped of the base path, so
        // the org slug the base is built from is not needed here.
        let mut task = InsightsAiTask::of(
            app,
            "",
            &environment,
            Subject::Digest {
                hours: DIGEST_HOURS,
                window,
            },
        );
        task.base_path = String::new();
        match enqueue(db, &task).await {
            Ok(true) => queued += 1,
            Ok(false) => {}
            Err(e) => tracing::warn!(app_id = %app.id, "insights digest not queued: {e}"),
        }
    }
    Ok(queued)
}
