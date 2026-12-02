use sea_orm_migration::prelude::*;

/// Standalone decisions: a decision's module is built and published on its own, not as
/// part of an app (`internal-docs/decision-engine.md`, "Decision builds").
///
/// * `decision_builds` — one row per published module: the build-store key it was stored
///   under, the sha256 of the bundled module, and the sha256 of the `.decision.yml` it was
///   built against (a run refuses a build whose file hash is not the compiled file's).
/// * `decision_environments` — which build each of a decision's `production` / `staging`
///   environments serves, as `app_environments` does for an app.
/// * `decision_definitions.file_sha256` — the compiled file's sha256, to compare against.
///
/// Platform metadata (which code a workspace runs), placed `Control` in `data_placement.rs`.
///
/// **Rollback-safe**: two new tables the previous binary never reads, and one nullable
/// column with no default on an existing table.
#[derive(DeriveMigrationName)]
pub struct Migration;

const UP_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS decision_builds (
    id UUID PRIMARY KEY,
    workspace_id UUID NOT NULL,
    decision_name TEXT NOT NULL,
    build_id TEXT NOT NULL,
    module_sha256 TEXT NOT NULL,
    file_sha256 TEXT NOT NULL,
    commit_sha TEXT,
    published_by UUID,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (workspace_id, decision_name, build_id)
);
CREATE INDEX IF NOT EXISTS decision_builds_by_decision
    ON decision_builds (workspace_id, decision_name, created_at DESC);
CREATE TABLE IF NOT EXISTS decision_environments (
    workspace_id UUID NOT NULL,
    decision_name TEXT NOT NULL,
    name TEXT NOT NULL CHECK (name IN ('production', 'staging')),
    build_id UUID NOT NULL REFERENCES decision_builds (id) ON DELETE RESTRICT,
    updated_by UUID,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (workspace_id, decision_name, name)
);
ALTER TABLE decision_definitions ADD COLUMN IF NOT EXISTS file_sha256 TEXT;
"#;

const DOWN_SQL: &str = r#"
ALTER TABLE decision_definitions DROP COLUMN IF EXISTS file_sha256;
DROP TABLE IF EXISTS decision_environments;
DROP TABLE IF EXISTS decision_builds;
"#;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager.get_connection().execute_unprepared(UP_SQL).await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(DOWN_SQL)
            .await?;
        Ok(())
    }
}
