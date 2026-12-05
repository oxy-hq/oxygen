//! `Config`'s own helpers: validation against its workspace and model/database
//! lookups. Moved here from `oxy_config_loader::config` in depth G1 (wave G) with the type
//! itself: an inherent impl must live in the type's crate. The file readers
//! that sat here (listing and loading automations and semantic models from a
//! directory) had no callers and went in domain T0's kernel I/O follow-up: a
//! kernel crate does no I/O, and `oxy`'s `ConfigManager` reads the workspace.

use std::io;

use garde::Validate;

use crate::error::ConfigError;
use crate::model::{Config, Database, Model};
use crate::validate::ValidationContext;

impl Config {
    pub fn validate_config(&self) -> anyhow::Result<()> {
        let context = ValidationContext {
            config: self.clone(),
        };
        if let Err(e) = self.validate_with(&context) {
            anyhow::bail!(ConfigError::Configuration(format!(
                "Invalid configuration: {e}"
            )));
        }

        Ok(())
    }

    pub fn default_model(&self) -> Option<String> {
        self.models.first().map(|m| m.name().to_string())
    }

    pub fn find_model(&self, model_name: &str) -> anyhow::Result<Model> {
        self.models
            .iter()
            .find(|m| m.name() == model_name)
            .cloned()
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "Model not found").into())
    }

    pub fn find_database(&self, database_name: &str) -> anyhow::Result<Database> {
        self.databases
            .iter()
            .find(|w| w.name == database_name)
            .cloned()
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::NotFound,
                    format!("Database {database_name} not found"),
                )
                .into()
            })
    }
}
