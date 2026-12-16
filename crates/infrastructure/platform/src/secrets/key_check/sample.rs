//! The sealed values already in the database, tried on a key: what the first
//! boot looks at before it records a check value.

use sea_orm::{ConnectionTrait, DatabaseBackend, QueryResult, Statement};
use uuid::Uuid;

use super::db_error;
use crate::secrets::{binding, envelope};

/// How many values of each kind the first boot tries, newest first. Opening one
/// is microseconds; the tables are small.
pub const SAMPLE_PER_KIND: u32 = 500;
/// How many ids of values that do not open are kept per kind, for the log.
const FAILED_IDS_KEPT: usize = 20;

/// How a sealed column stores its bytes.
#[derive(Clone, Copy, Debug)]
pub(super) enum Encoding {
    /// `nonce || ciphertext` as `BYTEA` ([`envelope::seal`]).
    Envelope,
    /// A workspace secret, `TEXT`: the envelope in base64, bound to its
    /// project and name when it starts `v2:` (`binding`). The row also
    /// selects `scope` (the project id) and `name`.
    WorkspaceSecret,
    /// An org secret, `BYTEA`: the envelope, bound to its org and name when its
    /// `key_version` is 2 (`binding`). The row also selects `key_version`,
    /// `scope` (the org id) and `name`.
    OrgSecret,
    /// One version byte (`0x01`), then the envelope (`oxy_cameras::secrets`).
    VersionedEnvelope,
}

/// One kind of sealed value to try the key on.
struct Source {
    /// Named in the refusal and in the log.
    what: &'static str,
    table: &'static str,
    /// Selects `id` (as text) and the value `v`, newest first, ending in
    /// `LIMIT` (the bound is appended).
    sql: &'static str,
    encoding: Encoding,
}

/// Every table in this database that holds values sealed with the master key.
/// A table that does not exist (its migrator never ran here) is skipped.
const SOURCES: &[Source] = &[
    Source {
        what: "org secrets (org_secrets.ciphertext)",
        table: "org_secrets",
        sql: "SELECT id::text AS id, ciphertext AS v, key_version, org_id::text AS scope, name \
              FROM org_secrets ORDER BY updated_at DESC LIMIT",
        encoding: Encoding::OrgSecret,
    },
    Source {
        what: "workspace secrets (secrets.encrypted_value)",
        table: "secrets",
        sql: "SELECT id::text AS id, encrypted_value AS v, project_id::text AS scope, name \
              FROM secrets ORDER BY updated_at DESC LIMIT",
        encoding: Encoding::WorkspaceSecret,
    },
    Source {
        what: "Airhouse service-account bearers (airhouse_tenants.bearer_ciphertext)",
        table: "airhouse_tenants",
        sql: "SELECT id::text AS id, bearer_ciphertext AS v FROM airhouse_tenants \
              WHERE bearer_ciphertext IS NOT NULL \
              ORDER BY COALESCE(sa_rotated_at, sa_created_at, created_at) DESC LIMIT",
        encoding: Encoding::Envelope,
    },
    Source {
        what: "OLTP owner passwords (oltp_tenants.owner_password_ciphertext)",
        table: "oltp_tenants",
        sql: "SELECT id::text AS id, owner_password_ciphertext AS v FROM oltp_tenants \
              WHERE owner_password_ciphertext IS NOT NULL ORDER BY updated_at DESC LIMIT",
        encoding: Encoding::Envelope,
    },
    Source {
        what: "camera device secrets (device_registry.device_secret)",
        table: "device_registry",
        // Rows the sealing migration has not reached are plaintext; only a
        // row with the version byte is a sealed value.
        sql: "SELECT device_id::text AS id, device_secret AS v FROM device_registry \
              WHERE substring(device_secret from 1 for 1) = '\\x01'::bytea \
              ORDER BY manufactured_at DESC LIMIT",
        encoding: Encoding::VersionedEnvelope,
    },
];

/// The existing sealed values of one kind the key was tried on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sample {
    pub what: &'static str,
    pub opened: u32,
    pub tried: u32,
    /// Ids of rows that did not open, up to [`FAILED_IDS_KEPT`].
    pub failed_ids: Vec<String>,
}

/// One sealed value as its row stores it, with what a bound value is bound to.
#[derive(Clone, Debug, Default)]
pub(super) struct Sealed {
    pub value: Vec<u8>,
    /// The tenant the row belongs to (a project or an org), for a bound value.
    pub scope: Option<Uuid>,
    pub name: Option<String>,
    /// `org_secrets.key_version`.
    pub version: Option<i16>,
}

pub(super) fn opens(key: &[u8; 32], encoding: Encoding, sealed: &Sealed) -> bool {
    let value = &sealed.value;
    let scope = sealed.scope.unwrap_or_default();
    let name = sealed.name.as_deref().unwrap_or_default();
    match encoding {
        Encoding::Envelope => envelope::open_with_key(key, value).is_ok(),
        Encoding::WorkspaceSecret => std::str::from_utf8(value)
            .is_ok_and(|text| binding::open_workspace_secret(key, scope, name, text).is_ok()),
        Encoding::OrgSecret => sealed.version.is_some_and(|version| {
            binding::open_org_secret(key, version, scope, name, value).is_ok()
        }),
        Encoding::VersionedEnvelope => match value.split_first() {
            Some((1, rest)) => envelope::open_with_key(key, rest).is_ok(),
            _ => false,
        },
    }
}

/// Reads one row of a [`Source`] query into what [`opens`] takes.
fn read_row(row: &QueryResult, encoding: Encoding) -> Result<Sealed, sea_orm::DbErr> {
    let value = match encoding {
        Encoding::WorkspaceSecret => row.try_get::<String>("", "v")?.into_bytes(),
        _ => row.try_get::<Vec<u8>>("", "v")?,
    };
    let bound = matches!(encoding, Encoding::WorkspaceSecret | Encoding::OrgSecret);
    if !bound {
        return Ok(Sealed {
            value,
            ..Sealed::default()
        });
    }
    let scope: String = row.try_get("", "scope")?;
    Ok(Sealed {
        value,
        scope: Uuid::parse_str(&scope).ok(),
        name: Some(row.try_get("", "name")?),
        version: match encoding {
            Encoding::OrgSecret => Some(row.try_get("", "key_version")?),
            _ => None,
        },
    })
}

async fn table_exists<C: ConnectionTrait>(db: &C, table: &str) -> Result<bool, String> {
    let row = db
        .query_one_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "SELECT to_regclass($1) IS NOT NULL AS present",
            [table.into()],
        ))
        .await
        .map_err(|e| db_error(table, e))?;
    match row {
        Some(r) => r
            .try_get::<bool>("", "present")
            .map_err(|e| db_error(table, e)),
        None => Ok(false),
    }
}

async fn sample_one<C: ConnectionTrait>(
    db: &C,
    key: &[u8; 32],
    source: &Source,
) -> Result<Sample, String> {
    let rows = db
        .query_all_raw(Statement::from_string(
            DatabaseBackend::Postgres,
            format!("{} {SAMPLE_PER_KIND}", source.sql),
        ))
        .await
        .map_err(|e| db_error(source.table, e))?;
    let mut sample = Sample {
        what: source.what,
        opened: 0,
        tried: 0,
        failed_ids: Vec::new(),
    };
    for row in rows {
        let id: String = row
            .try_get("", "id")
            .map_err(|e| db_error(source.table, e))?;
        let sealed = read_row(&row, source.encoding).map_err(|e| db_error(source.table, e))?;
        sample.tried += 1;
        if opens(key, source.encoding, &sealed) {
            sample.opened += 1;
        } else if sample.failed_ids.len() < FAILED_IDS_KEPT {
            sample.failed_ids.push(id);
        }
    }
    Ok(sample)
}

/// Up to [`SAMPLE_PER_KIND`] values of each kind this database has, newest
/// first, each tried on `key`. A kind with no values is left out.
pub async fn sample_existing<C: ConnectionTrait>(
    db: &C,
    key: &[u8; 32],
) -> Result<Vec<Sample>, String> {
    let mut samples = Vec::new();
    for source in SOURCES {
        if !table_exists(db, source.table).await? {
            continue;
        }
        let sample = sample_one(db, key, source).await?;
        if sample.tried > 0 {
            samples.push(sample);
        }
    }
    Ok(samples)
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::{Engine as _, engine::general_purpose};

    fn plain(value: Vec<u8>) -> Sealed {
        Sealed {
            value,
            ..Sealed::default()
        }
    }

    #[test]
    fn each_encoding_opens_only_under_its_own_key() {
        let (key, other) = ([7u8; 32], [8u8; 32]);
        let blob = envelope::seal_with_key(&key, b"value").unwrap();
        let b64 = general_purpose::STANDARD.encode(&blob).into_bytes();
        let mut versioned = vec![1u8];
        versioned.extend_from_slice(&blob);
        let org_v1 = Sealed {
            version: Some(1),
            ..plain(blob.clone())
        };
        for (encoding, sealed) in [
            (Encoding::Envelope, plain(blob.clone())),
            (Encoding::WorkspaceSecret, plain(b64)),
            (Encoding::VersionedEnvelope, plain(versioned)),
            (Encoding::OrgSecret, org_v1),
        ] {
            assert!(opens(&key, encoding, &sealed), "{encoding:?}");
            assert!(!opens(&other, encoding, &sealed), "{encoding:?}");
        }
        // Not base64, and not the version byte: not a value that opens.
        let not_base64 = plain(b"not base64!!".to_vec());
        assert!(!opens(&key, Encoding::WorkspaceSecret, &not_base64));
        assert!(!opens(&key, Encoding::VersionedEnvelope, &plain(blob)));
    }

    /// A bound value is tried as its own row: under the right key it opens,
    /// so the first boot counts it rather than refusing over it.
    #[test]
    fn a_bound_value_opens_under_its_key_as_its_own_row() {
        let (key, other) = ([7u8; 32], [8u8; 32]);
        let tenant = Uuid::from_u128(9);
        let text = binding::seal_workspace_secret_as(true, &key, tenant, "apps/x/K", "v").unwrap();
        let (blob, version) = binding::seal_org_secret_as(true, &key, tenant, "n", b"v").unwrap();
        let workspace = Sealed {
            value: text.into_bytes(),
            scope: Some(tenant),
            name: Some("apps/x/K".into()),
            version: None,
        };
        let org = Sealed {
            value: blob,
            scope: Some(tenant),
            name: Some("n".into()),
            version: Some(version),
        };
        for (encoding, sealed) in [
            (Encoding::WorkspaceSecret, workspace),
            (Encoding::OrgSecret, org),
        ] {
            assert!(opens(&key, encoding, &sealed), "{encoding:?}");
            assert!(!opens(&other, encoding, &sealed), "{encoding:?}");
            let elsewhere = Sealed {
                scope: Some(Uuid::from_u128(10)),
                ..sealed
            };
            assert!(!opens(&key, encoding, &elsewhere), "{encoding:?}");
        }
    }
}
