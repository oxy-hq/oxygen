//! `oxy reseal-secrets` against a real Postgres (review gap G16, step three):
//! the pages it reads and the compare-and-swap it writes.
//!
//! The per-row rule, the paging and the lost race are unit-tested in
//! `oxy_platform::secrets::reseal`. These pin the SQL: a workspace secret and
//! an org secret stored unbound are bound after one pass, a value under
//! another key is left as it was, a second pass changes nothing, and tables
//! this schema lacks (Airhouse, OLTP, cameras under `Schema::Central`) are
//! skipped. Keys are passed in, so nothing here touches the environment.
//!
//! Database-backed through [`crate::common::fresh_db`], so `db-per-test`.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use entity::organizations;
use oxy_platform::secrets::envelope;
use oxy_platform::secrets::reseal::{self, ColumnReport, Options, Report};
use sea_orm::{
    ActiveModelTrait, ActiveValue, ConnectionTrait, DatabaseBackend, DatabaseConnection, Statement,
};
use uuid::Uuid;

const KEY: [u8; 32] = [3; 32];
const OTHER: [u8; 32] = [4; 32];

async fn seed_org(db: &DatabaseConnection) -> Uuid {
    let org = Uuid::new_v4();
    organizations::ActiveModel {
        id: ActiveValue::Set(org),
        name: ActiveValue::Set("reseal".into()),
        slug: ActiveValue::Set(format!("reseal-{}", org.simple())),
        ..Default::default()
    }
    .insert(db)
    .await
    .expect("seed org");
    org
}

/// An org secret sealed unbound under `key` (`key_version` defaults to 1).
async fn seed_org_secret(db: &DatabaseConnection, org: Uuid, name: &str, key: &[u8; 32]) -> Uuid {
    let id = Uuid::new_v4();
    let sealed = envelope::seal_with_key(key, b"a slack token").unwrap();
    db.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "INSERT INTO org_secrets (id, org_id, name, ciphertext) VALUES ($1, $2, $3, $4)",
        [id.into(), org.into(), name.into(), sealed.into()],
    ))
    .await
    .expect("seed org secret");
    id
}

/// A workspace secret sealed unbound under `key`, as `SecretManagerService`
/// stored it before bound writes (base64 of the envelope).
async fn seed_workspace_secret(db: &DatabaseConnection, key: &[u8; 32]) -> Uuid {
    let id = Uuid::new_v4();
    let sealed = STANDARD.encode(envelope::seal_with_key(key, b"hunter2").unwrap());
    db.execute_unprepared(&format!(
        "SET session_replication_role = replica; \
         INSERT INTO secrets (id, name, encrypted_value, created_by, project_id, is_active) \
         VALUES ('{id}', 'CLICKHOUSE_PASSWORD', '{sealed}', '{}', '{}', true); \
         SET session_replication_role = DEFAULT;",
        Uuid::new_v4(),
        Uuid::new_v4(),
    ))
    .await
    .expect("seed workspace secret");
    id
}

async fn org_secret(db: &DatabaseConnection, id: Uuid) -> (Vec<u8>, i16) {
    let row = db
        .query_one_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "SELECT ciphertext, key_version FROM org_secrets WHERE id = $1",
            [id.into()],
        ))
        .await
        .expect("read org secret")
        .expect("row");
    (
        row.try_get("", "ciphertext").unwrap(),
        row.try_get("", "key_version").unwrap(),
    )
}

async fn workspace_secret(db: &DatabaseConnection, id: Uuid) -> String {
    db.query_one_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT encrypted_value FROM secrets WHERE id = $1",
        [id.into()],
    ))
    .await
    .expect("read secret")
    .expect("row")
    .try_get("", "encrypted_value")
    .unwrap()
}

fn counts(report: &Report, column: &str) -> (u64, u64, u64, u64) {
    let ColumnReport {
        resealed,
        already_bound,
        failed,
        changed,
        ..
    } = report
        .columns
        .iter()
        .find(|c| c.column == column)
        .unwrap_or_else(|| panic!("no {column} in {report:?}"));
    (*resealed, *already_bound, *failed, *changed)
}

fn batch(batch_size: u32) -> Options {
    Options {
        batch_size,
        dry_run: false,
    }
}

#[tokio::test]
async fn one_pass_binds_what_opens_and_a_second_changes_nothing() {
    let (db, _) = crate::common::fresh_db(crate::common::Schema::Central).await;
    let org = seed_org(&db).await;
    let slack = seed_org_secret(&db, org, "slack", &KEY).await;
    let github = seed_org_secret(&db, org, "github", &KEY).await;
    let foreign = seed_org_secret(&db, org, "copied-in", &OTHER).await;
    let workspace = seed_workspace_secret(&db, &KEY).await;
    let foreign_before = org_secret(&db, foreign).await;

    // A dry run counts and writes nothing.
    let dry = reseal::reseal(
        &db,
        &KEY,
        Options {
            batch_size: 1,
            dry_run: true,
        },
    )
    .await
    .expect("dry run");
    assert_eq!(counts(&dry, "org_secrets.ciphertext"), (2, 0, 1, 0));
    assert_eq!(org_secret(&db, slack).await.1, 1);

    // Pages of one: every row is reached through the keyset.
    let report = reseal::reseal(&db, &KEY, batch(1)).await.expect("re-seal");
    assert_eq!(counts(&report, "org_secrets.ciphertext"), (2, 0, 1, 0));
    assert_eq!(counts(&report, "secrets.encrypted_value"), (1, 0, 0, 0));
    assert!(
        !report
            .columns
            .iter()
            .any(|c| c.column.starts_with("device_registry")),
        "a table this schema lacks is skipped: {report:?}"
    );
    let org_failed = &report
        .columns
        .iter()
        .find(|c| c.column == "org_secrets.ciphertext")
        .unwrap()
        .failed_ids;
    assert_eq!(org_failed, &vec![foreign]);

    assert_eq!(org_secret(&db, slack).await.1, 2);
    assert_eq!(org_secret(&db, github).await.1, 2);
    assert!(workspace_secret(&db, workspace).await.starts_with("v2:"));
    assert_eq!(org_secret(&db, foreign).await, foreign_before);

    // Idempotent: what was re-sealed opens as bound to its own row.
    let again = reseal::reseal(&db, &KEY, batch(200))
        .await
        .expect("second pass");
    assert_eq!(counts(&again, "org_secrets.ciphertext"), (0, 2, 1, 0));
    assert_eq!(counts(&again, "secrets.encrypted_value"), (0, 1, 0, 0));
}
