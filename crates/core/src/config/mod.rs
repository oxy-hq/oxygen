use std::path::PathBuf;
// The config model and its parsing moved to `oxy-config` in depth G1 (wave G,
// G-DESIGN §3); re-exported here at the old `oxy::config::*` paths for one
// release. `parser` and `test_expect` were private and stay so there.
use garde::Validate;
pub use oxy_config::{model, test_config};
/// Moved to `oxy_config::artifacts` in depth G4a; kept as a private path so
/// this crate's modules name it unchanged.
mod artifacts {
    use oxy_config::ConfigError;
    pub use oxy_config::artifacts::*;
    use oxy_shared::errors::OxyError;

    /// An `OxyError` from the workspace storage, as the `ArtifactError` it
    /// stood for before `ArtifactError::Config` carried a `ConfigError` (domain
    /// V3-d3), through the kind-code seam. The storage raises only
    /// `ConfigurationError` and `IOError`, both in the seam, so the variant,
    /// status and `Display` a caller sees after `into_oxy_error` are unchanged;
    /// anything outside it would surface as a `RuntimeError` with its message.
    fn artifact_error(e: OxyError) -> ArtifactError {
        let (kind, message) = e.kind_parts().unwrap_or(("runtime", e.to_string()));
        ArtifactError::Config(
            ConfigError::from_kind(kind, message)
                .unwrap_or_else(|| ConfigError::Runtime(e.to_string())),
        )
    }

    /// A `ConfigError` from `oxy-config`, back as the `OxyError` it stands for.
    pub(super) fn oxy_error(e: ConfigError) -> OxyError {
        OxyError::from_kind(e.kind(), e.to_string())
    }

    /// A malformed file, as the configuration fault it is.
    pub(super) fn config_fault(message: String) -> ArtifactError {
        ArtifactError::Config(ConfigError::Configuration(message))
    }

    /// `.lift()` on a storage result: [`artifact_error`], short enough
    /// that a `?` call site stays on one line.
    pub(in crate::config) trait Artifact<T> {
        fn lift(self) -> Result<T, ArtifactError>;
    }

    impl<T> Artifact<T> for Result<T, OxyError> {
        fn lift(self) -> Result<T, ArtifactError> {
            self.map_err(artifact_error)
        }
    }
}
mod agent_ref;
mod builder;
mod compiled;
#[cfg(test)]
mod config_error_round_trip_tests;
pub(crate) use oxy_config::constants;
mod context_documents;
mod context_graph;
mod escalate;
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

use oxy_config::validate::ValidationContext;
use std::fs;

use oxy_shared::errors::OxyError;

pub use builder::{ConfigBuilder, OnMissing};
/// Decision models at a revision, read from compiled rows only (never a working copy).
pub use manager::{ConfigManager, DiskSlot, Origin, ReadOnly, ResolveWorkspaceFile, WorkingCopy};
pub use naming::artifact_name;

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

/// Moved to `oxy_config::local_workspace` in depth G5b; re-exported here.
pub use oxy_config::local_workspace::resolve_local_workspace_path;
