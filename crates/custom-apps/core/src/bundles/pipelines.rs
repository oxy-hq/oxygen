//! The manifest's `pipelines` block and the functions it names, as publish
//! checks them (`internal-docs/2026-12-24-airconductor-pipelines-design.md`
//! §3.2, §4.1).
//!
//! The block's own shape, names, limits and keys are checked by
//! `agentic_core::pipeline_manifest::check_pipelines`. Here, the checks that
//! read the app's functions too:
//!
//! - a pipeline's `source` names a function the manifest declares, and that
//!   function says `"pipelineSource": true`;
//! - a `pipelineSource` function is started by nothing but its pipeline's
//!   page executor: it declares no `schedule`, `webhook`, `on`, `mail`,
//!   `task`, `callable` or `check`, and no `route: true` (a source function
//!   is never served over HTTP; `FunctionManifestEntry::served_over_http`);
//! - no function's `on: { table }` names an `_aw_*` table: the page ledger and
//!   the fences are not app tables, and a fence changes on every page.
//!
//! The first problem refuses the publish, naming the pipeline or the function
//! and the field.

use std::collections::BTreeSet;

use agentic_core::pipeline_manifest::{check_pipelines as check_block, parse_pipelines};
use serde_json::Value;

use crate::bundle_validation::BundleValidation;

/// The keys that start a function some other way than its pipeline. A
/// `pipelineSource` function declares none of them.
const OTHER_DOORS: [&str; 7] = [
    "schedule", "webhook", "on", "mail", "task", "callable", "check",
];

/// Whether a function's manifest entry says `"pipelineSource": true`.
pub fn is_pipeline_source(spec: &Value) -> bool {
    spec.get("pipelineSource").and_then(Value::as_bool) == Some(true)
}

/// Check the manifest's `pipelines` against itself and the app's functions
/// (`specs`: each declared function's name and manifest entry).
pub fn check(manifest: Option<&Value>, specs: &[(String, Value)]) -> Result<(), BundleValidation> {
    let block = manifest.and_then(|m| m.get("pipelines"));
    let pipelines = parse_pipelines(block).map_err(problem)?;
    check_block(&pipelines).map_err(problem)?;
    let sources: BTreeSet<&str> = specs
        .iter()
        .filter(|(_, spec)| is_pipeline_source(spec))
        .map(|(name, _)| name.as_str())
        .collect();
    for (name, spec) in &pipelines {
        let Some(function) = spec.source_function() else {
            continue;
        };
        if !specs.iter().any(|(f, _)| f == function) {
            return Err(BundleValidation::new(
                "pipeline_source_missing",
                format!(
                    "Pipeline {name:?} names source function {function:?}, which the manifest does not declare."
                ),
                format!(
                    "Declare functions.{function} with \"pipelineSource\": true, or fix pipelines.{name}.source."
                ),
            ));
        }
        if !sources.contains(function) {
            return Err(BundleValidation::new(
                "pipeline_source_not_marked",
                format!(
                    "Pipeline {name:?} names function {function:?}, which does not say \
                     \"pipelineSource\": true."
                ),
                format!("Add \"pipelineSource\": true to functions.{function}."),
            ));
        }
    }
    for (name, spec) in specs {
        if is_pipeline_source(spec) {
            check_source_function(name, spec)?;
        }
        check_no_aw_watch(name, spec)?;
    }
    Ok(())
}

fn problem(p: agentic_core::pipeline_manifest::PipelineProblem) -> BundleValidation {
    BundleValidation::new(p.code, p.message, p.fix)
}

/// A key that is present and not `null` or `false`.
fn declares(spec: &Value, key: &str) -> bool {
    !matches!(spec.get(key), None | Some(Value::Null | Value::Bool(false)))
}

fn check_source_function(name: &str, spec: &Value) -> Result<(), BundleValidation> {
    if let Some(key) = OTHER_DOORS.into_iter().find(|k| declares(spec, k)) {
        return Err(BundleValidation::new(
            "pipeline_source_other_trigger",
            format!(
                "Function {name:?} is a pipeline source and also declares `{key}`. A source is \
                 started only by its pipeline, which loads what it returns and moves the cursor; \
                 started any other way, a page would be pulled and dropped."
            ),
            format!("Remove functions.{name}.{key}, or move that work to another function."),
        ));
    }
    if spec.get("route").and_then(Value::as_bool) == Some(true) {
        return Err(BundleValidation::new(
            "pipeline_source_other_trigger",
            format!(
                "Function {name:?} is a pipeline source and says `route: true`. A source is \
                 never served over HTTP."
            ),
            format!("Remove functions.{name}.route."),
        ));
    }
    Ok(())
}

/// The table names an `on` watches: each `{ "table": "<db>:<schema>.<table>" }`
/// entry's last segment.
fn watched_tables(spec: &Value) -> Vec<String> {
    let entries: Vec<&Value> = match spec.get("on") {
        Some(Value::Array(items)) => items.iter().collect(),
        Some(v @ Value::Object(_)) => vec![v],
        _ => Vec::new(),
    };
    entries
        .into_iter()
        .filter_map(|e| e.get("table").and_then(Value::as_str))
        .map(|t| t.rsplit(['.', ':']).next().unwrap_or(t).to_string())
        .collect()
}

fn check_no_aw_watch(name: &str, spec: &Value) -> Result<(), BundleValidation> {
    if let Some(table) = watched_tables(spec)
        .into_iter()
        .find(|t| t.starts_with("_aw_"))
    {
        return Err(BundleValidation::new(
            "pipeline_internal_table_watched",
            format!(
                "Function {name:?} watches {table:?}. `_aw_*` tables are a pipeline's ledger and \
                 fences, not app tables, and a fence changes on every page."
            ),
            format!("Watch the pipeline's own tables in functions.{name}.on instead."),
        ));
    }
    Ok(())
}

#[cfg(test)]
#[path = "pipelines_tests.rs"]
mod tests;
