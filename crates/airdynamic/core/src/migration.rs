//! SeaORM migrations for Airdynamic's own Postgres tables.
//!
//! A separate ledger (`seaql_migrations_airdynamic`), so this migrator is
//! independent of the central one. `airdynamic_definitions` is the exception to
//! "its own tables": a compiled definition belongs with the other compiled
//! definitions, keyed by revision, so the central migrator creates it.
//!
//! Every table is control-plane only: no entity key and no measured value
//! (those live in the workspace's Airhouse). Migrations only add, so the
//! previous image keeps running against the newer schema after a revert.
//! Cross-aggregate refs such as `workspace_id` are plain UUID columns with no FK.

use sea_orm_migration::prelude::*;

mod m20261219_000001_create_airdynamic_schedules;
mod m20261222_000001_airdynamic_build_gate;
mod m20261222_000002_airdynamic_builds_list_indexes;

pub struct AirdynamicMigrator;

#[async_trait::async_trait]
impl MigratorTrait for AirdynamicMigrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        vec![
            Box::new(CreateAirdynamicTables),
            Box::new(m20261219_000001_create_airdynamic_schedules::Migration),
            Box::new(m20261222_000001_airdynamic_build_gate::Migration),
            Box::new(m20261222_000002_airdynamic_builds_list_indexes::Migration),
        ]
    }

    fn migration_table_name() -> sea_orm::DynIden {
        Alias::new("seaql_migrations_airdynamic").into_iden()
    }

    oxy_migration_tolerance::tolerate_schema_ahead!();
}

#[derive(DeriveMigrationName)]
struct CreateAirdynamicTables;

fn uuid_col(name: impl IntoIden) -> ColumnDef {
    ColumnDef::new(name).uuid().not_null().to_owned()
}

fn text_col(name: impl IntoIden) -> ColumnDef {
    ColumnDef::new(name).string().not_null().to_owned()
}

fn timestamptz_now(name: impl IntoIden) -> ColumnDef {
    ColumnDef::new(name)
        .timestamp_with_time_zone()
        .not_null()
        .default(Expr::current_timestamp())
        .to_owned()
}

fn watermarks() -> TableCreateStatement {
    Table::create()
        .table(Watermarks::Table)
        .if_not_exists()
        .col(uuid_col(Watermarks::WorkspaceId))
        .col(text_col(Watermarks::World))
        .col(text_col(Watermarks::WorldKind))
        .col(ColumnDef::new(Watermarks::LiveWatermark).big_integer())
        .col(ColumnDef::new(Watermarks::ReplayWatermark).big_integer())
        .col(ColumnDef::new(Watermarks::RunId).string())
        .col(ColumnDef::new(Watermarks::LeaseOwner).string())
        .col(ColumnDef::new(Watermarks::LeaseUntil).timestamp_with_time_zone())
        .col(ColumnDef::new(Watermarks::LastWrittenAt).big_integer())
        .col(timestamptz_now(Watermarks::UpdatedAt))
        .primary_key(
            Index::create()
                .col(Watermarks::WorkspaceId)
                .col(Watermarks::World)
                .col(Watermarks::WorldKind),
        )
        .to_owned()
}

fn effect_keys() -> TableCreateStatement {
    Table::create()
        .table(EffectKeys::Table)
        .if_not_exists()
        .col(
            ColumnDef::new(EffectKeys::EffectKey)
                .string()
                .not_null()
                .primary_key(),
        )
        .col(text_col(EffectKeys::RunId))
        .col(text_col(EffectKeys::Status))
        .col(ColumnDef::new(EffectKeys::ExecutedAt).timestamp_with_time_zone())
        .to_owned()
}

fn models() -> TableCreateStatement {
    let mut table = Table::create();
    table
        .table(Models::Table)
        .if_not_exists()
        .col(
            ColumnDef::new(Models::ModelId)
                .uuid()
                .not_null()
                .primary_key(),
        )
        .col(ColumnDef::new(Models::WorkspaceId).uuid().not_null())
        .col(text_col(Models::World))
        .col(text_col(Models::Producer))
        .col(text_col(Models::ModelVersion))
        .col(text_col(Models::ConfigHash))
        .col(text_col(Models::ModelKind));
    model_provenance_columns(&mut table);
    table.to_owned()
}

/// What a model was trained on and when; all optional, and `created_at`.
fn model_provenance_columns(table: &mut TableCreateStatement) {
    table
        .col(ColumnDef::new(Models::Architecture).string())
        .col(ColumnDef::new(Models::TrainedWorld).string())
        .col(ColumnDef::new(Models::TrainedWorldKind).string())
        .col(ColumnDef::new(Models::FitFrom).timestamp_with_time_zone())
        .col(ColumnDef::new(Models::FitTo).timestamp_with_time_zone())
        .col(timestamptz_now(Models::CreatedAt));
}

fn models_identity_index() -> IndexCreateStatement {
    Index::create()
        .name("ux_airdynamic_models_identity")
        .table(Models::Table)
        .col(Models::WorkspaceId)
        .col(Models::World)
        .col(Models::Producer)
        .col(Models::ModelVersion)
        .col(Models::ConfigHash)
        .unique()
        .if_not_exists()
        .to_owned()
}

fn check_summaries() -> TableCreateStatement {
    let mut table = Table::create();
    table
        .table(CheckSummaries::Table)
        .if_not_exists()
        .col(
            ColumnDef::new(CheckSummaries::WorkspaceId)
                .uuid()
                .not_null(),
        )
        .col(text_col(CheckSummaries::World))
        .col(text_col(CheckSummaries::WorldKind))
        .col(text_col(CheckSummaries::RunId))
        .col(text_col(CheckSummaries::CheckCode));
    check_summary_values(&mut table);
    table.to_owned()
}

/// `target` and `producer` are `''` when absent, never NULL: the key is total.
fn check_summary_values(table: &mut TableCreateStatement) {
    table
        .col(
            ColumnDef::new(CheckSummaries::Target)
                .string()
                .not_null()
                .default(""),
        )
        .col(
            ColumnDef::new(CheckSummaries::Producer)
                .string()
                .not_null()
                .default(""),
        )
        .col(
            ColumnDef::new(CheckSummaries::Count)
                .big_integer()
                .not_null(),
        )
        .col(timestamptz_now(CheckSummaries::WrittenAt))
        .primary_key(
            Index::create()
                .col(CheckSummaries::WorkspaceId)
                .col(CheckSummaries::World)
                .col(CheckSummaries::WorldKind)
                .col(CheckSummaries::RunId)
                .col(CheckSummaries::CheckCode)
                .col(CheckSummaries::Target)
                .col(CheckSummaries::Producer),
        );
}

fn builds() -> TableCreateStatement {
    Table::create()
        .table(Builds::Table)
        .if_not_exists()
        .col(ColumnDef::new(Builds::Id).uuid().not_null().primary_key())
        .col(ColumnDef::new(Builds::WorkspaceId).uuid().not_null())
        .col(text_col(Builds::World))
        .col(text_col(Builds::StoreKey))
        .col(ColumnDef::new(Builds::SchemaHash).string_len(32).not_null())
        .col(ColumnDef::new(Builds::Artifact).json_binary())
        .col(ColumnDef::new(Builds::CreatedBy).uuid())
        .col(timestamptz_now(Builds::CreatedAt))
        .to_owned()
}

fn environments() -> TableCreateStatement {
    Table::create()
        .table(Environments::Table)
        .if_not_exists()
        .col(ColumnDef::new(Environments::WorkspaceId).uuid().not_null())
        .col(text_col(Environments::World))
        .col(text_col(Environments::Environment))
        .col(ColumnDef::new(Environments::BuildId).uuid().not_null())
        .col(ColumnDef::new(Environments::ServedAt).timestamp_with_time_zone())
        .primary_key(
            Index::create()
                .col(Environments::WorkspaceId)
                .col(Environments::World)
                .col(Environments::Environment),
        )
        .foreign_key(
            ForeignKey::create()
                .name("fk_airdynamic_environments_build")
                .from(Environments::Table, Environments::BuildId)
                .to(Builds::Table, Builds::Id),
        )
        .to_owned()
}

#[async_trait::async_trait]
impl MigrationTrait for CreateAirdynamicTables {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager.create_table(watermarks()).await?;
        manager.create_table(effect_keys()).await?;
        manager.create_table(models()).await?;
        manager.create_index(models_identity_index()).await?;
        manager.create_table(check_summaries()).await?;
        manager.create_table(builds()).await?;
        manager.create_table(environments()).await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        for table in [
            drop_table_stmt(Environments::Table),
            drop_table_stmt(Builds::Table),
            drop_table_stmt(CheckSummaries::Table),
            drop_table_stmt(Models::Table),
            drop_table_stmt(EffectKeys::Table),
            drop_table_stmt(Watermarks::Table),
        ] {
            manager.drop_table(table).await?;
        }
        Ok(())
    }
}

fn drop_table_stmt(table: impl IntoTableRef) -> TableDropStatement {
    Table::drop().table(table).if_exists().to_owned()
}

#[derive(DeriveIden)]
enum Watermarks {
    #[sea_orm(iden = "airdynamic_watermarks")]
    Table,
    WorkspaceId,
    World,
    WorldKind,
    LiveWatermark,
    ReplayWatermark,
    RunId,
    LeaseOwner,
    LeaseUntil,
    LastWrittenAt,
    UpdatedAt,
}

#[derive(DeriveIden)]
enum EffectKeys {
    #[sea_orm(iden = "airdynamic_effect_keys")]
    Table,
    EffectKey,
    RunId,
    Status,
    ExecutedAt,
}

#[derive(DeriveIden)]
enum Models {
    #[sea_orm(iden = "airdynamic_models")]
    Table,
    ModelId,
    WorkspaceId,
    World,
    Producer,
    ModelVersion,
    ConfigHash,
    ModelKind,
    Architecture,
    TrainedWorld,
    TrainedWorldKind,
    FitFrom,
    FitTo,
    CreatedAt,
}

#[derive(DeriveIden)]
enum CheckSummaries {
    #[sea_orm(iden = "airdynamic_check_summaries")]
    Table,
    WorkspaceId,
    World,
    WorldKind,
    RunId,
    CheckCode,
    Target,
    Producer,
    Count,
    WrittenAt,
}

#[derive(DeriveIden)]
enum Builds {
    #[sea_orm(iden = "airdynamic_builds")]
    Table,
    Id,
    WorkspaceId,
    World,
    StoreKey,
    SchemaHash,
    Artifact,
    CreatedBy,
    CreatedAt,
}

#[derive(DeriveIden)]
enum Environments {
    #[sea_orm(iden = "airdynamic_environments")]
    Table,
    WorkspaceId,
    World,
    Environment,
    BuildId,
    ServedAt,
}
