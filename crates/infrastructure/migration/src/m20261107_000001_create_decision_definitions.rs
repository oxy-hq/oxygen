use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

fn decision_definitions() -> TableCreateStatement {
    Table::create()
        .table(DecisionDefinitions::Table)
        .if_not_exists()
        .col(
            ColumnDef::new(DecisionDefinitions::RevisionId)
                .uuid()
                .not_null(),
        )
        .col(ColumnDef::new(DecisionDefinitions::Name).text().not_null())
        .col(
            ColumnDef::new(DecisionDefinitions::FilePath)
                .text()
                .not_null(),
        )
        .col(
            ColumnDef::new(DecisionDefinitions::AppSlug)
                .text()
                .not_null(),
        )
        .col(
            ColumnDef::new(DecisionDefinitions::Definition)
                .json_binary()
                .not_null(),
        )
        .primary_key(
            Index::create()
                .col(DecisionDefinitions::RevisionId)
                .col(DecisionDefinitions::Name),
        )
        .foreign_key(
            ForeignKey::create()
                .name("fk_decision_definitions_revision")
                .from(DecisionDefinitions::Table, DecisionDefinitions::RevisionId)
                .to(Revisions::Table, Revisions::RevisionId)
                .on_delete(ForeignKeyAction::Cascade),
        )
        .to_owned()
}

fn decision_control_schemas() -> TableCreateStatement {
    Table::create()
        .table(DecisionControlSchemas::Table)
        .if_not_exists()
        .col(
            ColumnDef::new(DecisionControlSchemas::RevisionId)
                .uuid()
                .not_null(),
        )
        .col(
            ColumnDef::new(DecisionControlSchemas::FilePath)
                .text()
                .not_null(),
        )
        .col(
            ColumnDef::new(DecisionControlSchemas::Definition)
                .json_binary()
                .not_null(),
        )
        .primary_key(
            Index::create()
                .col(DecisionControlSchemas::RevisionId)
                .col(DecisionControlSchemas::FilePath),
        )
        .foreign_key(
            ForeignKey::create()
                .name("fk_decision_control_schemas_revision")
                .from(
                    DecisionControlSchemas::Table,
                    DecisionControlSchemas::RevisionId,
                )
                .to(Revisions::Table, Revisions::RevisionId)
                .on_delete(ForeignKeyAction::Cascade),
        )
        .to_owned()
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        // ── decision_definitions (*.decision.yml) ─────────────────────────
        // Named, not singleton: PK (revision_id, name) like `airway_pipelines`.
        // `app_slug` is the custom app the decision belongs to.
        //
        // Its own migration rather than an append to
        // `m20260606_000002_create_compile_boundary` — SeaORM skips `up()` for a
        // migration name it has already recorded, so a database that applied the
        // compile-boundary migration would never receive an appended table.
        manager.create_table(decision_definitions()).await?;

        // ── decision_control_schemas (*.control.yml) ──────────────────────────
        // Keyed by path, not name: a decision file references its control schema
        // by a path relative to its own directory.
        manager.create_table(decision_control_schemas()).await?;

        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_table(
                Table::drop()
                    .table(DecisionControlSchemas::Table)
                    .if_exists()
                    .to_owned(),
            )
            .await?;
        manager
            .drop_table(
                Table::drop()
                    .table(DecisionDefinitions::Table)
                    .if_exists()
                    .to_owned(),
            )
            .await?;

        Ok(())
    }
}

#[derive(DeriveIden)]
enum Revisions {
    Table,
    RevisionId,
}

#[derive(DeriveIden)]
enum DecisionDefinitions {
    Table,
    RevisionId,
    Name,
    FilePath,
    AppSlug,
    Definition,
}

#[derive(DeriveIden)]
enum DecisionControlSchemas {
    Table,
    RevisionId,
    FilePath,
    Definition,
}
