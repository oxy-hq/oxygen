//! `m20260530_000004_seal_device_secrets`: seals every existing
//! `device_registry.device_secret` at rest, through the kernel sealing port
//! (`crate::secrets`), and fails closed when none is installed.

use oxy_shared::errors::OxyError;
use sea_orm_migration::prelude::*;

/// Seals every existing `device_registry.device_secret` row at rest.
///
/// The column type stays `BYTEA`; the contents go from raw 32-byte
/// secrets to `[version_byte, nonce, ciphertext]` envelopes (see
/// `crate::secrets`). Service-layer reads added in the same change
/// expect every row to be sealed, so this migration must complete
/// before the new binary serves traffic.
///
/// Idempotent: rows that already start with the seal version byte
/// are left alone, so a partially-applied migration can be retried.
///
/// Operates row-by-row via the raw `query_one` API rather than
/// SeaORM entities so it doesn't depend on the entity layer matching
/// the schema at this migration version.
pub(super) struct SealDeviceSecrets;

impl MigrationName for SealDeviceSecrets {
    fn name(&self) -> &str {
        "m20260530_000004_seal_device_secrets"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for SealDeviceSecrets {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        use sea_orm::Statement;
        let db = manager.get_connection();
        let backend = db.get_database_backend();

        // Pull every device + secret. Small table — the entire
        // device_registry is bounded by "all devices we've ever
        // manufactured," so an in-memory pass is fine.
        let rows = db
            .query_all_raw(Statement::from_string(
                backend,
                "SELECT device_id, device_secret FROM device_registry".to_string(),
            ))
            .await?;

        let mut secrets = Vec::with_capacity(rows.len());
        for row in rows {
            let device_id: uuid::Uuid = row.try_get("", "device_id")?;
            let secret: Vec<u8> = row.try_get("", "device_secret")?;
            secrets.push((device_id, secret));
        }

        // Seal every row before writing any: with no sealing port installed
        // the first seal fails and the migration stops with nothing written,
        // never a plaintext row left behind or a half-sealed table.
        let port = ::entity::platform_db::InstalledPlatformDb::<OxyError>::default();
        for (device_id, sealed) in seal_unsealed_device_secrets(&port, secrets)? {
            db.execute_raw(Statement::from_sql_and_values(
                backend,
                "UPDATE device_registry SET device_secret = $1 WHERE device_id = $2",
                vec![sealed.into(), device_id.into()],
            ))
            .await?;
        }
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        use sea_orm::Statement;
        let db = manager.get_connection();
        let backend = db.get_database_backend();
        let rows = db
            .query_all_raw(Statement::from_string(
                backend,
                "SELECT device_id, device_secret FROM device_registry".to_string(),
            ))
            .await?;

        for row in rows {
            let device_id: uuid::Uuid = row.try_get("", "device_id")?;
            let secret: Vec<u8> = row.try_get("", "device_secret")?;
            if !crate::secrets::looks_sealed(&secret) {
                continue;
            }
            let opened = crate::secrets::open(device_id, &secret)
                .map_err(|e| DbErr::Custom(format!("open device_secret for {device_id}: {e}")))?;
            db.execute_raw(Statement::from_sql_and_values(
                backend,
                "UPDATE device_registry SET device_secret = $1 WHERE device_id = $2",
                vec![opened.into(), device_id.into()],
            ))
            .await?;
        }
        Ok(())
    }
}

/// The writes [`SealDeviceSecrets`] makes: each `(device_id, secret)` not
/// yet sealed, sealed through `port`. Rows already sealed are skipped, so a
/// partial replay is safe. All or nothing: the first seal that fails (no port
/// installed, no master key) is the error, and no write is returned.
fn seal_unsealed_device_secrets(
    port: &dyn ::entity::platform_db::PlatformDb<Error = OxyError>,
    secrets: Vec<(uuid::Uuid, Vec<u8>)>,
) -> Result<Vec<(uuid::Uuid, Vec<u8>)>, DbErr> {
    secrets
        .into_iter()
        .filter(|(_, secret)| !crate::secrets::looks_sealed(secret))
        .map(|(device_id, secret)| {
            crate::secrets::seal_with(port, device_id, &secret)
                .map(|sealed| (device_id, sealed))
                .map_err(|e| {
                    DbErr::Custom(format!(
                        "seal device_secret for {device_id}: {e}. Nothing was written: the \
                         sealing port must be installed (oxy_platform::ProcessPlatformDb::install) \
                         before the cameras migrations run"
                    ))
                })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use ::entity::platform_db::{ConnectFuture, InstalledPlatformDb, PlatformDb};

    /// Seals by prefixing `S`, so a test can see which rows it sealed.
    struct Marking;

    impl PlatformDb for Marking {
        type Error = OxyError;

        fn connect(&self) -> ConnectFuture<'_, OxyError> {
            Box::pin(async { Err(OxyError::RuntimeError("no database".into())) })
        }

        fn master_key_text_for_signing(&self) -> Option<String> {
            None
        }

        fn seal(&self, plaintext: &[u8]) -> Result<Vec<u8>, OxyError> {
            Ok([b"S".as_slice(), plaintext].concat())
        }

        fn open(&self, sealed: &[u8]) -> Result<Vec<u8>, OxyError> {
            Ok(sealed[1..].to_vec())
        }

        fn seal_bound(&self, plaintext: &[u8], _aad: &[u8]) -> Result<Vec<u8>, OxyError> {
            self.seal(plaintext)
        }

        fn open_bound(&self, sealed: &[u8], _aad: &[u8]) -> Result<Vec<u8>, OxyError> {
            self.open(sealed)
        }
    }

    fn id(n: u128) -> uuid::Uuid {
        uuid::Uuid::from_u128(n)
    }

    /// The fail-closed case: with no sealing port installed, the migration's
    /// plan is an error naming the missing port, and there is no write to
    /// make, so the unsealed row stays exactly as it was. `up` issues an
    /// `UPDATE` only for what this returns, after it returns `Ok`.
    #[test]
    fn with_no_port_installed_it_errors_and_writes_nothing() {
        let rows = vec![(id(1), b"raw-device-secret".to_vec())];
        let err = seal_unsealed_device_secrets(&InstalledPlatformDb::<OxyError>::default(), rows)
            .expect_err("nothing is installed, so nothing may be sealed or written");
        let msg = err.to_string();
        assert!(msg.contains("no platform database port"), "{msg}");
        assert!(msg.contains("Nothing was written"), "{msg}");
    }

    /// Rows already sealed are skipped (a partial replay is safe); every
    /// other row is sealed through the port.
    #[test]
    fn seals_only_the_rows_not_yet_sealed() {
        let already = crate::secrets::seal_with(&Marking, id(2), b"done").unwrap();
        let rows = vec![(id(1), b"raw".to_vec()), (id(2), already)];
        let writes = seal_unsealed_device_secrets(&Marking, rows).unwrap();
        assert_eq!(writes.len(), 1, "{writes:?}");
        assert_eq!(writes[0].0, id(1));
        assert_eq!(
            crate::secrets::open_with(&Marking, id(1), &writes[0].1).unwrap(),
            b"raw"
        );
    }
}
