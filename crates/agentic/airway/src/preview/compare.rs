//! A finished sample against production: the sample's stored schema compared
//! with the live pipeline's (`schema_compat::compare_schemas`, the empirical
//! half of the change check), and the tables it made. Moved from
//! `oxy-api-previews`' `sample::record`, which records them (domain backlog
//! PV-C).

use sea_orm::DatabaseConnection;
use uuid::Uuid;

use super::plan::stored_schema;
use super::scoped_pipeline_name;
use crate::WriteDisposition;
use crate::schema_compat::{Finding, PipelineCheck, Verdict, compare_schemas};

/// One table a sample's stored schema holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SampleTable {
    pub name: String,
    /// Loaded as `replacing`, so it has a `<dataset>_raw` buffer too.
    pub replacing: bool,
}

/// What a finished sample left, against production.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SampleComparison {
    /// `preview:<key>:<name>`, which the sample's rows are keyed by.
    pub preview_pipeline: String,
    /// The sample's stored schema's tables, by name; `None` when it has none.
    pub tables: Option<Vec<SampleTable>>,
    /// Production had a stored schema to compare with, and so did the sample.
    pub compared_with_live: bool,
    /// The worst finding's verdict; `None` when nothing was compared.
    pub verdict: Option<Verdict>,
    pub findings: Vec<Finding>,
}

/// Compare the sample of `pipeline` in preview `preview_key` with production.
pub async fn compare_sample(
    db: &DatabaseConnection,
    workspace_id: Uuid,
    preview_key: &str,
    pipeline: &str,
) -> Result<SampleComparison, String> {
    let preview_pipeline = scoped_pipeline_name(preview_key, pipeline);
    let sample = stored_schema(db, workspace_id, &preview_pipeline).await?;
    let live = stored_schema(db, workspace_id, pipeline).await?;
    let findings = match (&live, &sample) {
        (Some(live), Some(sample)) => compare_schemas(live, sample),
        _ => Vec::new(),
    };
    let compared = live.is_some() && sample.is_some();
    let tables = sample.map(|s| {
        let mut tables: Vec<SampleTable> = s
            .tables
            .iter()
            .map(|(name, table)| SampleTable {
                name: name.clone(),
                replacing: table.write_disposition == WriteDisposition::Replacing,
            })
            .collect();
        tables.sort_by(|a, b| a.name.cmp(&b.name));
        tables
    });
    Ok(SampleComparison {
        preview_pipeline,
        tables,
        compared_with_live: compared,
        verdict: compared.then(|| PipelineCheck::from_findings(findings.clone()).verdict),
        findings,
    })
}
