use std::path::PathBuf;
pub mod apps_helpers;
// The config model and its parsing moved to `oxy-config` in depth G1 (wave G,
// G-DESIGN §3); re-exported here at the old `oxy::config::*` paths for one
// release. `parser` and `test_expect` were private and stay so there.
use garde::Validate;
pub use oxy_config::{
    auth, health_check, model, preagg_check, schema_type_converter, test_config, validate,
};
mod agent_census;
/// Moved to `oxy_config::artifacts` in depth G4a; kept as a private path so
/// this crate's modules name it unchanged.
mod artifacts {
    pub use oxy_config::artifacts::*;
}
mod agent_ref;
mod builder;
mod compiled;
pub use oxy_config::constants;
mod context_documents;
mod context_graph;
mod manager;
mod naming;
pub use oxy_config::oxy;
mod revision_files;
pub mod scan;
mod scan_identity;
pub mod servability;
mod served_revision;
mod storage;

use model::Config;

use std::fs;
use validate::ValidationContext;

use oxy_shared::errors::OxyError;

pub use agent_census::compiled_agent_counts;
pub use builder::{ConfigBuilder, OnMissing};
pub use context_graph::{ContextGraphSources, GraphArtifact};
pub use manager::{ConfigManager, DiskSlot, Origin, ReadOnly, ResolveWorkspaceFile, WorkingCopy};
pub use naming::artifact_name;
pub use oxy_config::artifacts::{
    AgentEntry, AgentRef, ArtifactError, AutomationEntry, CompiledArtifact, ContextDocument,
    ContextDocuments, EvalTest, EvalTestEntry, EvalTests, PipelineEntry, QuickBooksSource,
    SimulationEntry, VerifiedQueryEntry, pipeline_quickbooks_source, pipeline_source_kind,
};
pub use revision_files::{RevisionFile, RevisionFileEntry, RevisionFileKind};
pub use scan::{CompiledSemanticFiles, ScanDir, SemanticEntity, SemanticFile, SemanticTarget};
pub use served_revision::ServedRevision;

pub fn parse_config(config_path: &PathBuf, project_path: PathBuf) -> Result<Config, OxyError> {
    let config_str = fs::read_to_string(config_path)
        .map_err(|_e| OxyError::ConfigurationError("Unable to read config file".into()))?;

    let result = serde_yaml::from_str::<Config>(&config_str);
    match result {
        Ok(mut config) => {
            if config.slack_legacy.is_some() {
                tracing::warn!(
                    "config.yml contains a `slack:` section which is no longer read. \
                    Slack is now configured per-org via OAuth. \
                    Please remove the `slack:` section from your config.yml."
                );
            }
            config.workspace_path = project_path;
            let context = ValidationContext {
                config: config.clone(),
            };
            let validation_result = config
                .validate_with(&context)
                .map_err(|e| OxyError::ConfigurationError(e.to_string()));
            match validation_result {
                Ok(_) => Ok(config),
                Err(e) => Err(e),
            }
        }
        Err(e) => {
            let mut raw_error = e.to_string();
            raw_error = raw_error.replace("usize", "unsigned integer");
            Err(OxyError::ConfigurationError(format!(
                "Failed to parse config file:\n{raw_error}"
            )))
        }
    }
}

pub fn resolve_local_workspace_path() -> Result<PathBuf, OxyError> {
    let mut current_dir = std::env::current_dir().expect("Could not get current directory");

    for _ in 0..10 {
        let config_path = current_dir.join("config.yml");
        if config_path.exists() {
            return Ok(current_dir);
        }

        if !current_dir.pop() {
            break;
        }
    }

    Err(OxyError::RuntimeError(
        "Could not find config.yml".to_string(),
    ))
}
