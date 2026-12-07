//! The workspace id the CLI uses.
//!
//! The CLI (`oxy test`, `oxy compile`, an eval run) is single-tenant: it has no
//! `workspaces` row and stamps its rows with the nil UUID. That is safe because
//! `threads.workspace_id`, `runs.workspace_id`, and `secrets.workspace_id`
//! are `NOT NULL DEFAULT '00000000-...'::uuid` with no foreign-key constraint
//! pointing at `workspaces.id` (see migration
//! `m20260108_000001_drop_fk_runs_project_id` and the comment in
//! `m20260304_000001_create_testing_tables.rs`), so an insert from the CLI does
//! not need a real `workspaces` row.
//!
//! Was `serve_mode::LOCAL_WORKSPACE_ID`, the workspace id of the retired
//! `oxy serve --local` mode (`internal-docs/legacy-removal.md`). Only the CLI
//! reads it now, never a server.

use uuid::Uuid;

/// The CLI's single-tenant workspace id. `00000000-0000-0000-0000-000000000000`.
pub const CLI_WORKSPACE_ID: Uuid = Uuid::nil();

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cli_workspace_id_is_nil() {
        assert_eq!(CLI_WORKSPACE_ID, Uuid::nil());
    }
}
