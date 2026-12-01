//! Which revisions are in use: the one a workspace serves, and the rule that
//! keeps a revision alive against every delete.
//!
//! Postgres only. Here, in the compile domain, so a route that releases or
//! reads revisions (`oxy-api-previews`) names the rule without the crate that
//! runs compiles; `oxy-compile-runtime` re-exports both at their old paths
//! (`maintenance::REVISION_IN_USE`, `preagg_promote::promoted_revision`;
//! domain wave S6).

use sea_orm::{DatabaseConnection, DbErr, EntityTrait};
use uuid::Uuid;

/// The retention rule — what keeps a revision alive against **every** delete,
/// the periodic sweep (`oxy-compile-runtime`'s `maintenance`) and an owner releasing its own revisions early (a
/// deleted or refreshed workspace preview, `previews::revisions`) alike:
///
/// * a workspace serves it (`workspaces.current_revision_id`), or
/// * a custom-app build pins it (`app_builds.semantic_revision_id`, the staging
///   pin — "never delete a revision a build pins"), or
/// * a custom-app environment pins it (`app_environments.semantic_revision_id`,
///   the environment's own semantic pin).
///
/// A SQL predicate over `revisions r`; a delete keeps every row it matches. One
/// statement of the rule, so an early release can never be looser than retention.
pub const REVISION_IN_USE: &str = "(EXISTS ( \
         SELECT 1 FROM workspaces w WHERE w.current_revision_id = r.revision_id \
     ) OR EXISTS ( \
         SELECT 1 FROM app_builds b WHERE b.semantic_revision_id = r.revision_id \
     ) OR EXISTS ( \
         SELECT 1 FROM app_environments e WHERE e.semantic_revision_id = r.revision_id \
     ))";

/// The revision a workspace is currently serving, or `None` when it has never
/// promoted one. Read before a compile to capture the baseline, and again
/// after to see what the promote moved to.
pub async fn promoted_revision(
    db: &DatabaseConnection,
    workspace_id: Uuid,
) -> Result<Option<Uuid>, DbErr> {
    Ok(entity::workspaces::Entity::find_by_id(workspace_id)
        .one(db)
        .await?
        .and_then(|w| w.current_revision_id))
}
