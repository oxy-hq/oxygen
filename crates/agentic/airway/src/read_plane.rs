//! A pipeline run's half of the read plane's correctness rule 14: the lake
//! tables a run loaded reach every process's result cache when the run ends,
//! not one lake sweep later (`internal-docs/custom-app-function-read-plane.md`,
//! "Fan-out").
//!
//! Through the kernel's `LakeWriteObserver` (`agentic_core::run_observers`),
//! which the composition hands every worker it builds ([`crate::AirwayWorker`]
//! takes it as a required argument, from the run's `RunObservers`); this crate
//! never names the fan-out that implements it.
//!
//! Only `airhouse` destinations: they write the workspace's lake. A `postgres`
//! destination writes a warehouse, whose results the read plane keeps no
//! longer than a function's `maxAgeSeconds` (rule 10); `memory` writes nothing.

use agentic_core::run_observers::{LakeWrite, LakeWriteObserver, LakeWritten};
use airway::destination::LoadInfo;
use serde_json::Value;
use uuid::Uuid;

use crate::config::{AirwayPipelineSpec, DestinationConfig};
use crate::error::AirwayError;

/// The writer a lake write names.
pub const WRITER: &str = "airway";

/// Where a run loads in the lake: an `airhouse` destination's root schema,
/// and the separator that splits a table name into another schema.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LakeTarget {
    dataset: String,
    separator: Option<String>,
}

impl LakeTarget {
    /// The lake target of `spec`'s destination; `None` for one that is not
    /// `airhouse`, or not resolved.
    pub fn of_spec(spec: &AirwayPipelineSpec) -> Option<Self> {
        Self::of(spec.destination.as_inline().ok()?)
    }

    pub fn of(config: &DestinationConfig) -> Option<Self> {
        if config.kind != "airhouse" {
            return None;
        }
        let dataset = config.config.get("dataset_name")?.as_str()?.to_string();
        let separator = config
            .config
            .get("schema_separator")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        Some(Self { dataset, separator })
    }

    /// A loaded table name as `(schema, table)`, as the airhouse destination
    /// splits it: at the first separator when both sides are non-empty, else
    /// the name whole under the root schema.
    fn split<'a>(&'a self, name: &'a str) -> (&'a str, &'a str) {
        if let Some((schema, table)) = self
            .separator
            .as_deref()
            .and_then(|sep| name.split_once(sep))
            .filter(|(schema, table)| !schema.is_empty() && !table.is_empty())
        {
            return (schema, table);
        }
        (&self.dataset, name)
    }
}

/// What a run wrote to the lake. A finished run: every table it loaded or
/// folded, each once (`None` when it loaded none). A failed one may have
/// committed some batches, and which is not known: its root schema, and with
/// a separator, which can put a table in any schema, anywhere.
pub fn written(target: &LakeTarget, loaded: Option<&LoadInfo>) -> Option<LakeWritten> {
    let Some(info) = loaded else {
        return Some(match target.separator {
            Some(_) => LakeWritten::Anywhere,
            None => LakeWritten::Schema(target.dataset.clone()),
        });
    };
    let names = info
        .tables_loaded
        .iter()
        .chain(info.folds.iter().map(|f| &f.table));
    let mut tables: Vec<(String, String)> = names
        .map(|name| {
            let (schema, table) = target.split(name);
            (schema.to_string(), table.to_string())
        })
        .collect();
    tables.sort();
    tables.dedup();
    (!tables.is_empty()).then_some(LakeWritten::Tables(tables))
}

/// Tell `lake_writes` what a run wrote, once it has ended: after a load's
/// commit, never before. Nothing for a run with no lake target, in no
/// workspace (`Uuid::nil()`), or that wrote nothing.
pub async fn announce(
    lake_writes: &dyn LakeWriteObserver,
    workspace_id: Uuid,
    target: Option<LakeTarget>,
    result: &Result<LoadInfo, AirwayError>,
) {
    let Some(target) = target else {
        return;
    };
    if workspace_id.is_nil() {
        return;
    }
    let Some(written) = written(&target, result.as_ref().ok()) else {
        return;
    };
    lake_writes
        .lake_written(LakeWrite {
            workspace_id,
            writer: WRITER,
            written,
        })
        .await;
}

#[cfg(test)]
mod tests {
    use airway::destination::{FoldOutcome, TableFold};
    use serde_json::json;

    use super::*;

    fn airhouse(config: Value) -> DestinationConfig {
        DestinationConfig {
            kind: "airhouse".into(),
            config,
        }
    }

    fn info(tables: &[&str], folds: &[&str]) -> LoadInfo {
        let now = chrono::Utc::now();
        LoadInfo {
            load_id: "l".into(),
            tables_loaded: tables.iter().map(|t| t.to_string()).collect(),
            rows_loaded: Default::default(),
            started_at: now,
            finished_at: now,
            folds: folds
                .iter()
                .map(|t| TableFold {
                    table: t.to_string(),
                    outcome: FoldOutcome::SkippedEmpty,
                })
                .collect(),
        }
    }

    fn tables(pairs: &[(&str, &str)]) -> Option<LakeWritten> {
        Some(LakeWritten::Tables(
            pairs
                .iter()
                .map(|(s, t)| (s.to_string(), t.to_string()))
                .collect(),
        ))
    }

    /// Only an airhouse destination with a dataset is a lake target; an
    /// empty separator is none.
    #[test]
    fn only_an_airhouse_destination_loads_the_lake() {
        let memory = DestinationConfig {
            kind: "memory".into(),
            config: json!({ "dataset_name": "scratch" }),
        };
        assert_eq!(LakeTarget::of(&memory), None);
        assert_eq!(LakeTarget::of(&airhouse(json!({}))), None);
        let target = LakeTarget::of(&airhouse(
            json!({ "dataset_name": "raw", "schema_separator": "" }),
        ))
        .unwrap();
        assert_eq!(target.separator, None);
    }

    /// Each loaded or folded table once, in its root schema or the one its
    /// name splits into, as the destination wrote it.
    #[test]
    fn a_finished_run_names_the_tables_it_wrote() {
        let target = LakeTarget::of(&airhouse(
            json!({ "dataset_name": "Raw", "schema_separator": "___" }),
        ))
        .unwrap();
        let written = written(
            &target,
            Some(&info(&["orders", "sales___lines", "___edge"], &["orders"])),
        );
        assert_eq!(
            written,
            tables(&[("Raw", "___edge"), ("Raw", "orders"), ("sales", "lines")])
        );
        assert_eq!(written_of(&target, &[]), None);
    }

    fn written_of(target: &LakeTarget, loaded: &[&str]) -> Option<LakeWritten> {
        written(target, Some(&info(loaded, &[])))
    }

    /// A failed run names what it may have written: its root schema, or with
    /// a separator, the whole lake.
    #[test]
    fn a_failed_run_names_everything_it_could_have_written() {
        let plain = LakeTarget::of(&airhouse(json!({ "dataset_name": "raw" }))).unwrap();
        assert_eq!(
            written(&plain, None),
            Some(LakeWritten::Schema("raw".into()))
        );
        let split = LakeTarget::of(&airhouse(
            json!({ "dataset_name": "raw", "schema_separator": "__" }),
        ))
        .unwrap();
        assert_eq!(written(&split, None), Some(LakeWritten::Anywhere));
    }

    #[derive(Default)]
    struct Heard(std::sync::Mutex<Vec<LakeWrite>>);

    #[async_trait::async_trait]
    impl LakeWriteObserver for Heard {
        async fn lake_written(&self, write: LakeWrite) {
            self.0.lock().unwrap().push(write);
        }
    }

    /// A run in a workspace with a lake target is heard once, under the
    /// airway writer; one with no target, or in no workspace, is not.
    #[tokio::test]
    async fn only_a_run_in_a_workspace_that_loads_the_lake_is_announced() {
        let heard = Heard::default();
        let target = || LakeTarget::of(&airhouse(json!({ "dataset_name": "raw" })));
        let loaded = Ok(info(&["orders"], &[]));
        let workspace_id = Uuid::new_v4();
        announce(&heard, workspace_id, None, &loaded).await;
        announce(&heard, Uuid::nil(), target(), &loaded).await;
        announce(&heard, workspace_id, target(), &loaded).await;
        let heard = heard.0.into_inner().unwrap();
        assert_eq!(heard.len(), 1);
        assert_eq!(
            (heard[0].workspace_id, heard[0].writer),
            (workspace_id, WRITER)
        );
        assert_eq!(heard[0].written, tables(&[("raw", "orders")]).unwrap());
    }
}
