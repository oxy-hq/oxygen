//! The rest of a viewer's privacy delete (`read::delete_user_replays`): what
//! was written about their recordings, and what arrived while the delete ran.
//!
//! The order is the point. The notes go **first**, while the index rows still
//! name the recordings: a failure there leaves everything in place, so asking
//! again finds the same recordings and finishes the job. Done after the rows,
//! a failure would strand the notes, with nothing left to find them by. The
//! late chunks go **last**, once the rows are gone. A chunk whose index row was
//! still on its way is caught by the follow-up pass ([`forget_received_by`]).
//!
//! The answer ([`answer_of`]) says how far the first pass got: `200` done;
//! `202` with `pending` and a `note` when the index is still clearing but the
//! follow-up that finishes it is queued; `502` "delete again" when either was
//! left undone with nothing queued to finish it.

use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use entity::apps;
use oxy_custom_apps::authenticate::AuthOutcome;
use oxy_observability::{AppKey, SessionInsightsStore};

use crate::insights_http::error_response;
use oxy_custom_apps::storage::replays;

/// The first pass of a viewer's privacy delete, up to the answer: the keys of
/// their chunks, the notes about them, the bytes, then [`finish_first_pass`].
/// An `Err` is the answer for a step that failed before anything was deleted
/// (or before the bytes were: the notes go first, see the module doc).
pub(crate) async fn forget_user(
    store: &dyn SessionInsightsStore,
    outcome: &AuthOutcome,
    user_id: &str,
) -> Result<FirstPass, Response> {
    let (org_id, app_id) = (outcome.app.org_id.to_string(), outcome.app.id.to_string());
    let app = AppKey {
        org_id: &org_id,
        app_id: &app_id,
    };
    let keys = store
        .replay_keys_for_user(app, user_id, None)
        .await
        .map_err(|e| {
            tracing::warn!("replay keys failed for app {app_id}: {e}");
            error_response(StatusCode::BAD_GATEWAY, "replay query failed")
        })?;
    forget_notes(store, app, &keys).await?;
    if let Err(e) = replays::delete_chunks(&keys).await {
        tracing::warn!("replay delete failed for app {app_id}: {e}");
        return Err(error_response(
            StatusCode::BAD_GATEWAY,
            "recordings could not be deleted",
        ));
    }
    let pass = finish_first_pass(store, &outcome.app, user_id, &keys).await;
    tracing::info!(
        %app_id,
        by = %outcome.user_id,
        chunks = keys.len(),
        index_cleared = pass.index_cleared,
        follow_up_queued = pass.follow_up_queued,
        "session recordings of one viewer deleted"
    );
    Ok(pass)
}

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

/// How a first pass ended once the recordings' bytes were gone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FirstPass {
    /// Chunks whose bytes were deleted.
    pub chunks: usize,
    /// The index rows were deleted here (the delete finished in time).
    pub index_cleared: bool,
    /// The follow-up rounds are queued (`super::forget_task`).
    pub follow_up_queued: bool,
}

/// The answer to a first pass. Done: `200`. The index still clearing but the
/// follow-up queued, which finishes it: `202` with `pending` and a `note` to
/// show, since the recordings are gone and nothing is left for the admin to
/// do. Either the index or the follow-up left undone with nothing queued to
/// finish it: `502`, each saying to delete again.
pub(crate) fn answer_of(pass: FirstPass) -> Response {
    let deleted = pass.chunks;
    match (pass.index_cleared, pass.follow_up_queued) {
        (true, true) => Json(serde_json::json!({ "deletedChunks": deleted })).into_response(),
        (false, true) => (
            StatusCode::ACCEPTED,
            Json(serde_json::json!({
                "deletedChunks": deleted,
                "pending": true,
                "note": "Recordings deleted. Their index is still being cleared, and that \
                         finishes in the background within ten minutes.",
            })),
        )
            .into_response(),
        (false, false) => error_response(
            StatusCode::BAD_GATEWAY,
            "recordings deleted, index not cleared; delete again",
        ),
        (true, false) => error_response(
            StatusCode::BAD_GATEWAY,
            "recordings deleted, but the pass that catches chunks still arriving could not be \
             queued; delete again",
        ),
    }
}

/// The first pass's last steps, after the notes and the bytes: the index rows,
/// the late chunks, then the follow-up rounds. A row delete that fails or runs
/// past the serving timeout may still finish in ClickHouse, and a retry would
/// then find no keys to clear late chunks by. So the late chunks and the rounds
/// go regardless, and the rounds, which take every row taken in by now (and
/// the notes about every recording `keys` named), finish the job.
pub(crate) async fn finish_first_pass(
    store: &dyn SessionInsightsStore,
    app: &apps::Model,
    user_id: &str,
    keys: &[String],
) -> FirstPass {
    let (org_id, app_id) = (app.org_id.to_string(), app.id.to_string());
    let key = AppKey {
        org_id: &org_id,
        app_id: &app_id,
    };
    let rows = store.delete_replay_rows_for_user(key, user_id, None).await;
    delete_late_chunks(&app_id, keys).await;
    let recording_ids = replays::recording_ids(keys);
    let queued = super::forget_task::queue_follow_up(app, user_id, recording_ids).await;
    if let Err(e) = &rows {
        tracing::warn!(%app_id, "replay index delete did not finish here: {e}");
    }
    FirstPass {
        chunks: keys.len(),
        index_cleared: rows.is_ok(),
        follow_up_queued: queued,
    }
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

/// Drop the notes about `recording_ids`, the recordings a first pass deleted.
/// Each follow-up round does it again, whatever else it finds: a model run
/// that read one of them before the delete may store its note after the first
/// pass cleared the notes.
pub(crate) async fn forget_notes_of(
    store: &dyn SessionInsightsStore,
    app: AppKey<'_>,
    recording_ids: &[String],
) -> Result<(), String> {
    if recording_ids.is_empty() {
        return Ok(());
    }
    store
        .delete_insight_notes_for_recordings(app, recording_ids)
        .await
        .map_err(|e| format!("insight notes: {e}"))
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

#[cfg(test)]
mod tests {
    use super::*;

    async fn answered(pass: FirstPass) -> (StatusCode, serde_json::Value) {
        let response = answer_of(pass);
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        (status, serde_json::from_slice(&bytes).unwrap())
    }

    fn pass(index_cleared: bool, follow_up_queued: bool) -> FirstPass {
        FirstPass {
            chunks: 12,
            index_cleared,
            follow_up_queued,
        }
    }

    /// The index delete ran past the serving timeout but the follow-up that
    /// finishes it is queued: the recordings are gone and nothing is left for
    /// the admin to do, so it is not a failure. Production answered 502
    /// "delete again" here.
    #[tokio::test]
    async fn an_index_still_clearing_with_its_follow_up_queued_is_accepted() {
        let (status, body) = answered(pass(false, true)).await;
        assert_eq!(status, StatusCode::ACCEPTED);
        assert_eq!(body["deletedChunks"], 12);
        assert_eq!(body["pending"], true);
        assert!(body["note"].as_str().unwrap().contains("background"));
    }

    #[tokio::test]
    async fn a_whole_first_pass_is_done_and_anything_left_with_nothing_queued_is_not() {
        let (status, body) = answered(pass(true, true)).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body, serde_json::json!({ "deletedChunks": 12 }));
        for (index, queued) in [(false, false), (true, false)] {
            let (status, body) = answered(pass(index, queued)).await;
            assert_eq!(status, StatusCode::BAD_GATEWAY, "{index} {queued}");
            assert!(
                body["error"].as_str().unwrap().contains("delete again"),
                "{body}"
            );
        }
    }
}
