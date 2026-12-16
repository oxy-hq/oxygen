//! A key held on the device: what a frontline device must prove before it is
//! given a device token (`internal-docs/proposals/edge-authorization.md`, P1).
//!
//! **On the device row.** At bind (and at a re-enrol bind) a native client
//! sends the public half of an ECDSA P-256 key it generated in hardware
//! (Android Keystore). The row keeps it as `public_key` (base64url of the
//! DER `SubjectPublicKeyInfo`, no padding), with `key_id` (base64url of the
//! SHA-256 of those DER bytes), `key_alg` (`ES256`) and `key_bound_at`. A
//! re-enrol bind replaces all four in the UPDATE that rotates the secret, and
//! a bind that sends no key clears them. A row has a whole key or none: the
//! bind's UPDATE (`frontline_device_proof::bind_update`) writes the four
//! together, and the mint treats a row without all four as keyless.
//!
//! **No CHECK yet.** A `CHECK` holding the four together is a constraint added
//! to a table the previous deploy writes, which the additive-migration guard
//! refuses (`internal-docs/deploy-pipeline.md`, "Migrations are additive").
//! Every write of that deploy would satisfy it (it never names these columns),
//! but the guard has no declaration for that, so the rule is held in code here
//! and the CHECK comes in a later migration, once this deploy is the one prod
//! runs.
//!
//! **Single-use nonces.** `POST /api/frontline/device/token` takes a signature
//! over the method, path, device id, a timestamp and a nonce. The nonce is
//! written here once per device; a second insert of the same pair conflicts,
//! and that is the replay refusal. Rows older than the replay window can never
//! match again and are deleted as the device mints. Both cascade with the
//! device row.
//!
//! No backfill: every row bound before this has no key, and gets no device
//! token until it is re-enrolled from a client that sends one. Its roster and
//! PIN sign-in are unchanged.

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
            ALTER TABLE org_kiosk_devices
                ADD COLUMN IF NOT EXISTS public_key   TEXT,
                ADD COLUMN IF NOT EXISTS key_id       TEXT,
                ADD COLUMN IF NOT EXISTS key_alg      TEXT,
                ADD COLUMN IF NOT EXISTS key_bound_at TIMESTAMPTZ;
            CREATE TABLE IF NOT EXISTS org_kiosk_device_nonces (
                device_id  UUID NOT NULL
                    REFERENCES org_kiosk_devices(id) ON DELETE CASCADE,
                nonce      TEXT NOT NULL,
                seen_at    TIMESTAMPTZ NOT NULL DEFAULT now(),
                PRIMARY KEY (device_id, nonce)
            );
            CREATE INDEX IF NOT EXISTS org_kiosk_device_nonces_seen
                ON org_kiosk_device_nonces (device_id, seen_at);
            "#,
            )
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(
                r#"
            DROP TABLE IF EXISTS org_kiosk_device_nonces;
            ALTER TABLE org_kiosk_devices
                DROP COLUMN IF EXISTS key_bound_at,
                DROP COLUMN IF EXISTS key_alg,
                DROP COLUMN IF EXISTS key_id,
                DROP COLUMN IF EXISTS public_key;
            "#,
            )
            .await?;
        Ok(())
    }
}
