//! `Config`'s own helpers: validation against its workspace, the automation
//! and agent files under a directory, and model/database lookups. Moved here
//! from `oxy::config` in depth G1 (wave G) with the type itself: an inherent
//! impl must live in the type's crate.

use std::io;
use std::path::PathBuf;

use garde::Validate;
use oxy_shared::errors::OxyError;

use crate::model::{Automation, Config, Database, Model, SemanticModels};
use crate::parser::{parse_automation_config, parse_semantic_model_config};
use crate::validate::ValidationContext;

impl Config {
    pub fn validate_config(&self) -> anyhow::Result<()> {
        let context = ValidationContext {
            config: self.clone(),
        };
        if let Err(e) = self.validate_with(&context) {
            anyhow::bail!(OxyError::ConfigurationError(format!(
                "Invalid configuration: {e}"
            )));
        }

        Ok(())
    }

    pub fn validate_workflow(&self, automation: &Automation) -> anyhow::Result<()> {
        let context = ValidationContext {
            config: self.clone(),
        };
        match automation.validate_with(&context) {
            Ok(_) => Ok(()),
            Err(e) => anyhow::bail!(OxyError::ConfigurationError(format!(
                "Invalid automation: {} \n{}",
                automation.name, e
            ))),
        }
    }

    pub fn validate_workflows(&self) -> anyhow::Result<()> {
        for automation_file in self.list_workflows(&self.workspace_path) {
            let automation = self.load_workflow(&automation_file)?;
            self.validate_workflow(&automation)?;
        }
        Ok(())
    }

    fn list_by_sub_extension(&self, dir: &PathBuf, sub_extension: &str) -> Vec<PathBuf> {
        let mut files = Vec::new();

        if let Ok(entries) = std::fs::read_dir(dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    files.extend(self.list_by_sub_extension(&path, sub_extension));
                } else if path.is_file()
                    && path.extension().and_then(|s| s.to_str()) == Some("yml")
                    && path
                        .file_name()
                        .and_then(|s| s.to_str())
                        .map(|s| s.ends_with(format!(".{sub_extension}.yml").as_str()))
                        .unwrap_or(false)
                {
                    files.push(path);
                }
            }
        }

        files
    }

    pub fn list_workflows(&self, dir: &PathBuf) -> Vec<PathBuf> {
        // `.workflow.yml` is not a recognised kind (product-context.md); only
        // `oxyc migrate-automations` reads it, to rename it.
        let mut automations = self.list_by_sub_extension(dir, "procedure");
        automations.extend(self.list_by_sub_extension(dir, "automation"));
        automations
    }

    pub fn list_agentic_agents(&self, dir: &PathBuf) -> Vec<PathBuf> {
        self.list_by_sub_extension(dir, "agentic")
    }

    pub fn load_workflow(&self, automation_path: &PathBuf) -> Result<Automation, OxyError> {
        if !automation_path.exists() {
            return Err(OxyError::ArgumentError(format!(
                "Automation configuration file not found: {automation_path:?}"
            )));
        }

        let automation_name = automation_path.file_stem().unwrap().to_str().unwrap();
        let automation_name = automation_name
            .strip_suffix(".procedure")
            .or_else(|| automation_name.strip_suffix(".automation"))
            .unwrap_or(automation_name);

        let automation_config =
            parse_automation_config(automation_name, &automation_path.to_string_lossy())?;

        Ok(automation_config)
    }

    pub fn load_semantic_model(
        &self,
        semantic_model_path: &PathBuf,
    ) -> anyhow::Result<SemanticModels> {
        if !semantic_model_path.exists() {
            anyhow::bail!(OxyError::ConfigurationError(format!(
                "Semantic model file not found: {semantic_model_path:?}"
            )));
        }

        let semantic_model = parse_semantic_model_config(&semantic_model_path.to_string_lossy())?;

        Ok(semantic_model)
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
