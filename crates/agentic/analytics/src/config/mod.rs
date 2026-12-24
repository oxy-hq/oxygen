//! The agent's YAML file and what its `context:` reaches: parsing, glob
//! expansion, and the model, thinking and timezone settings a run reads.
//!
//! # Example YAML
//!
//! ```yaml
//! instructions: |
//!   You are a revenue analytics assistant for Acme Corp.
//!   Always report currency in USD.
//!
//! databases:
//!   - warehouse
//!
//! llm:
//!   model: claude-opus-4-6
//!   max_tokens: 4096
//!
//! context:
//!   - ./semantics/*.view.yml
//!   - ./semantics/*.topic.yml
//!   - ./example_sql/*.sql
//!   - ./docs/*.md
//!   - ./automations/**/*.automation.yml
//! ```
//!
//! `states:`, `validation:` and `semantic_engine:` still parse. Of `states:`
//! only `solving`'s `model` and `thinking` are read (`solving_model_info`,
//! `solving_thinking`); a run lists the other keys as ignored.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use chrono_tz::Tz;

#[cfg(test)]
use crate::llm::ReasoningEffort;
use crate::llm::ThinkingConfig;

mod context_glob;
pub mod error;
mod llm_client;
mod validation;
pub mod yaml;

#[cfg(test)]
mod context_glob_tests;
#[cfg(test)]
mod tests;

pub(crate) use context_glob::resolve_context_pattern;
pub use error::ConfigError;
pub use yaml::{
    AdvisorYaml, AgentConfig, AgentRuntime, ExtendedThinkingConfigYaml, LlmConfigYaml,
    SemanticEngineConfig, StateConfig, ThinkingConfigYaml, VendorKind,
};

/// Files bucketed by type after glob expansion.
#[derive(Debug, Default)]
pub struct ResolvedContext {
    /// `.view.yml` and `.topic.yml` files for the semantic catalog.
    pub semantic_files: Vec<PathBuf>,
    /// The `.md` files' contents.
    pub domain_docs: Vec<String>,
    /// `.procedure.yml`, `.procedure.yaml`, `.automation.yml`, `.automation.yaml`,
    /// and verified-query `.sql` files the globs matched.
    pub automation_files: Vec<PathBuf>,
    /// Database names discovered in context files:
    ///
    /// - `data_source:` field of `.view.yml` files
    /// - `/* oxy:\n    database: <name> */` header comment of `.sql` files
    ///
    /// Surfaced for the caller to validate or auto-wire project connectors.
    pub referenced_databases: Vec<String>,
    /// Every path the globs matched, in the order they matched, whatever its
    /// kind: what react's `WorkspaceFiles::load_matched` reads, so a caller
    /// that resolved the context once does not expand the globs again.
    pub matched: Vec<PathBuf>,
}

impl ResolvedContext {
    /// [`AgentConfig::resolve_context`] over `globs` alone: what a caller
    /// that holds no `AgentConfig` (a blocking thread) runs.
    pub fn resolve(globs: &[String], base_dir: &Path) -> Result<Self, ConfigError> {
        let mut ctx = Self::default();
        for pattern in globs {
            for path in resolve_context_pattern(base_dir, pattern)? {
                ctx.take(path)?;
            }
        }
        Ok(ctx)
    }

    /// The automation YAMLs among [`Self::automation_files`], in order: what
    /// [`AgentConfig::context_automation_yamls`] lists for the same globs.
    pub fn automation_yamls(&self) -> Vec<PathBuf> {
        let named = |p: &&PathBuf| is_automation_yaml(file_name(p));
        self.automation_files
            .iter()
            .filter(named)
            .cloned()
            .collect()
    }

    /// Buckets one matched `path` by its kind. Other extensions are silently
    /// ignored (but still [`Self::matched`]).
    fn take(&mut self, path: PathBuf) -> Result<(), ConfigError> {
        self.matched.push(path.clone());
        let name = file_name(&path);
        if is_automation_yaml(name) {
            let content = std::fs::read_to_string(&path).map_err(ConfigError::Io)?;
            for db in extract_automation_databases(&content) {
                push_unique(&mut self.referenced_databases, db);
            }
            self.automation_files.push(path);
        } else if name.ends_with(".view.yml") || name.ends_with(".view.yaml") {
            self.take_view(path)?;
        } else if name.ends_with(".topic.yml") || name.ends_with(".topic.yaml") {
            self.semantic_files.push(path);
        } else if path.extension().is_some_and(|e| e == "sql") {
            self.take_sql(path)?;
        } else if path.extension().is_some_and(|e| e == "md") {
            let content = std::fs::read_to_string(&path).map_err(ConfigError::Io)?;
            self.domain_docs.push(content);
        }
        Ok(())
    }

    /// A view: its `data_source`, quick-parsed before the full catalog load.
    fn take_view(&mut self, path: PathBuf) -> Result<(), ConfigError> {
        let content = std::fs::read_to_string(&path).map_err(ConfigError::Io)?;
        if let Some(db) = extract_view_data_source(&content) {
            push_unique(&mut self.referenced_databases, db);
        }
        self.semantic_files.push(path);
        Ok(())
    }

    /// A `/* oxy: ... */` header opts the SQL file in as a verified query, run
    /// as written. A file without one is not listed here: the agent can still
    /// search and read it, so reference SQL in `context` never becomes an
    /// authoritative answer to some unrelated question.
    fn take_sql(&mut self, path: PathBuf) -> Result<(), ConfigError> {
        let content = std::fs::read_to_string(&path).map_err(ConfigError::Io)?;
        if let Some(block) = parse_oxy_comment_block(&content) {
            if let Some(db) = block.database {
                push_unique(&mut self.referenced_databases, db);
            }
            self.automation_files.push(path);
        }
        Ok(())
    }
}

/// `path`'s file name, or `""` when it has none (or it is not UTF-8).
fn file_name(path: &Path) -> &str {
    path.file_name().and_then(|n| n.to_str()).unwrap_or("")
}

// ── Context extraction helpers ─────────────────────────────────────────────────

/// Extract the datasource name from a view YAML file without performing a full parse.
///
/// Accepts both `datasource` (airlayer convention) and `data_source` (legacy).
fn extract_view_data_source(content: &str) -> Option<String> {
    #[derive(serde::Deserialize)]
    struct ViewMeta {
        datasource: Option<String>,
        data_source: Option<String>,
    }
    serde_yaml::from_str::<ViewMeta>(content)
        .ok()
        .and_then(|v| v.datasource.or(v.data_source))
        .filter(|s| !s.is_empty())
}

/// Extract all `database:` values from an `execute_sql` task in an automation YAML file.
///
/// Recursively walks the YAML value tree so that databases nested inside
/// `loop_sequential` (or any other nested task container) are also discovered.
fn extract_automation_databases(content: &str) -> Vec<String> {
    fn collect(val: &serde_yaml::Value, out: &mut Vec<String>) {
        match val {
            serde_yaml::Value::Mapping(m) => {
                if let Some(serde_yaml::Value::String(db)) =
                    m.get(serde_yaml::Value::String("database".into()))
                    && !db.is_empty()
                    && !out.contains(db)
                {
                    out.push(db.clone());
                }
                for (_, v) in m {
                    collect(v, out);
                }
            }
            serde_yaml::Value::Sequence(seq) => {
                for item in seq {
                    collect(item, out);
                }
            }
            _ => {}
        }
    }
    let mut databases = Vec::new();
    if let Ok(val) = serde_yaml::from_str::<serde_yaml::Value>(content) {
        collect(&val, &mut databases);
    }
    databases
}

/// Parsed contents of the leading `/* oxy: ... */` comment block in a SQL file.
///
/// Re-exported from `agentic_core::subrun` so the parser has a single home.
pub use agentic_core::subrun::OxyCommentBlock;

/// Parse the leading `/* oxy: ... */` comment block of a SQL file.
///
/// Re-exported from `agentic_core::subrun` so the format has a single source of truth.
pub use agentic_core::subrun::parse_oxy_comment_block;

/// Push `name` into `list` if it is not already present.
fn push_unique(list: &mut Vec<String>, name: String) {
    if !list.contains(&name) {
        list.push(name);
    }
}

// ── ResolvedModelInfo ─────────────────────────────────────────────────────────

use agentic_core::llm::{LlmVendor, ResolvedModelInfo};

// ── BuildContext ──────────────────────────────────────────────────────────────

/// What the host resolved for one run of an agent, beside its YAML.
#[derive(Default)]
pub struct BuildContext {
    /// Pre-built database connectors keyed by logical name.
    pub extra_connectors: HashMap<String, Arc<dyn agentic_core::connector::DatabaseConnector>>,
    /// Name of the connector to treat as default.
    pub extra_default_connector: Option<String>,
    /// Resolved project model info (model name, vendor, API key, base URL).
    pub project_model_info: Option<ResolvedModelInfo>,
    /// Project-level timezone (from `config.yml` `timezone:`). Used as the
    /// fallback for the date hint when the agent YAML omits `timezone:`.
    pub timezone: Option<Tz>,
    /// Runtime thinking config override (from UI "extended thinking" mode toggle).
    pub thinking_override: Option<ThinkingConfig>,
    /// Runtime model override (from UI "extended thinking" mode toggle).
    pub model_override: Option<String>,
    /// The local-rollup short-circuit and the reader that serves it. `None`
    /// when no rebuild worker is running (CLI, tests).
    pub preagg: Option<crate::preagg_exec::Rollups>,
    /// Stamped on every inference span the run's client opens — the
    /// agent, tenant and conversation for per-tenant accounting in the
    /// platform trace store. See `agentic_llm::genai`.
    pub genai: crate::llm::GenAiContext,
    /// The agent's `.md` context documents, already resolved by the host.
    ///
    /// `Some` REPLACES whatever [`AgentConfig::resolve_context`] globbed from
    /// `base_dir`, including with an empty list: the host has answered, and
    /// its answer is the same on a pod with no working copy as on one with
    /// the files. `None` means no host answered (the CLI's default context,
    /// a test), and the documents come from `base_dir` as before.
    pub domain_docs: Option<Vec<String>>,
    /// The agent's `context:` already resolved under the build's `base_dir`
    /// ([`ResolvedContext::resolve`]) by a caller that reads it more than
    /// once (a react start: its databases, its checks, its catalog and its
    /// files). `None`: each reader resolves it itself, as before.
    pub resolved_context: Option<Arc<ResolvedContext>>,
    /// The compiled revision `base_dir` was materialised from
    /// (`ContextRoot::revision`), or `None` for a working copy. A caller that
    /// keeps what it built from `base_dir` past the run keys it by this, and
    /// keeps nothing when it is `None`: a working copy can change under it.
    pub context_revision: Option<uuid::Uuid>,
}

/// Resolve which vendor an agent talks to.
///
/// Precedence: an explicitly-written `llm.vendor` → the vendor inherited from
/// `llm.ref:` → [`LlmVendor::Anthropic`].
///
/// The first rung is what lets a `config.yml` model supply a managed `key_var`
/// secret and `api_url` while the agent overrides the *wire protocol* — the
/// only way to reach an OpenAI-compatible gateway that serves
/// `/chat/completions` but 404s on `/responses`.
///
/// Shared by the agent run and the brief path.
pub(crate) fn resolve_vendor<'a>(
    yaml_vendor: Option<&'a LlmVendor>,
    ref_vendor: Option<&'a LlmVendor>,
) -> &'a LlmVendor {
    const DEFAULT_VENDOR: &LlmVendor = &LlmVendor::Anthropic;
    yaml_vendor.or(ref_vendor).unwrap_or(DEFAULT_VENDOR)
}

/// Parse the optional `timezone:` config value into a [`Tz`].
///
/// Returns `Ok(None)` when unset (callers fall back to UTC). An unrecognized
/// name yields [`ConfigError::InvalidTimezone`] so misconfiguration fails at
/// build time rather than silently resolving relative dates to the
/// wrong day.
pub(crate) fn parse_timezone(name: Option<&str>) -> Result<Option<Tz>, ConfigError> {
    match name {
        Some(n) => n
            .parse::<Tz>()
            .map(Some)
            .map_err(|_| ConfigError::InvalidTimezone(n.to_string())),
        None => Ok(None),
    }
}

/// Resolve the effective timezone for the date hint.
///
/// The per-agent `.agentic.yml` `timezone:` (`agent_tz`) takes precedence and
/// hard-errors on a bad IANA name; otherwise the project-level `config.yml`
/// timezone (`project_tz`, already parsed) is used; otherwise `None` (UTC).
pub(crate) fn resolve_timezone(
    agent_tz: Option<&str>,
    project_tz: Option<Tz>,
) -> Result<Option<Tz>, ConfigError> {
    Ok(parse_timezone(agent_tz)?.or(project_tz))
}

/// Whether `name` is an automation file (`.automation.yml`, or the legacy `.procedure.yml`, either with `.yaml`).
fn is_automation_yaml(name: &str) -> bool {
    [
        ".procedure.yml",
        ".procedure.yaml",
        ".automation.yml",
        ".automation.yaml",
    ]
    .iter()
    .any(|suffix| name.ends_with(suffix))
}

impl AgentConfig {
    /// The automation YAML files `context` reaches under `base_dir`: the
    /// non-`.sql` part of [`Self::resolve_context`]'s `automation_files`, by
    /// the same globs and names, reading no file.
    pub fn context_automation_yamls(&self, base_dir: &Path) -> Result<Vec<PathBuf>, ConfigError> {
        let mut found = Vec::new();
        for pattern in &self.context {
            for path in resolve_context_pattern(base_dir, pattern)? {
                let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
                if is_automation_yaml(name) {
                    found.push(path);
                }
            }
        }
        Ok(found)
    }

    /// Parse an [`AgentConfig`] from a YAML string.
    pub fn from_yaml(yaml: &str) -> Result<Self, ConfigError> {
        Ok(serde_yaml::from_str(yaml)?)
    }

    /// Load an [`AgentConfig`] from a YAML file.
    pub fn from_file(path: &Path) -> Result<Self, ConfigError> {
        let content = std::fs::read_to_string(path)?;
        Self::from_yaml(&content)
    }

    /// Glob-expand `context` patterns and bucket files by extension.
    ///
    /// Patterns are resolved relative to `base_dir`, and reach only files
    /// whose real path is under it (`resolve_context_pattern`): an
    /// absolute or `..` pattern that leaves the workspace, or a symlink out
    /// of it, reads nothing.
    ///
    /// `domain_docs` here is what `base_dir` happens to hold. A host that
    /// answers for the agent's markdown (`BuildContext::domain_docs`) replaces
    /// it, because `base_dir` is not the same directory on every node and
    /// markdown is not in all of them.
    pub fn resolve_context(&self, base_dir: &Path) -> Result<ResolvedContext, ConfigError> {
        ResolvedContext::resolve(&self.context, base_dir)
    }
}
