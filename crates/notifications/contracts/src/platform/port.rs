//! The platform notices driver port: how a context outside notifications
//! raises a notice (identity's CLI approval, tenancy's workspace-ready, an
//! anomaly's people, a failed production check) without naming the domain's
//! core. `oxy_notifications::service::NotificationService` is its one
//! implementation, which `oxy-server` builds and hands each caller as a
//! required field.
//!
//! Every recipient rule that is the notice's own lives behind the port: who a
//! ready workspace, a CLI approval or a failed production check tells is
//! decided by notifications, not by the context that raised it.
//!
//! **The database is the caller's**, as with the app send's port: the trait
//! is generic over `Db`, the handle to Oxy's own database the caller already
//! holds, so this crate names no database library and a notice is written
//! exactly where the caller reads. Holders name it as
//! `dyn PlatformNotices<sea_orm::DatabaseConnection>`.

use async_trait::async_trait;
use uuid::Uuid;

use super::kinds::PlatformNotice;

/// What one platform send did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlatformSent {
    /// The send's id; `None` when every recipient had already been told.
    pub id: Option<Uuid>,
    /// People told now.
    pub recipients: usize,
    /// People who already held this notice.
    pub already_told: usize,
}

/// A standing in an org, for [`PlatformNotices::org_members`]: the role and
/// everything above it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OrgStanding {
    Owner,
    Admin,
    Member,
}

/// Why a notice was not written or its people not read: the store's own
/// words.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct NoticeError(pub String);

/// The failed production check a notice is about, for
/// [`PlatformNotices::production_check_failed`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FailedProductionCheck {
    pub org_id: Uuid,
    pub workspace_id: Uuid,
    pub check_id: Uuid,
    /// Whoever moved production to the checked build, when known.
    pub moved_by: Option<Uuid>,
}

/// Raising a platform notice, and the people one is for.
#[async_trait]
pub trait PlatformNotices<Db: Sync>: Send + Sync {
    /// Tell `recipients` about `notice`, each at most once per subject.
    async fn notify(
        &self,
        db: &Db,
        notice: &PlatformNotice,
        recipients: &[Uuid],
    ) -> Result<PlatformSent, NoticeError>;

    /// Active members of `org_id` holding `at_least` or a higher role.
    async fn org_members(
        &self,
        db: &Db,
        org_id: Uuid,
        at_least: OrgStanding,
    ) -> Result<Vec<Uuid>, NoticeError>;

    /// Tell the right people that `workspace_id` is ready. `None` when the
    /// workspace is gone, has no org, or is not ready.
    async fn workspace_ready(
        &self,
        db: &Db,
        workspace_id: Uuid,
    ) -> Result<Option<PlatformSent>, NoticeError>;

    /// Tell `user_id` that a CLI device request names them as its approver.
    /// `None` when they belong to no org.
    async fn cli_approval(
        &self,
        db: &Db,
        user_id: Uuid,
        user_code: &str,
    ) -> Result<Option<PlatformSent>, NoticeError>;

    /// Tell whoever moved production, and the org's owners and admins, that
    /// a production check failed.
    async fn production_check_failed(
        &self,
        db: &Db,
        check: FailedProductionCheck,
    ) -> Result<PlatformSent, NoticeError>;
}

/// A [`PlatformNotices`] that raises nothing and answers every call with a
/// [`NoticeError`]: for a router or executor built where no notice may be
/// raised (a route-table test). Never wired in `oxy-server`.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoPlatformNotices;

impl NoPlatformNotices {
    fn refused() -> NoticeError {
        NoticeError("no platform notices here".to_string())
    }
}

#[async_trait]
impl<Db: Sync> PlatformNotices<Db> for NoPlatformNotices {
    async fn notify(
        &self,
        _: &Db,
        _: &PlatformNotice,
        _: &[Uuid],
    ) -> Result<PlatformSent, NoticeError> {
        Err(Self::refused())
    }

    async fn org_members(&self, _: &Db, _: Uuid, _: OrgStanding) -> Result<Vec<Uuid>, NoticeError> {
        Err(Self::refused())
    }

    async fn workspace_ready(&self, _: &Db, _: Uuid) -> Result<Option<PlatformSent>, NoticeError> {
        Err(Self::refused())
    }

    async fn cli_approval(
        &self,
        _: &Db,
        _: Uuid,
        _: &str,
    ) -> Result<Option<PlatformSent>, NoticeError> {
        Err(Self::refused())
    }

    async fn production_check_failed(
        &self,
        _: &Db,
        _: FailedProductionCheck,
    ) -> Result<PlatformSent, NoticeError> {
        Err(Self::refused())
    }
}
