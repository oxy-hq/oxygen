//! Session insights for custom apps, as a store: the replay index, heatmaps,
//! the live view and model-written notes.
//!
//! Its own trait rather than more methods on [`crate::ObservabilityStore`]: a
//! backend either keeps all of it or none of it, and a caller asks once
//! (`store.session_insights()`), so a backend with nowhere to keep recordings
//! answers `None` instead of eleven empty defaults.

use async_trait::async_trait;
use oxy_shared::errors::OxyError;

use crate::types::{
    CustomAppReplayChunkRecord, FormFieldStats, FormQuery, FormSummary, HeatmapData, HeatmapQuery,
    HeatmapScreen, InsightNote, InsightNoteRecord, LiveReplay, ReplayChunkRef, ReplayFacets,
    ReplayQuery, ReplaySummary,
};

/// One app, as the store keys it.
#[derive(Debug, Clone, Copy)]
pub struct AppKey<'a> {
    pub org_id: &'a str,
    pub app_id: &'a str,
}

/// What one read of model-written notes asks for.
#[derive(Debug, Clone, Copy)]
pub struct InsightNoteQuery<'a> {
    pub app: AppKey<'a>,
    /// Empty means production.
    pub environment: &'a str,
    /// `session`, `digest` or `ask`.
    pub kind: &'a str,
    /// The recording id, window or question id. Empty means the latest of the kind.
    pub key: &'a str,
    pub limit: u32,
}

#[async_trait]
pub trait SessionInsightsStore: Send + Sync {
    /// Insert the index rows of stored recording chunks.
    async fn insert_replay_chunks(
        &self,
        chunks: Vec<CustomAppReplayChunkRecord>,
    ) -> Result<(), OxyError>;

    /// Recordings over a window, newest first, each summed over its chunks.
    async fn list_replays(&self, query: &ReplayQuery) -> Result<Vec<ReplaySummary>, OxyError>;

    /// What a session list over `query`'s window can be narrowed to: people,
    /// screens, viewport bands, builds and tags. Only the window is read.
    async fn replay_facets(&self, query: &ReplayQuery) -> Result<ReplayFacets, OxyError>;

    /// The forms people used over a window, busiest first. `path`/`form` unused.
    async fn replay_forms(&self, query: &FormQuery) -> Result<Vec<FormSummary>, OxyError>;

    /// How each field of one form (`query.path`, `query.form`) was used.
    async fn replay_form_fields(&self, query: &FormQuery) -> Result<Vec<FormFieldStats>, OxyError>;

    /// Every chunk of one recording, in order, one per sequence number. With
    /// `landed_after_ms`, only chunks indexed from then on (Unix ms): a live
    /// read's recording began within the last hours, and the bound lets the
    /// store skip the app's older index.
    async fn get_replay_chunks(
        &self,
        app: AppKey<'_>,
        recording_id: &str,
        landed_after_ms: Option<i64>,
    ) -> Result<Vec<ReplayChunkRef>, OxyError>;

    /// The object keys of every chunk one viewer produced in one app, for a
    /// privacy delete. Read before [`Self::delete_replay_rows_for_user`].
    /// `received_by_ms`: only the chunks the server took in at or before then
    /// (a delete's follow-up pass); `None` for all of them.
    async fn replay_keys_for_user(
        &self,
        app: AppKey<'_>,
        user_id: &str,
        received_by_ms: Option<i64>,
    ) -> Result<Vec<String>, OxyError>;

    /// Queue the removal from disk of the rows privacy deletes have masked (index
    /// rows and notes), without waiting for it. For a periodic job, not per delete.
    async fn purge_deleted_rows(&self) -> Result<(), OxyError>;

    /// Drop the index rows of every chunk one viewer produced in one app, or,
    /// with `received_by_ms`, of those taken in at or before then.
    async fn delete_replay_rows_for_user(
        &self,
        app: AppKey<'_>,
        user_id: &str,
        received_by_ms: Option<i64>,
    ) -> Result<(), OxyError>;

    /// One screen's click grid, busiest elements, scroll reach and a sample
    /// recording.
    async fn heatmap(&self, query: &HeatmapQuery) -> Result<HeatmapData, OxyError>;

    /// The screens people clicked on, busiest first. `query.path` is unused.
    async fn heatmap_screens(&self, query: &HeatmapQuery) -> Result<Vec<HeatmapScreen>, OxyError>;

    /// Recordings whose last chunk arrived in the last minute.
    async fn live_replays(
        &self,
        app: AppKey<'_>,
        environment: &str,
    ) -> Result<Vec<LiveReplay>, OxyError>;

    /// Every `(org_id, app_id, environment)` that recorded in the last `hours`.
    async fn apps_with_recent_replays(
        &self,
        hours: u32,
    ) -> Result<Vec<(String, String, String)>, OxyError>;

    /// Store one model-written insight.
    async fn insert_insight_note(&self, note: InsightNoteRecord) -> Result<(), OxyError>;

    /// Stored insights of one kind, newest first.
    async fn get_insight_notes(
        &self,
        query: &InsightNoteQuery<'_>,
    ) -> Result<Vec<InsightNote>, OxyError>;

    /// Drop every note about `recording_ids`: their session notes, and the
    /// digests and answers that cite them. Part of a viewer's privacy delete.
    async fn delete_insight_notes_for_recordings(
        &self,
        app: AppKey<'_>,
        recording_ids: &[String],
    ) -> Result<(), OxyError>;
}
