//! The per-org react flags (`react_runtime`, `react_memory`), read for this
//! context's workspace.

use sea_orm::EntityTrait;
use uuid::Uuid;

use oxy_feature_flags::{FlagContext, REACT_RUNTIME, is_enabled, is_enabled_for};

use super::OxyProjectContext;

/// Whose flag a context reads: the workspace's org, no org at all, or an org
/// it could not read.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum FlagOrg {
    /// The org the caller named, or the workspace row's.
    Org(Uuid),
    /// The workspace row has no org (a legacy workspace): it gets what every
    /// org no override names gets.
    NoOrg,
    /// The org could not be read: no database to look in, a missing row or a
    /// failed lookup. The reason is logged and every flag reads off, so an
    /// org switched off is never put on by a blip.
    Unknown(String),
}

impl FlagOrg {
    /// The workspace row's org (`Ok(None)`: the row has none), or why it
    /// could not be read.
    fn from_lookup(lookup: Result<Option<Uuid>, String>) -> Self {
        match lookup {
            Ok(Some(org_id)) => FlagOrg::Org(org_id),
            Ok(None) => FlagOrg::NoOrg,
            Err(reason) => FlagOrg::Unknown(reason),
        }
    }

    /// `react_runtime` for this org. React is the default (the flag's
    /// registry default is on), so a workspace with no org follows the
    /// flag's value for everyone else ([`is_enabled`]: the kill switch and a
    /// stored fallthrough still apply); one whose org cannot be read stays on
    /// the FSM.
    fn react_runtime(&self) -> bool {
        match self {
            FlagOrg::Org(org_id) => is_enabled_for(REACT_RUNTIME, &FlagContext::org(*org_id)),
            FlagOrg::NoOrg => is_enabled(REACT_RUNTIME),
            FlagOrg::Unknown(_) => false,
        }
    }
}

impl OxyProjectContext {
    /// Name the workspace's org, for a caller that knows it and attaches no
    /// database: Slack's run context, built from the installation's org. The
    /// per-org flags (`react_runtime`) then read for that org; without it, a
    /// context with no `db` reads every flag off. Nothing else reads it.
    pub fn with_org(mut self, org_id: Uuid) -> Self {
        self.org_id = Some(org_id);
        self
    }

    /// Whether `react_runtime` is on for the workspace's org ([`FlagOrg`]
    /// says how a workspace with no org, or an unreadable one, reads); off,
    /// the run stays on the FSM.
    pub(super) async fn react_runtime_flag(&self) -> bool {
        let workspace_id = self.workspace_manager.workspace_id;
        let org = self.flag_org(workspace_id).await;
        if let FlagOrg::Unknown(reason) = &org {
            tracing::warn!(%workspace_id, reason, flag = REACT_RUNTIME, "no org to read the flag for; it reads off");
        }
        org.react_runtime()
    }

    /// Whether the per-org flag `key` is on for the workspace's org. Fails
    /// closed: a context with no database (and no org named), a workspace
    /// with no org, or a failed lookup reads `false`, with a warning.
    pub(super) async fn org_flag(&self, key: &'static str) -> bool {
        let workspace_id = self.workspace_manager.workspace_id;
        match self.flag_org(workspace_id).await {
            FlagOrg::Org(org_id) => is_enabled_for(key, &FlagContext::org(org_id)),
            other => {
                tracing::warn!(%workspace_id, org = ?other, flag = key, "no org to read the flag for; it reads off");
                false
            }
        }
    }

    /// The org the flags read for: the one the caller named
    /// ([`OxyProjectContext::with_org`]), else the workspace row's.
    async fn flag_org(&self, workspace_id: Uuid) -> FlagOrg {
        if let Some(org_id) = self.org_id {
            return FlagOrg::Org(org_id);
        }
        FlagOrg::from_lookup(self.workspace_org(workspace_id).await)
    }

    async fn workspace_org(&self, workspace_id: Uuid) -> Result<Option<Uuid>, String> {
        let db = self.db.as_deref().ok_or("the context has no database")?;
        let row = entity::workspaces::Entity::find_by_id(workspace_id)
            .one(db)
            .await
            .map_err(|e| format!("workspace lookup failed: {e}"))?
            .ok_or("the workspace row is missing")?;
        Ok(row.org_id)
    }
}

#[cfg(test)]
mod tests {
    use agentic_pipeline::platform::ProjectContext;
    use oxy::adapters::workspace::builder::WorkspaceBuilder;
    use oxy_test_utils::fixtures::TestFixture;

    use super::{FlagOrg, OxyProjectContext};

    /// A context that cannot read its org (here: no database) fails closed,
    /// though react is the default: an org switched off is never put on by a
    /// context that cannot tell which org it is.
    #[tokio::test]
    async fn react_runtime_is_off_when_the_org_cannot_be_read() {
        let fixture = TestFixture::new().expect("tempdir");
        fixture
            .create_file("config.yml", "models: []\ndatabases: []\n")
            .expect("write config.yml");
        let wm = WorkspaceBuilder::new(uuid::Uuid::new_v4())
            .with_working_copy(fixture.path(), None, oxy::config::OnMissing::Fail)
            .await
            .expect("config builder")
            .build()
            .await
            .expect("workspace manager");
        assert!(
            !OxyProjectContext::new(wm, &crate::test_support::host())
                .react_runtime_enabled()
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
            .with_working_copy(fixture.path(), None, oxy::config::OnMissing::Fail)
            .await
            .expect("config builder")
            .build()
            .await
            .expect("workspace manager");
        let org_id = uuid::Uuid::new_v4();
        let named =
            OxyProjectContext::new(wm.clone(), &crate::test_support::host()).with_org(org_id);
        assert_eq!(named.flag_org(workspace_id).await, FlagOrg::Org(org_id));
        let unnamed = OxyProjectContext::new(wm, &crate::test_support::host());
        assert!(matches!(
            unnamed.flag_org(workspace_id).await,
            FlagOrg::Unknown(_)
        ));
    }

    /// A workspace with no org gets what every org no override names gets:
    /// react, the flag's default (this binary never loads the flag cache, so
    /// the registry default is what serves). One whose org cannot be read
    /// stays on the FSM.
    #[test]
    fn a_workspace_with_no_org_runs_react_by_default() {
        assert!(
            FlagOrg::NoOrg.react_runtime(),
            "a workspace with no org runs react by default"
        );
        assert!(!FlagOrg::Unknown("lookup failed".into()).react_runtime());
    }

    /// A workspace row with a null `org_id` is a workspace with no org, not
    /// an unreadable one; a failed lookup is unreadable.
    #[test]
    fn a_null_org_id_is_no_org_and_a_failed_lookup_is_unknown() {
        let org_id = uuid::Uuid::new_v4();
        assert_eq!(FlagOrg::from_lookup(Ok(Some(org_id))), FlagOrg::Org(org_id));
        assert_eq!(FlagOrg::from_lookup(Ok(None)), FlagOrg::NoOrg);
        assert!(matches!(
            FlagOrg::from_lookup(Err("workspace lookup failed".into())),
            FlagOrg::Unknown(_)
        ));
    }
}
