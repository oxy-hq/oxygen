//! The CPU half of the workspace previews' change check: parse each side's
//! compiled definition, build its source connector offline, read what it
//! advertises, and [`classify`](super::classify).
//!
//! No I/O of any kind, so [`prepare_all`] runs on a blocking thread, as
//! `oxy-api-airway`'s `admin::preview_scan` does. Connectors are built with
//! placeholder credentials ([`crate::placeholder::offline_source_connector`],
//! shared with that scan): construction issues no request, and this module
//! only reads `resources()`, `table_name_mappings()` and `column_hints()`.
//!
//! [`check_changes`] drives it for a branch: production's stored schema is
//! this crate's own table, read here; the live Airhouse columns are the
//! host's to read, so it is asked through a callback.
//!
//! Moved from `oxy-api-previews`' `analyze::{evaluate, live}`; the host keeps
//! the queueing, the Airhouse read and the report.

use std::collections::HashMap;
use std::future::Future;

use sea_orm::{DatabaseConnection, DbErr, EntityTrait};
use serde_json::Value;
use uuid::Uuid;

use super::{ColumnHintsByResource, Finding, LiveColumn, PipelineCheck, PipelineInputs, Schema};
use crate::config::{AirwayPipelineSpec, DestinationSpec};
use crate::extension::workspace_pipeline_state;
use crate::placeholder::offline_source_connector;
use crate::{Environment, ResourceInfo, SourceConnector};

/// One pipeline file a branch changed, as its two compiled definitions:
/// `live_def` the promoted revision's (`None`: added), `branch_def` the
/// staging revision's (`None`: removed).
#[derive(Clone, Debug, PartialEq)]
pub struct ChangedDefinitions {
    pub live_def: Option<Value>,
    pub branch_def: Option<Value>,
}

impl ChangedDefinitions {
    /// Both sides exist: an edit, not an addition or a removal.
    pub fn is_modified(&self) -> bool {
        self.live_def.is_some() && self.branch_def.is_some()
    }
}

/// One side of a changed pipeline, read offline.
pub struct Side {
    pub spec: AirwayPipelineSpec,
    resources: Vec<ResourceInfo>,
    mappings: HashMap<String, String>,
    hints: ColumnHintsByResource,
}

pub enum Prepared {
    /// `None` for the side the branch added or removed.
    Ready {
        live: Option<Box<Side>>,
        branch: Option<Box<Side>>,
    },
    /// A definition that will not parse or a connector that will not build:
    /// the change cannot be judged, which is a warning, never a clean bill.
    Unevaluated(String),
}

impl Prepared {
    /// The promoted side's spec, when there is one to compare against.
    pub fn live_spec(&self) -> Option<&AirwayPipelineSpec> {
        match self {
            Prepared::Ready { live, .. } => live.as_ref().map(|s| &s.spec),
            Prepared::Unevaluated(_) => None,
        }
    }
}

/// What the live tables said, for the drift half of the check.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LiveRead {
    Columns(Vec<LiveColumn>),
    /// Not read: nothing to check drift against (no stored schema, not an
    /// edit), or a destination that is not the workspace's managed Airhouse.
    NotRead,
    /// The destination is the workspace's Airhouse and it could not be read.
    Unavailable(String),
}

/// Check every change of a branch in `workspace_id`, in order. An edited
/// pipeline (both sides ready) is compared with production's stored schema;
/// when it has one, `live(database, dataset)` reads the live columns its
/// destination holds, which answers [`LiveRead::NotRead`] for a database the
/// host cannot read. Only a database error fails the check.
pub async fn check_changes<F, Fut>(
    db: &DatabaseConnection,
    workspace_id: Uuid,
    changes: Vec<ChangedDefinitions>,
    mut live: F,
) -> Result<Vec<PipelineCheck>, DbErr>
where
    F: FnMut(String, String) -> Fut,
    Fut: Future<Output = Result<LiveRead, DbErr>>,
{
    let modified: Vec<bool> = changes
        .iter()
        .map(ChangedDefinitions::is_modified)
        .collect();
    let prepared = prepare_all(changes).await;
    let mut checks = Vec::with_capacity(prepared.len());
    for (p, edited) in prepared.iter().zip(modified) {
        let stored = match p.live_spec() {
            Some(spec) if edited => stored_schema(db, workspace_id, &spec.name).await?,
            _ => None,
        };
        let read = match (stored.is_some(), p.live_spec().map(|s| &s.destination)) {
            (true, Some(DestinationSpec::Reference(r))) => {
                live(r.database.clone(), r.dataset_name.clone()).await?
            }
            _ => LiveRead::NotRead,
        };
        checks.push(check(p, stored.as_ref(), &read));
    }
    Ok(checks)
}

/// Production's stored schema for the live pipeline `name`, or `None` when it
/// never loaded (or a reset left a tombstone). A stored schema that will not
/// deserialize is also `None`, with a warning: the check then compares against
/// the live spec alone, which can only under-report a reset, not invent one.
pub async fn stored_schema(
    db: &DatabaseConnection,
    workspace_id: Uuid,
    name: &str,
) -> Result<Option<Schema>, DbErr> {
    let row = workspace_pipeline_state::Entity::find_by_id((workspace_id, name.to_string()))
        .one(db)
        .await?;
    let Some(json) = row.and_then(|r| r.schema_json) else {
        return Ok(None);
    };
    Ok(serde_json::from_value(json)
        .map_err(|e| {
            tracing::warn!(%workspace_id, pipeline = name, error = %e,
                "previews: stored airway schema does not deserialize; checking without it");
        })
        .ok())
}

/// [`prepare`] for every changed pipeline, off the async threads.
pub async fn prepare_all(changed: Vec<ChangedDefinitions>) -> Vec<Prepared> {
    let count = changed.len();
    agentic_core::hub_task::spawn_blocking_with_hub(move || changed.iter().map(prepare).collect())
        .await
        .unwrap_or_else(|e| {
            let reason = format!("the offline connector build panicked: {e}");
            (0..count)
                .map(|_| Prepared::Unevaluated(reason.clone()))
                .collect()
        })
}

/// Read both sides of one change. A removed pipeline's live side is only
/// parsed: `PipelineRemoved` needs its name, not what its source advertises.
pub fn prepare(changed: &ChangedDefinitions) -> Prepared {
    let build_live = changed.is_modified();
    let live = match changed.live_def.as_ref() {
        Some(def) => match side("live", def, build_live) {
            Ok(s) => Some(Box::new(s)),
            Err(reason) => return Prepared::Unevaluated(reason),
        },
        None => None,
    };
    let branch = match changed.branch_def.as_ref() {
        Some(def) => match side("branch", def, true) {
            Ok(s) => Some(Box::new(s)),
            Err(reason) => return Prepared::Unevaluated(reason),
        },
        None => None,
    };
    Prepared::Ready { live, branch }
}

fn side(label: &str, definition: &Value, build: bool) -> Result<Side, String> {
    let spec: AirwayPipelineSpec = serde_json::from_value(definition.clone())
        .map_err(|e| format!("the {label} definition is not an airway pipeline: {e}"))?;
    spec.validate()
        .map_err(|e| format!("the {label} definition is not valid: {e}"))?;
    if !build {
        return Ok(Side {
            spec,
            resources: Vec::new(),
            mappings: HashMap::new(),
            hints: HashMap::new(),
        });
    }
    let connector = offline_connector(&spec)
        .map_err(|e| format!("the {label} source connector could not be built: {e}"))?;
    Ok(Side {
        resources: connector.resources(),
        mappings: connector.table_name_mappings(),
        hints: connector.column_hints(),
        spec,
    })
}

/// The connector a run of `spec` would build, with placeholder credentials,
/// in production. A preview's Airway sample counts a source's resources with
/// it too.
pub fn offline_connector(spec: &AirwayPipelineSpec) -> Result<Box<dyn SourceConnector>, String> {
    offline_source_connector(spec.source.clone(), Environment::Production)
        .map_err(|e| e.to_string())
}

/// Classify one change. Drift is judged only against columns actually read:
/// when the live tables were not read its findings are dropped, and when they
/// could not be read that is said as an `Unevaluated` finding.
pub fn check(prepared: &Prepared, stored: Option<&Schema>, live: &LiveRead) -> PipelineCheck {
    let (live_side, branch_side) = match prepared {
        Prepared::Unevaluated(reason) => return PipelineCheck::unevaluated(reason.clone()),
        Prepared::Ready { live, branch } => (live.as_ref(), branch.as_ref()),
    };
    let no_mappings = HashMap::new();
    let no_hints = HashMap::new();
    let columns: &[LiveColumn] = match live {
        LiveRead::Columns(c) => c,
        _ => &[],
    };
    let check = super::classify(&PipelineInputs {
        live_spec: live_side.map(|s| &s.spec),
        branch_spec: branch_side.map(|s| &s.spec),
        live_resources: live_side.map_or(&[][..], |s| &s.resources),
        branch_resources: branch_side.map_or(&[][..], |s| &s.resources),
        live_mappings: live_side.map_or(&no_mappings, |s| &s.mappings),
        branch_mappings: branch_side.map_or(&no_mappings, |s| &s.mappings),
        live_hints: live_side.map_or(&no_hints, |s| &s.hints),
        branch_hints: branch_side.map_or(&no_hints, |s| &s.hints),
        stored_schema: stored,
        live_columns: columns,
    });
    match live {
        LiveRead::Columns(_) => check,
        LiveRead::NotRead => without_drift(check, None),
        LiveRead::Unavailable(reason) => without_drift(check, Some(reason)),
    }
}

fn without_drift(check: PipelineCheck, unavailable: Option<&str>) -> PipelineCheck {
    let mut findings: Vec<Finding> = check
        .findings
        .into_iter()
        .filter(|f| !matches!(f, Finding::LiveDrift { .. }))
        .collect();
    if let Some(reason) = unavailable {
        findings.push(Finding::Unevaluated {
            reason: format!(
                "the live tables could not be read, so drift was not checked: {reason}"
            ),
        });
    }
    PipelineCheck::from_findings(findings)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema_compat::Verdict;
    use serde_json::json;

    /// An edit that changes only the description, over a stored schema that
    /// lists a table: whether that table is drift depends on what was read.
    fn edited() -> Prepared {
        let def = |description: &str| {
            json!({
                "name": "nces", "description": description,
                "source": { "kind": "rest_api", "config": {
                    "base_url": "https://example.test",
                    "endpoints": [{ "name": "schools", "path": "/s", "write_disposition": "replace" }],
                } },
                "destination": { "database": "airhouse", "dataset_name": "nces" },
            })
        };
        prepare(&ChangedDefinitions {
            live_def: Some(def("old")),
            branch_def: Some(def("new")),
        })
    }

    fn stored() -> Schema {
        serde_json::from_value(json!({
            "name": "nces", "version": 1, "version_hash": "", "engine_version": 1,
            "tables": { "schools": { "name": "schools", "columns": {}, "write_disposition": "replace" } },
        }))
        .unwrap()
    }

    /// Each finding's serialized tag (`live_drift`, `config_only`, …).
    fn kinds(check: &PipelineCheck) -> Vec<String> {
        check
            .findings
            .iter()
            .map(|f| {
                serde_json::to_value(f).unwrap()["finding"]
                    .as_str()
                    .unwrap()
                    .to_string()
            })
            .collect()
    }

    #[test]
    fn drift_is_judged_only_against_columns_actually_read() {
        let p = edited();
        let s = stored();
        let read = check(&p, Some(&s), &LiveRead::Columns(Vec::new()));
        assert_eq!(read.verdict, Verdict::Warning);
        assert!(kinds(&read).contains(&"live_drift".to_string()), "{read:?}");

        let not_read = check(&p, Some(&s), &LiveRead::NotRead);
        assert_eq!(not_read.verdict, Verdict::Additive, "{not_read:?}");
        assert!(!kinds(&not_read).contains(&"live_drift".to_string()));

        let unavailable = check(&p, Some(&s), &LiveRead::Unavailable("down".into()));
        assert_eq!(unavailable.verdict, Verdict::Warning);
        assert_eq!(kinds(&unavailable), vec!["config_only", "unevaluated"]);
    }

    #[test]
    fn a_source_that_will_not_build_is_unevaluated_not_clean() {
        let p = prepare(&ChangedDefinitions {
            live_def: None,
            branch_def: Some(json!({
                "name": "mystery",
                "source": { "kind": "no_such_source", "config": {} },
                "destination": { "database": "airhouse", "dataset_name": "m" },
            })),
        });
        let c = check(&p, None, &LiveRead::NotRead);
        assert_eq!(c.verdict, Verdict::Warning);
        assert_eq!(kinds(&c), vec!["unevaluated"]);
    }
}
