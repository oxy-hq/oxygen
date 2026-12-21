//! What one insights run talks to, faked: ClickHouse as far as the run reads
//! and writes it ([`FakeStore`]), the model ([`FakeModel`]), and a recording's
//! chunks on the filesystem backend ([`Recording`]), so the run reads them
//! through the same `events_for_keys` it uses in production.

use std::cmp::Reverse;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Mutex, OnceLock};

use async_trait::async_trait;
use oxy_custom_apps::storage::replays;
use oxy_observability::*;
use oxy_shared::errors::OxyError;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::insights_ai::run::InsightModel;

/// The session index and the notes table: the app's sessions, each
/// recording's chunks, and the notes stored. A delete drops a recording's
/// rows, as a privacy delete does.
#[derive(Debug, Default)]
pub struct FakeStore {
    pub sessions: Mutex<Vec<ReplaySummary>>,
    pub chunks: Mutex<HashMap<String, Vec<ReplayChunkRef>>>,
    pub notes: Mutex<Vec<InsightNoteRecord>>,
    /// How far the index's clock is ahead of the real one: the time the model
    /// took to write, when a test says it took any.
    pub later_ms: AtomicI64,
    /// The index stopped answering reads.
    pub unreadable: AtomicBool,
}

impl FakeStore {
    /// `ms` pass while the model writes.
    pub fn pass(&self, ms: i64) {
        self.later_ms.store(ms, Ordering::SeqCst);
    }

    /// The index stops answering reads (ClickHouse went away mid-run).
    pub fn stop_answering(&self) {
        self.unreadable.store(true, Ordering::SeqCst);
    }

    fn readable(&self) -> Result<(), OxyError> {
        if self.unreadable.load(Ordering::SeqCst) {
            return Err(OxyError::RuntimeError("the index did not answer".into()));
        }
        Ok(())
    }

    /// A privacy delete of one recording: its index rows go.
    pub fn delete(&self, recording_id: &str) {
        self.sessions
            .lock()
            .unwrap()
            .retain(|s| s.recording_id != recording_id);
        self.chunks.lock().unwrap().remove(recording_id);
    }

    /// One more chunk indexed for a recording: a live one grew.
    pub fn grow(&self, recording_id: &str, key: &str) {
        let mut chunks = self.chunks.lock().unwrap();
        let rows = chunks.entry(recording_id.to_string()).or_default();
        rows.push(ReplayChunkRef {
            seq: rows.len() as u32,
            object_key: key.to_string(),
            landed_ms: 0,
        });
    }

    /// The notes stored, oldest first.
    pub fn notes(&self) -> Vec<InsightNoteRecord> {
        self.notes.lock().unwrap().clone()
    }
}

/// The model: answers `answer`, keeps what it was asked, and runs `meanwhile`
/// while it writes (a privacy delete, a recording growing).
pub struct FakeModel {
    pub answer: String,
    pub asked: Mutex<Vec<String>>,
    pub meanwhile: Option<Box<dyn Fn() + Send + Sync>>,
}

impl FakeModel {
    pub fn answering(answer: Value) -> Self {
        Self {
            answer: answer.to_string(),
            asked: Mutex::new(Vec::new()),
            meanwhile: None,
        }
    }

    pub fn meanwhile(self, f: impl Fn() + Send + Sync + 'static) -> Self {
        Self {
            meanwhile: Some(Box::new(f)),
            ..self
        }
    }

    /// The material of every call, in order.
    pub fn asked(&self) -> Vec<String> {
        self.asked.lock().unwrap().clone()
    }
}

#[async_trait]
impl InsightModel for FakeModel {
    fn name(&self) -> &str {
        "fake-model"
    }

    async fn ask(&self, _system: &str, text: &str) -> Result<String, &'static str> {
        self.asked.lock().unwrap().push(text.to_string());
        if let Some(meanwhile) = &self.meanwhile {
            meanwhile();
        }
        Ok(self.answer.clone())
    }
}

/// Where these tests write chunks: one directory per process, the filesystem
/// backend forced. Set once, before any chunk is written or read, and never
/// changed, so tests sharing a process see one value.
fn state_dir() -> &'static Path {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        let dir = std::env::temp_dir().join(format!("oxy-insights-run-{}", std::process::id()));
        // SAFETY: nextest (the project's runner) gives each test its own
        // process, and this runs once in it, before the run reads storage.
        unsafe {
            std::env::remove_var("OXY_CUSTOMER_APPS_STORAGE_S3_BUCKET");
            std::env::set_var("OXY_STATE_DIR", &dir);
        }
        dir
    })
}

/// A recording whose chunks are stored where the run reads them, indexed in a
/// [`FakeStore`]. Its files go when it is dropped.
pub struct Recording {
    pub id: String,
    pub keys: Vec<String>,
}

impl Recording {
    /// Store one chunk per entry of `chunks` (each a chunk's events) and index
    /// them in `store`.
    pub async fn stored(store: &FakeStore, app_id: Uuid, chunks: &[Vec<Value>]) -> Self {
        state_dir();
        let rid = Uuid::new_v4();
        let day = chrono::Utc::now().date_naive();
        let mut keys = Vec::new();
        for (seq, events) in chunks.iter().enumerate() {
            let key = replays::chunk_key(day, app_id, "production", rid, seq as u32);
            let chunk = json!({ "v": 1, "rid": rid, "seq": seq, "events": events });
            replays::put_chunk(&key, gzip(&chunk))
                .await
                .expect("a chunk is stored");
            store.grow(&rid.to_string(), &key);
            keys.push(key);
        }
        Self {
            id: rid.to_string(),
            keys,
        }
    }
}

impl Drop for Recording {
    /// Its directory, then each parent left empty, up to the process's own.
    fn drop(&mut self) {
        let Some(dir) = self.keys.first().and_then(|k| Path::new(k).parent()) else {
            return;
        };
        let _ = std::fs::remove_dir_all(state_dir().join(dir));
        for parent in dir.ancestors().skip(1) {
            let _ = std::fs::remove_dir(state_dir().join(parent));
        }
    }
}

fn gzip(chunk: &Value) -> Vec<u8> {
    use std::io::Write;
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    encoder
        .write_all(chunk.to_string().as_bytes())
        .expect("gzip");
    encoder.finish().expect("gzip")
}

/// When a session was last active (Unix ms), which is what the list's window
/// and order go by.
fn last_active(s: &ReplaySummary) -> i64 {
    chrono::DateTime::parse_from_rfc3339(&s.ended_at)
        .expect("a fake session has an ended_at")
        .timestamp_millis()
}

#[async_trait]
impl SessionInsightsStore for FakeStore {
    /// As the ClickHouse list reads: the sessions last active within the last
    /// `hours` of the index's clock, most recently active first, `limit` of them.
    async fn list_replays(&self, query: &ReplayQuery) -> Result<Vec<ReplaySummary>, OxyError> {
        self.readable()?;
        let now = chrono::Utc::now().timestamp_millis() + self.later_ms.load(Ordering::SeqCst);
        let edge = now - i64::from(query.hours.max(1)) * 3_600_000;
        let sessions = self.sessions.lock().unwrap();
        let mut window: Vec<ReplaySummary> = sessions
            .iter()
            .filter(|s| last_active(s) >= edge)
            .cloned()
            .collect();
        window.sort_by_key(|s| Reverse(last_active(s)));
        window.truncate(query.limit as usize);
        Ok(window)
    }
    async fn get_replay_chunks(
        &self,
        _: AppKey<'_>,
        recording_id: &str,
        _: Option<i64>,
    ) -> Result<Vec<ReplayChunkRef>, OxyError> {
        self.readable()?;
        let chunks = self.chunks.lock().unwrap();
        Ok(chunks.get(recording_id).cloned().unwrap_or_default())
    }
    async fn insert_insight_note(&self, note: InsightNoteRecord) -> Result<(), OxyError> {
        self.notes.lock().unwrap().push(note);
        Ok(())
    }

    // Not read by a run.
    async fn insert_replay_chunks(
        &self,
        _: Vec<CustomAppReplayChunkRecord>,
    ) -> Result<(), OxyError> {
        unimplemented!()
    }
    async fn replay_facets(&self, _: &ReplayQuery) -> Result<ReplayFacets, OxyError> {
        unimplemented!()
    }
    async fn replay_forms(&self, _: &FormQuery) -> Result<Vec<FormSummary>, OxyError> {
        unimplemented!()
    }
    async fn replay_form_fields(&self, _: &FormQuery) -> Result<Vec<FormFieldStats>, OxyError> {
        unimplemented!()
    }
    async fn replay_keys_for_user(
        &self,
        _: AppKey<'_>,
        _: &str,
        _: Option<i64>,
    ) -> Result<Vec<String>, OxyError> {
        unimplemented!()
    }
    async fn purge_deleted_rows(&self) -> Result<(), OxyError> {
        unimplemented!()
    }
    async fn delete_replay_rows_for_user(
        &self,
        _: AppKey<'_>,
        _: &str,
        _: Option<i64>,
    ) -> Result<(), OxyError> {
        unimplemented!()
    }
    async fn heatmap(&self, _: &HeatmapQuery) -> Result<HeatmapData, OxyError> {
        unimplemented!()
    }
    async fn heatmap_screens(&self, _: &HeatmapQuery) -> Result<Vec<HeatmapScreen>, OxyError> {
        unimplemented!()
    }
    async fn live_replays(&self, _: AppKey<'_>, _: &str) -> Result<Vec<LiveReplay>, OxyError> {
        unimplemented!()
    }
    async fn apps_with_recent_replays(
        &self,
        _: u32,
    ) -> Result<Vec<(String, String, String)>, OxyError> {
        unimplemented!()
    }
    async fn get_insight_notes(
        &self,
        _: &InsightNoteQuery<'_>,
    ) -> Result<Vec<InsightNote>, OxyError> {
        unimplemented!()
    }
    async fn delete_insight_notes_for_recordings(
        &self,
        _: AppKey<'_>,
        _: &[String],
    ) -> Result<(), OxyError> {
        unimplemented!()
    }
}

/// The store a run is handed: its session insights are the fake above; browser
/// errors are the trait's default (none). Nothing else is read.
#[async_trait]
impl ObservabilityStore for FakeStore {
    fn session_insights(&self) -> Option<&dyn SessionInsightsStore> {
        Some(self)
    }

    async fn list_traces(
        &self,
        _: &WorkspaceScope,
        _: i64,
        _: i64,
        _: Option<&str>,
        _: Option<&str>,
        _: Option<&str>,
    ) -> Result<(Vec<TraceRow>, i64), OxyError> {
        // bca: suppress(nargs) -- the ObservabilityStore trait fixes this signature
        unimplemented!()
    }
    async fn get_trace_detail(
        &self,
        _: &WorkspaceScope,
        _: &str,
    ) -> Result<Vec<TraceDetailRow>, OxyError> {
        unimplemented!()
    }
    async fn store_metric_usages(&self, _: Vec<MetricUsageRecord>) -> Result<(), OxyError> {
        unimplemented!()
    }
    async fn get_metrics_analytics(
        &self,
        _: &WorkspaceScope,
        _: u32,
    ) -> Result<MetricAnalyticsData, OxyError> {
        unimplemented!()
    }
    async fn get_metrics_list(
        &self,
        _: &WorkspaceScope,
        _: u32,
        _: usize,
        _: usize,
    ) -> Result<MetricsListData, OxyError> {
        unimplemented!()
    }
    async fn get_metric_detail(
        &self,
        _: &WorkspaceScope,
        _: &str,
        _: u32,
    ) -> Result<MetricDetailData, OxyError> {
        unimplemented!()
    }
    async fn get_execution_summary(
        &self,
        _: &WorkspaceScope,
        _: u32,
    ) -> Result<ExecutionSummaryData, OxyError> {
        unimplemented!()
    }
    async fn get_execution_time_series(
        &self,
        _: &WorkspaceScope,
        _: u32,
    ) -> Result<Vec<ExecutionTimeBucketData>, OxyError> {
        unimplemented!()
    }
    async fn get_execution_agent_stats(
        &self,
        _: &WorkspaceScope,
        _: u32,
        _: usize,
    ) -> Result<Vec<AgentExecutionStatsData>, OxyError> {
        unimplemented!()
    }
    #[allow(clippy::too_many_arguments)]
    async fn get_execution_list(
        &self,
        _: &WorkspaceScope,
        _: u32,
        _: usize,
        _: usize,
        _: Option<&str>,
        _: Option<bool>,
        _: Option<&str>,
        _: Option<&str>,
    ) -> Result<ExecutionListData, OxyError> {
        // bca: suppress(nargs) -- the ObservabilityStore trait fixes this signature
        unimplemented!()
    }
    async fn insert_spans(&self, _: Vec<SpanRecord>) -> Result<(), OxyError> {
        unimplemented!()
    }
    async fn shutdown(&self) {}
}
