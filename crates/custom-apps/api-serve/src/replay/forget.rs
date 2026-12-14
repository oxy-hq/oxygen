//! The rest of a viewer's privacy delete (`read::delete_user_replays`): what
//! was written about their recordings, and what arrived while the delete ran.
//!
//! The order is the point. The notes go **first**, while the index rows still
//! name the recordings: a failure there leaves everything in place, so asking
//! again finds the same recordings and finishes the job. Done after the rows,
//! a failure would strand the notes, with nothing left to find them by. The
//! late chunks go **last**, once the rows are gone. A chunk whose index row was
//! still on its way is caught by the follow-up pass ([`forget_received_by`]).

use axum::http::StatusCode;
use axum::response::Response;
use entity::apps;
use oxy_observability::{AppKey, SessionInsightsStore};

use crate::insights_http::error_response;
use oxy_custom_apps::storage::replays;

/// Drop the model's notes about the recordings `keys` belong to: their session
/// notes, and every digest or answer citing one.
pub(crate) async fn forget_notes(
    store: &dyn SessionInsightsStore,
    app: AppKey<'_>,
    keys: &[String],
) -> Result<(), Response> {
    let app_id = app.app_id.to_string();
    let ids = replays::recording_ids(keys);
    store
        .delete_insight_notes_for_recordings(app, &ids)
        .await
        .map_err(|e| {
            tracing::warn!("insight note delete failed for app {app_id}: {e}");
            error_response(
                StatusCode::BAD_GATEWAY,
                "notes about the recordings could not be cleared; nothing was deleted, try again",
            )
        })
}

/// The first pass's last steps, after the notes and the bytes: the index rows,
/// the late chunks, then the follow-up rounds. A row delete that fails or runs
/// past the serving timeout may still finish in ClickHouse, and a retry would
/// then find no keys to clear late chunks by. So the late chunks and the rounds
/// go regardless, and the rounds, which take every row taken in by now, finish
/// the job; the admin is told it continues.
pub(crate) async fn finish_first_pass(
    store: &dyn SessionInsightsStore,
    app: &apps::Model,
    user_id: &str,
    keys: &[String],
) -> Result<(), Response> {
    let (org_id, app_id) = (app.org_id.to_string(), app.id.to_string());
    let key = AppKey {
        org_id: &org_id,
        app_id: &app_id,
    };
    let rows = store.delete_replay_rows_for_user(key, user_id, None).await;
    delete_late_chunks(&app_id, keys).await;
    let queued = super::forget_task::queue_follow_up(app, user_id).await;
    let Err(e) = rows else {
        return queued;
    };
    tracing::warn!(%app_id, "replay index delete did not finish here: {e}");
    Err(error_response(
        StatusCode::BAD_GATEWAY,
        if queued.is_ok() {
            "recordings deleted; their index is still being cleared, and that finishes in \
             the background within ten minutes"
        } else {
            "recordings deleted, index not cleared; delete again"
        },
    ))
}

/// Delete the recordings' whole directories, so a chunk that landed after the
/// keys were read (a tab still open) does not survive unindexed. Best-effort:
/// a miss expires with its day.
pub(crate) async fn delete_late_chunks(app_id: &str, keys: &[String]) {
    let dirs = replays::recording_dirs(keys, chrono::Utc::now().date_naive());
    if let Err(e) = replays::delete_recording_dirs(&dirs).await {
        tracing::warn!("late replay chunks not cleared for app {app_id}: {e}");
    }
}

/// The follow-up pass (`super::forget_task`): the chunks of `user_id` the
/// server had taken in by `received_by_ms` whose index rows landed after the
/// first pass. Same order as the first pass, notes first; the chunks go by key,
/// never by directory, so a recording the person went on with after the delete
/// keeps what came after it. Every step is idempotent. How many it found.
pub(crate) async fn forget_received_by(
    store: &dyn SessionInsightsStore,
    app: AppKey<'_>,
    user_id: &str,
    received_by_ms: i64,
) -> Result<usize, String> {
    let keys = store
        .replay_keys_for_user(app, user_id, Some(received_by_ms))
        .await
        .map_err(|e| format!("replay keys: {e}"))?;
    if keys.is_empty() {
        return Ok(0);
    }
    store
        .delete_insight_notes_for_recordings(app, &replays::recording_ids(&keys))
        .await
        .map_err(|e| format!("insight notes: {e}"))?;
    replays::delete_chunks(&keys)
        .await
        .map_err(|e| format!("chunks: {e}"))?;
    store
        .delete_replay_rows_for_user(app, user_id, Some(received_by_ms))
        .await
        .map_err(|e| format!("index rows: {e}"))?;
    Ok(keys.len())
}
