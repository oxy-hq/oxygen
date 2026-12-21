//! [`SessionInsightsStore`] on ClickHouse: the replay index ([`super::replays`]),
//! heatmaps ([`super::replay_heatmap`]), the live view ([`super::replay_live`])
//! and model-written notes ([`super::insight_notes`]). Reads run under the
//! same query timeout as every other read here.

use async_trait::async_trait;
use oxy_shared::errors::OxyError;

use super::{
    ClickHouseObservabilityStorage, insight_notes, replay_heatmap, replay_live, replays,
    with_query_timeout,
};
use crate::session_insights::{AppKey, InsightNoteQuery, SessionInsightsStore};
use crate::types::{
    CustomAppReplayChunkRecord, FormFieldStats, FormQuery, FormSummary, HeatmapData, HeatmapQuery,
    HeatmapScreen, InsightNote, InsightNoteRecord, LiveReplay, ReplayChunkRef, ReplayFacets,
    ReplayQuery, ReplaySummary,
};

#[async_trait]
impl SessionInsightsStore for ClickHouseObservabilityStorage {
    async fn insert_replay_chunks(
        &self,
        chunks: Vec<CustomAppReplayChunkRecord>,
    ) -> Result<(), OxyError> {
        replays::insert::insert(self, chunks).await
    }

    async fn list_replays(&self, query: &ReplayQuery) -> Result<Vec<ReplaySummary>, OxyError> {
        with_query_timeout("list_replays", replays::list::list(self, query)).await
    }

    async fn replay_facets(&self, query: &ReplayQuery) -> Result<ReplayFacets, OxyError> {
        with_query_timeout("replay_facets", replays::facets::facets(self, query)).await
    }

    async fn replay_forms(&self, query: &FormQuery) -> Result<Vec<FormSummary>, OxyError> {
        with_query_timeout("replay_forms", replays::forms::forms(self, query)).await
    }

    async fn replay_form_fields(&self, query: &FormQuery) -> Result<Vec<FormFieldStats>, OxyError> {
        with_query_timeout("replay_form_fields", replays::forms::fields(self, query)).await
    }

    async fn get_replay_chunks(
        &self,
        app: AppKey<'_>,
        recording_id: &str,
        landed_after_ms: Option<i64>,
    ) -> Result<Vec<ReplayChunkRef>, OxyError> {
        let read = replays::chunks(self, app.org_id, app.app_id, recording_id, landed_after_ms);
        with_query_timeout("get_replay_chunks", read).await
    }

    async fn replay_keys_for_user(
        &self,
        app: AppKey<'_>,
        user_id: &str,
        received_by_ms: Option<i64>,
    ) -> Result<Vec<String>, OxyError> {
        let read = replays::keys_for_user(self, app, user_id, received_by_ms);
        with_query_timeout("replay_keys_for_user", read).await
    }

    /// Each table on its own: a failure on one does not skip the other.
    async fn purge_deleted_rows(&self) -> Result<(), OxyError> {
        let chunks = replays::purge_masked(self, replays::TABLE).await;
        let notes = replays::purge_masked(self, insight_notes::TABLE).await;
        chunks.and(notes)
    }

    async fn delete_replay_rows_for_user(
        &self,
        app: AppKey<'_>,
        user_id: &str,
        received_by_ms: Option<i64>,
    ) -> Result<(), OxyError> {
        let delete = replays::delete_for_user(self, app, user_id, received_by_ms);
        with_query_timeout("delete_replay_rows_for_user", delete).await
    }

    async fn heatmap(&self, query: &HeatmapQuery) -> Result<HeatmapData, OxyError> {
        with_query_timeout("heatmap", replay_heatmap::heatmap(self, query)).await
    }

    async fn heatmap_screens(&self, query: &HeatmapQuery) -> Result<Vec<HeatmapScreen>, OxyError> {
        with_query_timeout("heatmap_screens", replay_heatmap::screens(self, query)).await
    }

    async fn live_replays(
        &self,
        app: AppKey<'_>,
        environment: &str,
    ) -> Result<Vec<LiveReplay>, OxyError> {
        let read = replay_live::live(self, app.org_id, app.app_id, environment);
        with_query_timeout("live_replays", read).await
    }

    async fn apps_with_recent_replays(
        &self,
        hours: u32,
    ) -> Result<Vec<(String, String, String)>, OxyError> {
        with_query_timeout(
            "apps_with_recent_replays",
            insight_notes::recent_apps(self, hours),
        )
        .await
    }

    async fn insert_insight_note(&self, note: InsightNoteRecord) -> Result<(), OxyError> {
        insight_notes::insert(self, note).await
    }

    async fn get_insight_notes(
        &self,
        query: &InsightNoteQuery<'_>,
    ) -> Result<Vec<InsightNote>, OxyError> {
        with_query_timeout("get_insight_notes", insight_notes::notes(self, query)).await
    }

    async fn delete_insight_notes_for_recordings(
        &self,
        app: AppKey<'_>,
        recording_ids: &[String],
    ) -> Result<(), OxyError> {
        let delete =
            insight_notes::delete_for_recordings(self, app.org_id, app.app_id, recording_ids);
        with_query_timeout("delete_insight_notes_for_recordings", delete).await
    }
}
