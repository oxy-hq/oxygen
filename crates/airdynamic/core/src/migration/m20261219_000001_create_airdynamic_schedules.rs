//! `airdynamic_schedules`: the next score fire of each scheduled world. Rows are derived from
//! the compiled definitions at each workspace's promoted revision, so the table is rebuilt by
//! the next tick if it is ever lost. Adds only: a revert leaves it unread.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager.create_table(table()).await?;
        manager.create_index(next_run_index()).await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_table(Table::drop().table(Schedules::Table).if_exists().to_owned())
            .await
    }
}

fn table() -> TableCreateStatement {
    Table::create()
        .table(Schedules::Table)
        .if_not_exists()
        .col(ColumnDef::new(Schedules::WorkspaceId).uuid().not_null())
        .col(ColumnDef::new(Schedules::World).string().not_null())
        .col(ColumnDef::new(Schedules::RevisionId).uuid().not_null())
        .col(ColumnDef::new(Schedules::Cron).string().not_null())
        .col(ColumnDef::new(Schedules::Timezone).string().not_null())
        .col(
            ColumnDef::new(Schedules::NextRunAt)
                .timestamp_with_time_zone()
                .not_null(),
        )
        .col(ColumnDef::new(Schedules::LastError).text())
        .col(
            ColumnDef::new(Schedules::UpdatedAt)
                .timestamp_with_time_zone()
                .not_null()
                .default(Expr::current_timestamp()),
        )
        .primary_key(&mut key())
        .to_owned()
}

fn key() -> IndexCreateStatement {
    Index::create()
        .col(Schedules::WorkspaceId)
        .col(Schedules::World)
        .to_owned()
}

fn next_run_index() -> IndexCreateStatement {
    Index::create()
        .name("idx_airdynamic_schedules_next_run_at")
        .table(Schedules::Table)
        .col(Schedules::NextRunAt)
        .if_not_exists()
        .to_owned()
}

#[derive(DeriveIden)]
enum Schedules {
    #[sea_orm(iden = "airdynamic_schedules")]
    Table,
    WorkspaceId,
    World,
    RevisionId,
    Cron,
    Timezone,
    NextRunAt,
    LastError,
    UpdatedAt,
}
