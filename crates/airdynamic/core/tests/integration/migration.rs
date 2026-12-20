//! The control-plane tables: the central migrator creates the definitions table,
//! `AirdynamicMigrator` the other six, and a second run changes nothing.

use migration::Migrator;
use oxy_airdynamic::AirdynamicMigrator;
use sea_orm::{ConnectionTrait, DatabaseConnection, Statement};
use sea_orm_migration::MigratorTrait;

async fn tables(db: &DatabaseConnection) -> Vec<String> {
    db.query_all_raw(Statement::from_string(
        db.get_database_backend(),
        "SELECT table_name FROM information_schema.tables \
         WHERE table_schema = current_schema() ORDER BY table_name"
            .to_owned(),
    ))
    .await
    .expect("list tables")
    .into_iter()
    .map(|r| r.try_get::<String>("", "table_name").expect("table_name"))
    .collect()
}

async fn ledger_len(db: &DatabaseConnection) -> usize {
    db.query_all_raw(Statement::from_string(
        db.get_database_backend(),
        "SELECT version FROM seaql_migrations_airdynamic".to_owned(),
    ))
    .await
    .expect("read ledger")
    .len()
}

#[tokio::test]
async fn creates_every_table_and_reruns_cleanly() {
    let url = oxy_test_utils::containers::fresh_db_url("airdynamic_migration").await;
    let db = oxy_test_utils::containers::connect(&url).await;

    Migrator::up(&db, None).await.expect("central migrator");
    assert!(
        tables(&db)
            .await
            .contains(&"airdynamic_definitions".to_owned()),
        "the central run creates airdynamic_definitions"
    );

    AirdynamicMigrator::up(&db, None).await.expect("first up");
    let after_first = tables(&db).await;
    AirdynamicMigrator::up(&db, None).await.expect("second up");
    assert_eq!(
        after_first,
        tables(&db).await,
        "a second run changes nothing"
    );
    assert_eq!(
        ledger_len(&db).await,
        AirdynamicMigrator::migrations().len(),
        "one ledger row per migration"
    );

    for table in [
        "airdynamic_builds",
        "airdynamic_check_summaries",
        "airdynamic_definitions",
        "airdynamic_effect_keys",
        "airdynamic_environments",
        "airdynamic_models",
        "airdynamic_schedules",
        "airdynamic_watermarks",
        "seaql_migrations_airdynamic",
    ] {
        assert!(after_first.contains(&table.to_owned()), "missing {table}");
    }
}
