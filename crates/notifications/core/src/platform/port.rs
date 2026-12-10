//! [`NotificationService`]'s implementation of the `PlatformNotices` driver
//! port (`oxy_notifications_contracts::platform::PlatformNotices`), over this
//! module's writes. `oxy-server` builds the service and hands it to each
//! context that raises a platform notice. The database is the caller's, on
//! each call.

use async_trait::async_trait;
use entity::org_members::OrgRole;
use oxy_notifications_contracts::platform::{
    FailedProductionCheck, NoticeError, OrgStanding, PlatformNotices, PlatformSent,
};
use sea_orm::{DatabaseConnection, DbErr};
use uuid::Uuid;

use super::kinds::PlatformNotice;
use crate::service::NotificationService;

fn failed(e: DbErr) -> NoticeError {
    NoticeError(e.to_string())
}

fn role(standing: OrgStanding) -> OrgRole {
    match standing {
        OrgStanding::Owner => OrgRole::Owner,
        OrgStanding::Admin => OrgRole::Admin,
        OrgStanding::Member => OrgRole::Member,
    }
}

#[async_trait]
impl PlatformNotices<DatabaseConnection> for NotificationService {
    async fn notify(
        &self,
        db: &DatabaseConnection,
        notice: &PlatformNotice,
        recipients: &[Uuid],
    ) -> Result<PlatformSent, NoticeError> {
        super::send::notify(db, self.queue(), notice, recipients)
            .await
            .map_err(failed)
    }

    async fn org_members(
        &self,
        db: &DatabaseConnection,
        org_id: Uuid,
        at_least: OrgStanding,
    ) -> Result<Vec<Uuid>, NoticeError> {
        super::people::org_members_from(db, org_id, role(at_least))
            .await
            .map_err(failed)
    }

    async fn workspace_ready(
        &self,
        db: &DatabaseConnection,
        workspace_id: Uuid,
    ) -> Result<Option<PlatformSent>, NoticeError> {
        super::workspace_ready::notify_workspace_ready(db, self.queue(), workspace_id)
            .await
            .map_err(failed)
    }

    async fn cli_approval(
        &self,
        db: &DatabaseConnection,
        user_id: Uuid,
        user_code: &str,
    ) -> Result<Option<PlatformSent>, NoticeError> {
        super::cli_approval::notify_cli_approval(db, self.queue(), user_id, user_code)
            .await
            .map_err(failed)
    }

    async fn production_check_failed(
        &self,
        db: &DatabaseConnection,
        check: FailedProductionCheck,
    ) -> Result<PlatformSent, NoticeError> {
        super::production_check::notify_production_check_failed(db, self.queue(), check)
            .await
            .map_err(failed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_standing_is_the_org_role_of_the_same_name() {
        assert_eq!(role(OrgStanding::Owner), OrgRole::Owner);
        assert_eq!(role(OrgStanding::Admin), OrgRole::Admin);
        assert_eq!(role(OrgStanding::Member), OrgRole::Member);
    }
}
