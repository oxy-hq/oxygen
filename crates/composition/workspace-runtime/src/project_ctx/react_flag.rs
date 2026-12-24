//! The per-org react flag (`react_memory`), read for this
//! context's workspace through the host's feature-flags port (domain K7).

use sea_orm::{DatabaseConnection, EntityTrait};
use uuid::Uuid;

use oxy_shared::feature_flags::FlagScope;

use super::OxyProjectContext;

/// The workspace row's `org_id`, or why there is none to read.
async fn workspace_org(db: &DatabaseConnection, workspace_id: Uuid) -> Result<Uuid, String> {
    let row = entity::workspaces::Entity::find_by_id(workspace_id)
        .one(db)
        .await
        .map_err(|e| format!("workspace lookup failed: {e}"))?
        .ok_or("the workspace row is missing")?;
    row.org_id
        .ok_or_else(|| "the workspace has no org".to_string())
}

impl OxyProjectContext {
    /// Name the workspace's org, for a caller that knows it and attaches no
    /// database: Slack's run context, built from the installation's org. The
    /// per-org flags then read for that org; without it, a
    /// context with no `db` reads every flag off. Nothing else reads it.
    pub fn with_org(mut self, org_id: Uuid) -> Self {
        self.org_id = Some(org_id);
        self
    }

    /// Whether the per-org flag `key` is on for the workspace's org. Fails
    /// closed: a context with no database (and no org named), a workspace
    /// with no org, or a failed lookup reads `false`, with a warning.
    pub(super) async fn org_flag(&self, key: &'static str) -> bool {
        let workspace_id = self.workspace_manager.workspace_id();
        match self.flag_org(workspace_id).await {
            Ok(org_id) => self
                .host
                .feature_flags()
                .enabled(key, FlagScope::Org(org_id)),
            Err(reason) => {
                tracing::warn!(%workspace_id, reason, flag = key, "no org to read the flag for; it reads off");
                false
            }
        }
    }

    /// The org the flags read for: the one the caller named
    /// ([`OxyProjectContext::with_org`]), else the workspace row's.
    async fn flag_org(&self, workspace_id: Uuid) -> Result<Uuid, String> {
        if let Some(org_id) = self.org_id {
            return Ok(org_id);
        }
        match self.db.as_deref() {
            Some(db) => workspace_org(db, workspace_id).await,
            None => Err("the context has no database".to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use agentic_pipeline::platform::ProjectContext;
    use oxy_config_loader::adapters::workspace::builder::WorkspaceBuilder;
    use oxy_test_utils::fixtures::TestFixture;

    use super::OxyProjectContext;

    /// A context that cannot read its org (here: no database) fails closed.
    #[tokio::test]
    async fn react_memory_is_off_when_the_org_cannot_be_read() {
        let fixture = TestFixture::new().expect("tempdir");
        fixture
            .create_file("config.yml", "models: []\ndatabases: []\n")
            .expect("write config.yml");
        let wm = WorkspaceBuilder::new(uuid::Uuid::new_v4())
            .with_working_copy(
                fixture.path(),
                None,
                oxy_config_loader::config::OnMissing::Fail,
            )
            .await
            .expect("config builder")
            .build()
            .await
            .expect("workspace manager");
        assert!(
            !OxyProjectContext::new(wm, &crate::test_support::host())
                .react_memory_enabled()
                .await
        );
    }

    /// A context that names its org (Slack's) reads the flags for that org
    /// without a database; one that does not still needs the lookup.
    #[tokio::test]
    async fn a_named_org_needs_no_database() {
        let fixture = TestFixture::new().expect("tempdir");
        fixture
            .create_file("config.yml", "models: []\ndatabases: []\n")
            .expect("write config.yml");
        let workspace_id = uuid::Uuid::new_v4();
        let wm = WorkspaceBuilder::new(workspace_id)
            .with_working_copy(
                fixture.path(),
                None,
                oxy_config_loader::config::OnMissing::Fail,
            )
            .await
            .expect("config builder")
            .build()
            .await
            .expect("workspace manager");
        let org_id = uuid::Uuid::new_v4();
        let named =
            OxyProjectContext::new(wm.clone(), &crate::test_support::host()).with_org(org_id);
        assert_eq!(named.flag_org(workspace_id).await, Ok(org_id));
        let unnamed = OxyProjectContext::new(wm, &crate::test_support::host());
        assert!(unnamed.flag_org(workspace_id).await.is_err());
    }
}
