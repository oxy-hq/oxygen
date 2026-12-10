//! A failed production check of a custom app's build: who is told.
//!
//! Whoever moved production to the checked build, and the org's owners and
//! admins; active accounts only, each once. The check and its follow-up are
//! `oxy-api-custom-apps-build-checks`'; the recipient rule is the notice's
//! own, so it lives here, behind `PlatformNotices::production_check_failed`.

use entity::org_members::OrgRole;
use sea_orm::{DatabaseConnection, DbErr};
use uuid::Uuid;

use super::super::ports::DeliveryQueue;
use super::kinds::PlatformNotice;
use super::people;
use super::send::{PlatformSent, notify};
use oxy_notifications_contracts::platform::FailedProductionCheck;

/// Who a failed production check is for: whoever moved production, and the
/// org's owners and admins; active accounts only, each once.
pub async fn recipients(
    db: &DatabaseConnection,
    org_id: Uuid,
    moved_by: Option<Uuid>,
) -> Result<Vec<Uuid>, DbErr> {
    let mut who = people::active(db, moved_by.into_iter().collect()).await?;
    for officer in people::org_members_from(db, org_id, OrgRole::Admin).await? {
        if !who.contains(&officer) {
            who.push(officer);
        }
    }
    Ok(who)
}

/// Raise the notice for `check`.
pub async fn notify_production_check_failed(
    db: &DatabaseConnection,
    queue: &DeliveryQueue,
    check: FailedProductionCheck,
) -> Result<PlatformSent, DbErr> {
    let notice = PlatformNotice::ProductionCheckFailed {
        org_id: check.org_id,
        workspace_id: check.workspace_id,
        check_id: check.check_id,
    };
    let who = recipients(db, check.org_id, check.moved_by).await?;
    notify(db, queue, &notice, &who).await
}
