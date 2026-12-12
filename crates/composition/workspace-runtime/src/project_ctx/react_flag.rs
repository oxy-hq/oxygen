//! The per-org react flags (`react_runtime`, `react_memory`), read for this
//! context's workspace through the host's feature-flags port (domain K7).

use sea_orm::{DatabaseConnection, EntityTrait};
use uuid::Uuid;

use oxy_shared::feature_flags::{FeatureFlags, FlagScope, REACT_RUNTIME};

use super::OxyProjectContext;

/// Whose flag a context reads: the workspace's org, no org at all, or an org
/// it could not read.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum FlagOrg {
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

    /// `react_runtime` for this org, asked of `flags`. React is the default
    /// (the flag's registry default is on), so a workspace with no org
    /// follows the flag's value for everyone else ([`FlagScope::Global`]: the
    /// kill switch and a stored fallthrough still apply); one whose org cannot
    /// be read stays on the FSM, without asking.
    pub(crate) fn react_runtime(&self, flags: &dyn FeatureFlags) -> bool {
        match self {
            FlagOrg::Org(org_id) => flags.enabled(REACT_RUNTIME, FlagScope::Org(*org_id)),
            FlagOrg::NoOrg => flags.enabled(REACT_RUNTIME, FlagScope::Global),
            FlagOrg::Unknown(_) => false,
        }
    }
}

/// `react_runtime` for `workspace_id`'s org, looked up in `db` with the
/// same rules as an [`OxyProjectContext`] that names no org ([`FlagOrg`]):
/// no database, a missing row or a failed lookup reads off, with a warning.
/// The workspace-preview platform reads its flag here, so a staff dry run
/// follows the previewed org's flag as a served chat does.
pub(crate) async fn react_runtime_for(
    flags: &dyn FeatureFlags,
    db: Option<&DatabaseConnection>,
    workspace_id: Uuid,
) -> bool {
    let lookup = match db {
        Some(db) => workspace_org(db, workspace_id).await,
        None => Err("the context has no database".to_string()),
    };
    let org = FlagOrg::from_lookup(lookup);
    if let FlagOrg::Unknown(reason) = &org {
        tracing::warn!(%workspace_id, reason, flag = REACT_RUNTIME, "no org to read the flag for; it reads off");
    }
    org.react_runtime(flags)
}

/// The workspace row's `org_id` (`Ok(None)`: the row has none).
async fn workspace_org(
    db: &DatabaseConnection,
    workspace_id: Uuid,
) -> Result<Option<Uuid>, String> {
    let row = entity::workspaces::Entity::find_by_id(workspace_id)
        .one(db)
        .await
        .map_err(|e| format!("workspace lookup failed: {e}"))?
        .ok_or("the workspace row is missing")?;
    Ok(row.org_id)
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
        let workspace_id = self.workspace_manager.workspace_id();
        let org = self.flag_org(workspace_id).await;
        if let FlagOrg::Unknown(reason) = &org {
            tracing::warn!(%workspace_id, reason, flag = REACT_RUNTIME, "no org to read the flag for; it reads off");
        }
        org.react_runtime(self.host.feature_flags())
    }

    /// Whether the per-org flag `key` is on for the workspace's org. Fails
    /// closed: a context with no database (and no org named), a workspace
    /// with no org, or a failed lookup reads `false`, with a warning.
    pub(super) async fn org_flag(&self, key: &'static str) -> bool {
        let workspace_id = self.workspace_manager.workspace_id();
        match self.flag_org(workspace_id).await {
            FlagOrg::Org(org_id) => self
                .host
                .feature_flags()
                .enabled(key, FlagScope::Org(org_id)),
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
        let lookup = match self.db.as_deref() {
            Some(db) => workspace_org(db, workspace_id).await,
            None => Err("the context has no database".to_string()),
        };
        FlagOrg::from_lookup(lookup)
    }
}

#[cfg(test)]
mod tests {
    use agentic_pipeline::platform::ProjectContext;
    use oxy_config_loader::adapters::workspace::builder::WorkspaceBuilder;
    use oxy_test_utils::fixtures::TestFixture;

    use oxy_shared::feature_flags::{FeatureFlags, FlagScope, REACT_RUNTIME};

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
        assert_eq!(named.flag_org(workspace_id).await, FlagOrg::Org(org_id));
        let unnamed = OxyProjectContext::new(wm, &crate::test_support::host());
        assert!(matches!(
            unnamed.flag_org(workspace_id).await,
            FlagOrg::Unknown(_)
        ));
    }

    /// The lookup the workspace-preview platform reads its flag through
    /// fails closed the same way: with no database to read the org in, off,
    /// even over a port that says on for everything.
    #[tokio::test]
    async fn the_shared_lookup_reads_off_with_no_database() {
        let flags = FakeFlags::default();
        assert!(!super::react_runtime_for(&flags, None, uuid::Uuid::new_v4()).await);
        assert!(flags.asked().is_empty(), "an unreadable org asks nothing");
    }

    /// A workspace with no org gets what every org no override names gets:
    /// react, the flag's default (this binary never loads the flag cache, so
    /// the registry default is what serves). One whose org cannot be read
    /// stays on the FSM.
    #[test]
    fn a_workspace_with_no_org_runs_react_by_default() {
        let flags = crate::workspace_ports::feature_flags();
        assert!(
            FlagOrg::NoOrg.react_runtime(flags),
            "a workspace with no org runs react by default"
        );
        assert!(!FlagOrg::Unknown("lookup failed".into()).react_runtime(flags));
    }

    /// A port that says on for every flag and records what it was asked.
    #[derive(Default)]
    struct FakeFlags {
        asked: std::sync::Mutex<Vec<(&'static str, FlagScope)>>,
    }

    impl FakeFlags {
        fn asked(&self) -> Vec<(&'static str, FlagScope)> {
            self.asked.lock().unwrap().clone()
        }
    }

    impl FeatureFlags for FakeFlags {
        fn enabled(&self, key: &'static str, scope: FlagScope) -> bool {
            self.asked.lock().unwrap().push((key, scope));
            true
        }

        fn rollout_on(&self, _flag: &'static str) -> bool {
            unreachable!("the react flags are not rollout gates")
        }
    }

    /// The decision is made against the port it is handed: an org asks for
    /// that org, a workspace with no org asks globally, and one whose org
    /// cannot be read is off without asking, though the port says on.
    #[test]
    fn each_org_kind_asks_the_port_for_its_own_scope() {
        let org_id = uuid::Uuid::new_v4();
        let flags = FakeFlags::default();
        assert!(FlagOrg::Org(org_id).react_runtime(&flags));
        assert!(FlagOrg::NoOrg.react_runtime(&flags));
        assert!(!FlagOrg::Unknown("lookup failed".into()).react_runtime(&flags));
        assert_eq!(
            flags.asked(),
            vec![
                (REACT_RUNTIME, FlagScope::Org(org_id)),
                (REACT_RUNTIME, FlagScope::Global),
            ]
        );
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
