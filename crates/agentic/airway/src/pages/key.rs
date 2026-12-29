//! How a manifest pipeline and its resources are named (pipelines design
//! §5.5, §10).
//!
//! - **State rows**: one `airway_workspace_pipeline_state` row per resource,
//!   `pipeline_name = "app:<app_id>/<env>/<pipeline>/<resource>"`, in the
//!   app's workspace. A `.airway.yml` name may not start with `app:`
//!   (`oxy_config::airway_spec::APP_PIPELINE_NAME_PREFIX`), so the old
//!   runner's rows and these never meet.
//! - **The pipeline key** `<app_id>/<env>/<pipeline>`, which the page ledger's
//!   `load_id` is derived from (airway's `page_load_id`). Unique across the
//!   host: an app id is, an environment name and a pipeline name carry no
//!   `/`.

use uuid::Uuid;

/// The prefix of every page-path state row's `pipeline_name`.
pub const APP_PIPELINE_PREFIX: &str = agentic_core::pipeline_task::APP_PIPELINE_STATE_PREFIX;

/// One pipeline of one app environment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PipelineRef {
    pub app_id: Uuid,
    /// The `app_environments.name`: `production`, `staging`, `dev-<handle>`.
    pub env: String,
    pub pipeline: String,
}

impl PipelineRef {
    pub fn new(app_id: Uuid, env: impl Into<String>, pipeline: impl Into<String>) -> Self {
        Self {
            app_id,
            env: env.into(),
            pipeline: pipeline.into(),
        }
    }

    /// `<app_id>/<env>/<pipeline>`: what the page ledger's `load_id` is keyed
    /// by.
    pub fn pipeline_key(&self) -> String {
        agentic_core::pipeline_task::pipeline_key(self.app_id, &self.env, &self.pipeline)
    }

    /// `app:<app_id>/<env>/<pipeline>/<resource>`: the resource's state row.
    pub fn resource_state_name(&self, resource: &str) -> String {
        agentic_core::pipeline_task::resource_state_name(
            self.app_id,
            &self.env,
            &self.pipeline,
            resource,
        )
    }

    /// `<app_id>/<env>`: the runs' `agentic_runs.app_scope`.
    pub fn app_scope(&self) -> String {
        format!("{}/{}", self.app_id, self.env)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gh() -> PipelineRef {
        PipelineRef::new(Uuid::nil(), "production", "github")
    }

    #[test]
    fn the_names_are_built_from_the_ids() {
        let p = gh();
        assert_eq!(
            p.pipeline_key(),
            "00000000-0000-0000-0000-000000000000/production/github"
        );
        assert_eq!(
            p.resource_state_name("issues"),
            "app:00000000-0000-0000-0000-000000000000/production/github/issues"
        );
        assert_eq!(
            p.app_scope(),
            "00000000-0000-0000-0000-000000000000/production"
        );
    }

    /// The kernel refuses a `.airway.yml` name with this prefix; the two must
    /// stay one string, or a YAML pipeline could name an app's state row.
    #[test]
    fn the_prefix_is_the_one_airway_yml_refuses() {
        assert_eq!(
            APP_PIPELINE_PREFIX,
            oxy_config::airway_spec::APP_PIPELINE_NAME_PREFIX
        );
        let spec = format!(
            "name: \"{}\"\nsource:\n  kind: memory\ndestination:\n  kind: memory\n",
            gh().resource_state_name("issues")
        );
        assert!(crate::config::AirwayPipelineSpec::from_yaml_str(&spec).is_err());
    }

    /// Two environments, or two pipelines, never share a row or a ledger key.
    #[test]
    fn environments_and_pipelines_do_not_share_names() {
        let prod = gh();
        let staging = PipelineRef::new(Uuid::nil(), "staging", "github");
        let slack = PipelineRef::new(Uuid::nil(), "production", "slack");
        assert_ne!(prod.pipeline_key(), staging.pipeline_key());
        assert_ne!(prod.pipeline_key(), slack.pipeline_key());
        assert_ne!(
            prod.resource_state_name("issues"),
            staging.resource_state_name("issues")
        );
    }
}
