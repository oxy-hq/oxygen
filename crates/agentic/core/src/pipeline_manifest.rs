//! The `pipelines` block of an app's `oxy-app.json`, as publish checks it and
//! the page executor reads it (`internal-docs/2026-12-24-airconductor-pipelines-design.md`
//! §4.1, §5.3).
//!
//! ```jsonc
//! "pipelines": {
//!   "github": {
//!     "source": "pull-github",
//!     "destination": "airhouse",
//!     "schedule": "*/30 * * * *",
//!     "limits": { "recordsPerPage": 5000, "pageBytes": 8388608, "cursorBytes": 4096 },
//!     "concurrency": "pipeline",
//!     "resources": {
//!       "issues": { "disposition": "merge", "primaryKey": ["id"], "versionColumn": "updated_at" }
//!     }
//!   }
//! }
//! ```
//!
//! Here because two domains read it: custom apps (publish, the schedule
//! reconcile) and Airway (the page executor). Neither may name the other, and
//! both name this crate. The checks that need nothing but the block itself are
//! here ([`check_pipelines`]); the ones that read the app's functions are the
//! publish's (`oxy_custom_apps::bundles::pipelines`).
//!
//! **Strict on publish, lenient on read.** Publish refuses a key the types do
//! not name ([`parse_pipelines`]), so a typo is caught. A stored manifest
//! (`app_builds.manifest_json`) may have been written by a newer release, so
//! its reader ([`pipeline_from_manifest`]) ignores keys it does not know and
//! parses only the pipeline it is asked for. A value it cannot read (a newer
//! disposition, say) is an error for that pipeline, not "no such pipeline".
//!
//! **Resources run in name order**, not in the order the manifest writes
//! them. A build's manifest is stored as `jsonb`, which keeps no key order, so
//! "manifest order" could not be read back. Name order is the one order every
//! reader agrees on.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// At most this many pipelines per app environment (design §3.3).
pub const MAX_PIPELINES: usize = 8;

/// At most this many tables after normalization in one page (§5.3).
pub const MAX_TABLES_PER_PAGE: usize = 32;

/// At most this many pages in one run (§5.3, §11.5).
pub const MAX_PAGES_PER_RUN: u32 = 50_000;

/// At most this long for one run, in seconds (§5.3, §11.5).
pub const MAX_RUN_WALL_SECS: i64 = 24 * 60 * 60;

/// The only `destination` v1 loads into.
pub const DESTINATION_AIRHOUSE: &str = "airhouse";

/// The only `concurrency` v1 runs (D2): one page in flight per pipeline.
pub const CONCURRENCY_PIPELINE: &str = "pipeline";

/// A `source` that names a Rust connector instead of a function.
pub const BUILTIN_SOURCE_PREFIX: &str = "builtin:";

/// The longest pipeline name. The fence table is `_aw_fence__<pipeline>`, and
/// an identifier is at most 63 bytes.
pub const MAX_PIPELINE_NAME_LEN: usize = 63 - "_aw_fence__".len();

/// The longest resource name: the `ctx.airhouse.append` table rule.
pub const MAX_RESOURCE_NAME_LEN: usize = 63;

/// The column types the page loader knows: Airway's `DataType` names as its
/// `serde` reads a string (`snake_case`), so `big_int`, not `bigint`. Airway's
/// `decimal` takes a precision and a scale, so no string names it. This crate
/// does not depend on Airway; `agentic_airway`'s normalize tests fail if the
/// two drift. The SDK's `PIPELINE_COLUMN_TYPES` is the same list.
pub const COLUMN_TYPES: [&str; 10] = [
    "text",
    "double",
    "bool",
    "timestamp",
    "date",
    "time",
    "big_int",
    "binary",
    "json",
    "wei",
];

/// Names people write for a type the loader spells another way, and the name
/// to use instead (matched lowercase). The SDK keeps the same table.
const COLUMN_TYPE_ALIASES: [(&str, &str); 20] = [
    ("bigint", "big_int"),
    ("int", "big_int"),
    ("int8", "big_int"),
    ("int64", "big_int"),
    ("integer", "big_int"),
    ("long", "big_int"),
    ("string", "text"),
    ("varchar", "text"),
    ("float", "double"),
    ("float8", "double"),
    ("float64", "double"),
    ("number", "double"),
    ("real", "double"),
    ("boolean", "bool"),
    ("datetime", "timestamp"),
    ("timestamptz", "timestamp"),
    ("bytes", "binary"),
    ("blob", "binary"),
    ("jsonb", "json"),
    ("object", "json"),
];

/// Whether `name` is a column type the page loader knows.
pub fn is_column_type(name: &str) -> bool {
    COLUMN_TYPES.contains(&name)
}

/// The type to use for an unknown column type `name`, if one is plain.
pub fn suggest_column_type(name: &str) -> Option<&'static str> {
    let lower = name.to_lowercase();
    COLUMN_TYPES
        .iter()
        .find(|t| **t == lower)
        .copied()
        .or_else(|| {
            COLUMN_TYPE_ALIASES
                .iter()
                .find(|(alias, _)| *alias == lower)
                .map(|(_, t)| *t)
        })
}

/// The three page limits a pipeline may raise (D3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PageLimits {
    pub records_per_page: u64,
    pub page_bytes: u64,
    pub cursor_bytes: u64,
}

/// The limits a pipeline gets when it names none (§5.3).
pub const DEFAULT_LIMITS: PageLimits = PageLimits {
    records_per_page: 5_000,
    page_bytes: 8 * 1024 * 1024,
    cursor_bytes: 4 * 1024,
};

/// The most a pipeline may raise them to (D3). Inferred, not measured.
pub const CEILING_LIMITS: PageLimits = PageLimits {
    records_per_page: 25_000,
    page_bytes: 16 * 1024 * 1024,
    cursor_bytes: 16 * 1024,
};

/// What a manifest's `limits` writes: any of the three, each optional.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LimitsSpec {
    #[serde(default)]
    pub records_per_page: Option<u64>,
    #[serde(default)]
    pub page_bytes: Option<u64>,
    #[serde(default)]
    pub cursor_bytes: Option<u64>,
}

impl LimitsSpec {
    /// The limits a page of this pipeline runs under: each written value, else
    /// the default. Publish refused anything above the ceiling, so this does
    /// not clamp.
    pub fn resolve(&self) -> PageLimits {
        PageLimits {
            records_per_page: self
                .records_per_page
                .unwrap_or(DEFAULT_LIMITS.records_per_page),
            page_bytes: self.page_bytes.unwrap_or(DEFAULT_LIMITS.page_bytes),
            cursor_bytes: self.cursor_bytes.unwrap_or(DEFAULT_LIMITS.cursor_bytes),
        }
    }
}

/// How a resource's rows are written: Airway's five dispositions, in its
/// snake_case names. There is no `scd2` (§2.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Disposition {
    Append,
    Replace,
    Merge,
    ReplaceByParent,
    Replacing,
}

impl Disposition {
    /// The name the manifest writes.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Append => "append",
            Self::Replace => "replace",
            Self::Merge => "merge",
            Self::ReplaceByParent => "replace_by_parent",
            Self::Replacing => "replacing",
        }
    }
}

/// A column's hint: the type inference should not guess (§4.2). Publish
/// refuses a `data_type` not in [`COLUMN_TYPES`]; a stored manifest's is read
/// as written, and the page loader refuses it (`column_type_unknown`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ColumnSpec {
    #[serde(default)]
    pub data_type: Option<String>,
}

/// One resource of a pipeline: one root table and the children the normalizer
/// makes from it. The keys map onto Airway's `Resource` (§4.1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceSpec {
    pub disposition: Disposition,
    #[serde(default)]
    pub primary_key: Option<Vec<String>>,
    #[serde(default)]
    pub merge_key: Option<Vec<String>>,
    #[serde(default)]
    pub version_column: Option<String>,
    #[serde(default)]
    pub business_column: Option<String>,
    #[serde(default)]
    pub columns: BTreeMap<String, ColumnSpec>,
}

impl ResourceSpec {
    /// The primary key, empty when none is written.
    pub fn primary_key(&self) -> &[String] {
        self.primary_key.as_deref().unwrap_or_default()
    }

    /// The merge key, empty when none is written.
    pub fn merge_key(&self) -> &[String] {
        self.merge_key.as_deref().unwrap_or_default()
    }
}

/// One pipeline.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PipelineSpec {
    /// The source function's name, or `builtin:<kind>`.
    pub source: String,
    /// A built-in's connector config. Refused with a function source.
    #[serde(default)]
    pub source_config: Option<serde_json::Value>,
    #[serde(default)]
    pub destination: Option<String>,
    /// A five-field cron. Absent: the pipeline runs only when asked.
    #[serde(default)]
    pub schedule: Option<String>,
    /// The cron's time zone, as a function's `timezone`. UTC when absent.
    #[serde(default)]
    pub timezone: Option<String>,
    #[serde(default)]
    pub limits: Option<LimitsSpec>,
    #[serde(default)]
    pub concurrency: Option<String>,
    /// In name order (module docs).
    pub resources: BTreeMap<String, ResourceSpec>,
}

impl PipelineSpec {
    /// The limits this pipeline's pages run under.
    pub fn limits(&self) -> PageLimits {
        self.limits.unwrap_or_default().resolve()
    }

    /// The resources' names, in the order a run walks them.
    pub fn resource_order(&self) -> Vec<&str> {
        self.resources.keys().map(String::as_str).collect()
    }

    /// The source function's name, or `None` for a built-in.
    pub fn source_function(&self) -> Option<&str> {
        (!self.source.starts_with(BUILTIN_SOURCE_PREFIX)).then_some(self.source.as_str())
    }
}

/// A problem with the block: a stable code, what is wrong and the fix, as
/// publish shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PipelineProblem {
    pub code: &'static str,
    pub message: String,
    pub fix: String,
}

impl PipelineProblem {
    fn new(code: &'static str, message: String, fix: String) -> Self {
        Self { code, message, fix }
    }
}

/// Parse the manifest's `pipelines` value as publish checks it: `None` or
/// `null` is no pipelines, and a key the types do not name is refused.
pub fn parse_pipelines(
    value: Option<&serde_json::Value>,
) -> Result<BTreeMap<String, PipelineSpec>, PipelineProblem> {
    let Some(value) = value.filter(|v| !v.is_null()) else {
        return Ok(BTreeMap::new());
    };
    let fix = || {
        "Write `pipelines` as { \"<name>\": { \"source\": …, \"resources\": { … } } }, \
         with only the keys the pipelines reference lists."
            .to_string()
    };
    let parsed: BTreeMap<String, PipelineSpec> =
        serde_json::from_value(value.clone()).map_err(|e| {
            PipelineProblem::new(
                "pipelines_invalid",
                format!("The manifest's `pipelines` block does not parse: {e}."),
                fix(),
            )
        })?;
    // The types ignore keys they do not name (module docs), so publish finds
    // them here: a key of the block that does not come back when the parsed
    // block is written out again.
    let written = serde_json::to_value(&parsed).map_err(|e| {
        PipelineProblem::new(
            "pipelines_invalid",
            format!("The manifest's `pipelines` block does not parse: {e}."),
            fix(),
        )
    })?;
    if let Some(key) = unknown_key(value, &written, "pipelines") {
        return Err(PipelineProblem::new(
            "pipelines_invalid",
            format!("The manifest's `pipelines` block has an unknown key: `{key}`."),
            fix(),
        ));
    }
    Ok(parsed)
}

/// The first key of `given` (by path, from `at`) that `parsed` lacks. Only
/// objects are walked: an array or a scalar is a value, not keys.
fn unknown_key(given: &serde_json::Value, parsed: &serde_json::Value, at: &str) -> Option<String> {
    let (Some(given), Some(parsed)) = (given.as_object(), parsed.as_object()) else {
        return None;
    };
    given.iter().find_map(|(key, value)| match parsed.get(key) {
        None => Some(format!("{at}.{key}")),
        Some(back) => unknown_key(value, back, &format!("{at}.{key}")),
    })
}

/// Read one pipeline from a stored manifest (`app_builds.manifest_json`), as
/// a newer release may have written it (module docs): `Ok(None)` when the
/// manifest declares no such pipeline, an error when it does and its value
/// does not parse. Only that pipeline's value is read, and keys this release
/// does not know are ignored.
pub fn pipeline_from_manifest(
    manifest: Option<&serde_json::Value>,
    pipeline: &str,
) -> Result<Option<PipelineSpec>, PipelineProblem> {
    let Some(value) = manifest
        .and_then(|m| m.get("pipelines"))
        .and_then(|block| block.get(pipeline))
        .filter(|v| !v.is_null())
    else {
        return Ok(None);
    };
    serde_json::from_value(value.clone())
        .map(Some)
        .map_err(|e| {
            PipelineProblem::new(
                "pipeline_unreadable",
                format!("Pipeline {pipeline:?} in the stored manifest does not parse: {e}."),
                "Publish the app again with a release that reads this pipeline.".into(),
            )
        })
}

/// `^[a-z][a-z0-9_]*$` within `max` bytes.
fn is_snake_name(name: &str, max: usize) -> bool {
    let mut chars = name.chars();
    name.len() <= max
        && chars.next().is_some_and(|c| c.is_ascii_lowercase())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

/// A pipeline name: `^[a-z][a-z0-9_]{0,51}$`. It ends the fence table's name
/// (an identifier), the concurrency group's key and the state key (no `/`),
/// and the dedupe key (no `:`), so it is the tightest of the four.
pub fn is_pipeline_name(name: &str) -> bool {
    is_snake_name(name, MAX_PIPELINE_NAME_LEN)
}

/// A resource name: `^[a-z_][a-z0-9_]{0,62}$`, the `ctx.airhouse.append` table
/// rule, and not an `_aw_` name (the ledger and the fence live there).
pub fn is_resource_name(name: &str) -> bool {
    let mut chars = name.chars();
    name.len() <= MAX_RESOURCE_NAME_LEN
        && chars
            .next()
            .is_some_and(|c| c.is_ascii_lowercase() || c == '_')
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
        && !name.starts_with("_aw_")
}

/// Check every pipeline on its own: the first problem. The checks that read
/// the app's functions are the publish's.
pub fn check_pipelines(pipelines: &BTreeMap<String, PipelineSpec>) -> Result<(), PipelineProblem> {
    if pipelines.len() > MAX_PIPELINES {
        return Err(PipelineProblem::new(
            "pipelines_too_many",
            format!(
                "The manifest declares {} pipelines; an app may declare at most {MAX_PIPELINES}.",
                pipelines.len()
            ),
            "Merge pipelines that pull from one source, or split the app.".into(),
        ));
    }
    for (name, spec) in pipelines {
        check_pipeline(name, spec)?;
    }
    Ok(())
}

fn check_pipeline(name: &str, spec: &PipelineSpec) -> Result<(), PipelineProblem> {
    if !is_pipeline_name(name) {
        return Err(PipelineProblem::new(
            "pipeline_name_invalid",
            format!(
                "Pipeline {name:?} is not a valid name: a lowercase letter, then up to \
                 {} lowercase letters, digits or underscores.",
                MAX_PIPELINE_NAME_LEN - 1
            ),
            format!("Rename pipelines.{name}."),
        ));
    }
    check_source(name, spec)?;
    check_destination(name, spec)?;
    check_concurrency(name, spec)?;
    check_limits(name, spec.limits.unwrap_or_default())?;
    if spec.resources.is_empty() {
        return Err(PipelineProblem::new(
            "pipeline_no_resources",
            format!("Pipeline {name:?} declares no resources."),
            format!("Add at least one resource under pipelines.{name}.resources."),
        ));
    }
    for (resource, r) in &spec.resources {
        check_resource(name, resource, r)?;
    }
    Ok(())
}

fn check_source(name: &str, spec: &PipelineSpec) -> Result<(), PipelineProblem> {
    if let Some(kind) = spec.source.strip_prefix(BUILTIN_SOURCE_PREFIX) {
        let message = if kind == "postgres_cdc" {
            format!(
                "Pipeline {name:?} names `builtin:postgres_cdc`. CDC stays on the Airway \
                 runner in this release (pipelines design D4)."
            )
        } else {
            format!(
                "Pipeline {name:?} names {:?}. Built-in sources run as pages in a later \
                 release; this one runs function sources only.",
                spec.source
            )
        };
        return Err(PipelineProblem::new(
            "pipeline_builtin_not_supported",
            message,
            format!(
                "Point pipelines.{name}.source at a function that declares \
                 \"pipelineSource\": true, or keep the pipeline in a `.airway.yml`."
            ),
        ));
    }
    if spec.source_config.is_some() {
        return Err(PipelineProblem::new(
            "pipeline_source_config_with_function",
            format!(
                "Pipeline {name:?} sets `sourceConfig` with a function source; only a \
                 built-in reads it."
            ),
            format!(
                "Remove pipelines.{name}.sourceConfig; a function source reads its \
                 settings from ctx.env."
            ),
        ));
    }
    Ok(())
}

fn check_destination(name: &str, spec: &PipelineSpec) -> Result<(), PipelineProblem> {
    match spec.destination.as_deref() {
        None | Some(DESTINATION_AIRHOUSE) => Ok(()),
        Some(other) => Err(PipelineProblem::new(
            "pipeline_destination_not_supported",
            format!(
                "Pipeline {name:?} names destination {other:?}; this release loads into \
                 \"airhouse\" only."
            ),
            format!("Set pipelines.{name}.destination to \"airhouse\", or remove it."),
        )),
    }
}

fn check_concurrency(name: &str, spec: &PipelineSpec) -> Result<(), PipelineProblem> {
    match spec.concurrency.as_deref() {
        None | Some(CONCURRENCY_PIPELINE) => Ok(()),
        Some(other) => Err(PipelineProblem::new(
            "pipeline_concurrency_not_supported",
            format!(
                "Pipeline {name:?} sets concurrency {other:?}; this release runs one page \
                 at a time per pipeline (\"pipeline\")."
            ),
            format!("Set pipelines.{name}.concurrency to \"pipeline\", or remove it."),
        )),
    }
}

/// Each written limit is at least 1 and at most the ceiling.
fn check_limits(name: &str, limits: LimitsSpec) -> Result<(), PipelineProblem> {
    let written = [
        (
            "recordsPerPage",
            limits.records_per_page,
            CEILING_LIMITS.records_per_page,
        ),
        ("pageBytes", limits.page_bytes, CEILING_LIMITS.page_bytes),
        (
            "cursorBytes",
            limits.cursor_bytes,
            CEILING_LIMITS.cursor_bytes,
        ),
    ];
    for (key, value, ceiling) in written {
        let Some(value) = value else { continue };
        if value == 0 || value > ceiling {
            return Err(PipelineProblem::new(
                "pipeline_limit_out_of_range",
                format!(
                    "Pipeline {name:?} sets limits.{key} to {value}; it must be between 1 and \
                     the platform ceiling, {ceiling}."
                ),
                format!("Set pipelines.{name}.limits.{key} to at most {ceiling}."),
            ));
        }
    }
    Ok(())
}

fn check_resource(pipeline: &str, name: &str, r: &ResourceSpec) -> Result<(), PipelineProblem> {
    let at = format!("pipelines.{pipeline}.resources.{name}");
    if !is_resource_name(name) {
        return Err(PipelineProblem::new(
            "pipeline_resource_name_invalid",
            format!(
                "Resource {name:?} of pipeline {pipeline:?} is not a valid table name: a \
                 lowercase letter or underscore, then up to 62 lowercase letters, digits or \
                 underscores, and not starting with `_aw_`."
            ),
            format!("Rename {at}."),
        ));
    }
    check_columns(pipeline, name, r)?;
    match r.disposition {
        Disposition::Merge | Disposition::Replacing if r.primary_key().is_empty() => {
            Err(PipelineProblem::new(
                "pipeline_resource_needs_key",
                format!(
                    "Resource {name:?} of pipeline {pipeline:?} is `{}` with no primaryKey. \
                     Without a key every page would append, and a replayed page would load \
                     twice.",
                    r.disposition.as_str()
                ),
                format!("Set {at}.primaryKey, or make the resource `append`."),
            ))
        }
        Disposition::ReplaceByParent if r.merge_key().is_empty() && r.primary_key().is_empty() => {
            Err(PipelineProblem::new(
                "pipeline_resource_needs_key",
                format!(
                    "Resource {name:?} of pipeline {pipeline:?} is `replace_by_parent` with no \
                     mergeKey or primaryKey to delete by."
                ),
                format!("Set {at}.mergeKey to the parent's key columns."),
            ))
        }
        // The fold of the `_raw` buffer at the end of a run is not fenced yet
        // (Airway exposes it only inside its streaming writer), so a
        // `replacing` table could not be folded safely.
        Disposition::Replacing => Err(PipelineProblem::new(
            "pipeline_replacing_not_supported",
            format!(
                "Resource {name:?} of pipeline {pipeline:?} is `replacing`, which pipelines do \
                 not load yet: its end-of-run fold is not fenced."
            ),
            format!("Make {at} `merge` with the same primaryKey and versionColumn."),
        )),
        _ => Ok(()),
    }
}

/// Each column's `dataType` is one the page loader knows, so a run does not
/// fail on its first page with `column_type_unknown`.
fn check_columns(pipeline: &str, name: &str, r: &ResourceSpec) -> Result<(), PipelineProblem> {
    for (column, spec) in &r.columns {
        let Some(given) = spec.data_type.as_deref() else {
            continue;
        };
        if is_column_type(given) {
            continue;
        }
        let path = format!("pipelines.{pipeline}.resources.{name}.columns.{column}.dataType");
        let fix = match suggest_column_type(given) {
            Some(t) => format!("`{given}` → use `{t}`: set {path} to {t:?}."),
            None => format!(
                "Set {path} to one of those, or remove it to let the loader infer the type."
            ),
        };
        return Err(PipelineProblem::new(
            "pipeline_column_type_unknown",
            format!(
                "Column {column:?} of resource {name:?} of pipeline {pipeline:?} names type \
                 {given:?}, which the page loader does not know. It knows {}.",
                COLUMN_TYPES.join(", ")
            ),
            fix,
        ));
    }
    Ok(())
}

#[cfg(test)]
#[path = "pipeline_manifest_tests.rs"]
mod tests;
