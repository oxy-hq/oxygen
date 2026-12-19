use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

fn definitions_table() -> TableCreateStatement {
    let mut table = Table::create();
    table
        .table(AirdynamicDefinitions::Table)
        .if_not_exists()
        .col(
            ColumnDef::new(AirdynamicDefinitions::RevisionId)
                .uuid()
                .not_null(),
        )
        .col(
            ColumnDef::new(AirdynamicDefinitions::World)
                .text()
                .not_null(),
        )
        .col(
            ColumnDef::new(AirdynamicDefinitions::WorkspaceId)
                .uuid()
                .not_null(),
        )
        .col(
            ColumnDef::new(AirdynamicDefinitions::FilePath)
                .text()
                .not_null(),
        )
        .col(
            ColumnDef::new(AirdynamicDefinitions::Source)
                .text()
                .not_null(),
        );
    definitions_hash_and_schedule(&mut table);
    definitions_keys(&mut table);
    table.to_owned()
}

fn definitions_hash_and_schedule(table: &mut TableCreateStatement) {
    table
        .col(
            ColumnDef::new(AirdynamicDefinitions::SchemaHash)
                .string_len(32)
                .not_null(),
        )
        .col(ColumnDef::new(AirdynamicDefinitions::Schedule).string())
        .col(ColumnDef::new(AirdynamicDefinitions::Timezone).string())
        .col(
            ColumnDef::new(AirdynamicDefinitions::CompiledAt)
                .timestamp_with_time_zone()
                .not_null()
                .default(Expr::current_timestamp()),
        );
}

fn definitions_keys(table: &mut TableCreateStatement) {
    table
        .primary_key(
            Index::create()
                .col(AirdynamicDefinitions::RevisionId)
                .col(AirdynamicDefinitions::World),
        )
        .foreign_key(
            ForeignKey::create()
                .name("fk_airdynamic_definitions_revision")
                .from(
                    AirdynamicDefinitions::Table,
                    AirdynamicDefinitions::RevisionId,
                )
                .to(Revisions::Table, Revisions::RevisionId)
                .on_delete(ForeignKeyAction::Cascade),
        );
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        // Compiled `.world.yml` files, keyed like `decision_definitions`. A new
        // table only, so a previous binary runs against it untouched.
        manager.create_table(definitions_table()).await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_table(
                Table::drop()
                    .table(AirdynamicDefinitions::Table)
                    .if_exists()
                    .to_owned(),
            )
            .await
    }
}

#[derive(DeriveIden)]
enum Revisions {
    Table,
    RevisionId,
}

#[derive(DeriveIden)]
enum AirdynamicDefinitions {
    Table,
    RevisionId,
    World,
    WorkspaceId,
    FilePath,
    Source,
    SchemaHash,
    Schedule,
    Timezone,
    CompiledAt,
}
