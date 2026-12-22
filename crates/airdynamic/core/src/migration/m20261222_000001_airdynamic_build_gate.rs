//! `airdynamic_builds.gate`: the replay gate's report on a build (`oxy_airdynamic::gate`). One
//! nullable `jsonb` column, so the previous binary runs against the new schema and simply
//! never reads it. The builds list's indexes are the next migration, which builds them
//! concurrently.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(Builds::Table)
                    .add_column_if_not_exists(ColumnDef::new(Builds::Gate).json_binary().null())
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(Builds::Table)
                    .drop_column(Builds::Gate)
                    .to_owned(),
            )
            .await
    }
}

#[derive(DeriveIden)]
enum Builds {
    #[sea_orm(iden = "airdynamic_builds")]
    Table,
    Gate,
}
