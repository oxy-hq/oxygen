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

/// The replay gate's report column: `jsonb`, nullable, so a reverted binary that inserts a
/// build without it still runs (plan 5, Task 5).
#[tokio::test]
async fn builds_gain_a_nullable_jsonb_gate() {
    let url = oxy_test_utils::containers::fresh_db_url("airdynamic_migration_gate").await;
    let db = oxy_test_utils::containers::connect(&url).await;
    Migrator::up(&db, None).await.expect("central migrator");
    AirdynamicMigrator::up(&db, None).await.expect("up");

    let row = db
        .query_one_raw(Statement::from_string(
            db.get_database_backend(),
            "SELECT data_type, is_nullable FROM information_schema.columns \
             WHERE table_schema = current_schema() AND table_name = 'airdynamic_builds' \
               AND column_name = 'gate'"
                .to_owned(),
        ))
        .await
        .expect("read the column")
        .expect("airdynamic_builds.gate exists");
    let data_type: String = row.try_get("", "data_type").expect("data_type");
    let nullable: String = row.try_get("", "is_nullable").expect("is_nullable");
    assert_eq!((data_type.as_str(), nullable.as_str()), ("jsonb", "YES"));

    // The previous binary's insert, which names no `gate`, still lands.
    db.execute_raw(Statement::from_string(
        db.get_database_backend(),
        "INSERT INTO airdynamic_builds (id, workspace_id, world, store_key, schema_hash) \
         VALUES (gen_random_uuid(), gen_random_uuid(), 'w', 'k', repeat('0', 32))"
            .to_owned(),
    ))
    .await
    .expect("an insert without gate");
}

/// The builds list's indexes: one world's builds newest first, and the join from a build to
/// the environments that point at it.
#[tokio::test]
async fn the_builds_list_reads_by_index() {
    let url = oxy_test_utils::containers::fresh_db_url("airdynamic_migration_indexes").await;
    let db = oxy_test_utils::containers::connect(&url).await;
    Migrator::up(&db, None).await.expect("central migrator");
    AirdynamicMigrator::up(&db, None).await.expect("up");

    let defs: std::collections::BTreeMap<String, String> = db
        .query_all_raw(Statement::from_string(
            db.get_database_backend(),
            "SELECT indexname, indexdef FROM pg_indexes \
             WHERE schemaname = current_schema() \
               AND indexname IN ('airdynamic_builds_world_created', 'airdynamic_environments_build')"
                .to_owned(),
        ))
        .await
        .expect("read the indexes")
        .into_iter()
        .map(|r| {
            let name: String = r.try_get("", "indexname").expect("indexname");
            let def: String = r.try_get("", "indexdef").expect("indexdef");
            (name, def)
        })
        .collect();
    let builds = defs
        .get("airdynamic_builds_world_created")
        .expect("airdynamic_builds_world_created exists");
    assert!(
        builds.contains(
            "airdynamic_builds USING btree (workspace_id, world, created_at DESC, id DESC)"
        ),
        "{builds}"
    );
    let envs = defs
        .get("airdynamic_environments_build")
        .expect("airdynamic_environments_build exists");
    assert!(
        envs.contains("airdynamic_environments USING btree (build_id)"),
        "{envs}"
    );
}
