//! Which custom apps a frontline device may call with its own device token.
//!
//! A bound device (a store till) can trade its kiosk cookie for a
//! fifteen-minute device token (`oxy_authn::frontline_device_token`) and call
//! the functions of an app that declared `"devices": true` — but only of an
//! app an org admin granted **that device** here. A row per (device, app):
//! granting is the admin's act, per device, and nothing grants by default.
//! Both sides cascade, so a deleted app or device leaves no grant behind; a
//! revoked device keeps its rows as history, and its token is dead anyway.
//!
//! Kept apart from `app_members`, the people grants: a device is not a person
//! and must never appear in an app's audience, and replacing an app's access
//! list (which rewrites `app_members`) must not touch a till's grants.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(
                r#"
            CREATE TABLE IF NOT EXISTS org_kiosk_device_apps (
                id          UUID PRIMARY KEY,
                device_id   UUID NOT NULL
                    REFERENCES org_kiosk_devices(id) ON DELETE CASCADE,
                app_id      UUID NOT NULL
                    REFERENCES apps(id) ON DELETE CASCADE,
                granted_by  UUID REFERENCES users(id) ON DELETE SET NULL,
                created_at  TIMESTAMPTZ NOT NULL DEFAULT now()
            );
            CREATE UNIQUE INDEX IF NOT EXISTS org_kiosk_device_apps_pair
                ON org_kiosk_device_apps (device_id, app_id);
            "#,
            )
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared("DROP TABLE IF EXISTS org_kiosk_device_apps;")
            .await?;
        Ok(())
    }
}
