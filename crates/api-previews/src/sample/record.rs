//! What a sample leaves behind, recorded for the preview: its tables in the
//! shadow map (`workspace_preview_tables`, `state = 'sample'`) — which is what
//! the TTL drop may drop and what later preview runs read instead of live — and
//! its stored schema compared with production's (`AirwayRuns::
//! compare_sample`, the empirical half of the change check).
//!
//! Tables are recorded twice: as the load is about to start (the
//! `destination_load_started` event names them, so a sample that dies mid-load
//! still leaves its tables to the drop), and from the stored schema once the
//! sample has one — which also names each `replacing` table's `_raw` buffer.
//! A table recorded but never made is simply absent when the drop lists the
//! schema; one made but never recorded keeps its schema from being dropped
//! (left, and warned about), never dropped by mistake.

use agentic_runtime::airway::change_check::Verdict;
use agentic_runtime::drivers::AirwayRuns;
use airhouse::preview_sql::ShadowState;
use sea_orm::DatabaseConnection;
use serde::Serialize;
use uuid::Uuid;

use crate::analyze::FindingView;
use airhouse::preview_sql::registry as shadow;

/// A finished sample, as its run outcome reports it. Names and findings only.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SampleReport {
    /// The pipeline's own name.
    pub pipeline: String,
    /// `preview:<key>:<name>`, which the sample's rows are keyed by.
    pub preview_pipeline: String,
    /// The tables the sample's stored schema holds.
    pub tables: Vec<String>,
    /// Production had a stored schema to compare with.
    pub compared_with_live: bool,
    /// The worst finding's verdict; `None` when nothing was compared.
    pub verdict: Option<Verdict>,
    pub findings: Vec<FindingView>,
}

/// Where the sample is, for recording.
pub struct Recorded<'a> {
    pub workspace_id: Uuid,
    pub preview_key: &'a str,
    pub run_id: &'a str,
    pub pipeline: &'a str,
    /// The live dataset its tables stand in for; `None` records nothing.
    pub dataset: Option<&'a str>,
}

/// Record `tables` under the sample's dataset as it is about to load them.
pub async fn record_tables(
    db: &DatabaseConnection,
    at: &Recorded<'_>,
    tables: &[String],
) -> Result<(), String> {
    let Some(dataset) = at.dataset else {
        return Ok(());
    };
    let entries: Vec<_> = tables
        .iter()
        .map(|t| ((dataset.to_string(), t.clone()), ShadowState::Sample))
        .collect();
    shadow::upsert_shadow(db, at.workspace_id, at.preview_key, at.run_id, &entries)
        .await
        .map_err(|e| format!("recording the sample's tables: {e}"))
}

/// Compare the sample's stored schema with production's, through `airway`,
/// and record its tables (module doc).
pub async fn record_sample(
    db: &DatabaseConnection,
    airway: &dyn AirwayRuns,
    at: &Recorded<'_>,
) -> Result<SampleReport, String> {
    let compared = airway
        .compare_sample(at.workspace_id, at.preview_key, at.pipeline)
        .await?;
    let tables: Vec<String> = compared
        .tables
        .iter()
        .flatten()
        .map(|t| t.name.clone())
        .collect();
    if let (Some(dataset), Some(sampled)) = (at.dataset, &compared.tables) {
        let raw = format!("{dataset}_raw");
        let mut entries = Vec::new();
        for table in sampled {
            entries.push((
                (dataset.to_string(), table.name.clone()),
                ShadowState::Sample,
            ));
            if table.replacing {
                entries.push(((raw.clone(), table.name.clone()), ShadowState::Sample));
            }
        }
        entries.sort_by(|a, b| a.0.cmp(&b.0));
        shadow::upsert_shadow(db, at.workspace_id, at.preview_key, at.run_id, &entries)
            .await
            .map_err(|e| format!("recording the sample's tables: {e}"))?;
    }
    Ok(SampleReport {
        pipeline: at.pipeline.to_string(),
        preview_pipeline: compared.preview_pipeline,
        tables,
        compared_with_live: compared.compared_with_live,
        verdict: compared.verdict,
        findings: compared.findings.iter().map(FindingView::from).collect(),
    })
}
