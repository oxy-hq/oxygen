//! What a workspace's project-secrets routes owe custom apps when they write a
//! secret.
//!
//! `PUT` and `DELETE /api/workspaces/{ws}/secrets/{id}` reach a production app
//! secret (`apps/<app_id>/<KEY>`) as well as a plain project secret. Custom apps
//! own what follows a write: the `custom_app.secret.*` audit row, and the
//! `app_secret_grants` behind `ctx.env` sharing. The routes are
//! `oxy-api-workspace-config`'s; the one implementation is the custom-apps
//! core's, and `oxy-server` hands it in.

use async_trait::async_trait;
use uuid::Uuid;

/// What a tenant project-secrets route did to a row.
#[derive(Clone, Copy, Debug)]
pub enum ProjectSecretWrite {
    /// `PUT` with a new value. A description-only edit changes no value a run
    /// reads, and is not one.
    Rotated,
    Deleted,
}

/// Why a hook failed: the store's own words.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct SecretHookError(pub String);

/// Custom apps' reactions to a project-secret write. `Db` is the caller's
/// database, handed to every call; `Sink` writes an audit row as the request's
/// actor, so the row's shape stays the custom-apps core's.
#[async_trait]
pub trait ProjectSecretHooks<Db: Sync, Sink: ?Sized + Sync>: Send + Sync {
    /// Audit `write` of the stored secret `name` when it is a production app
    /// secret (`custom_app.secret.set|deleted`); nothing for any other name.
    /// Best-effort: a failure is logged and never fails the write, which has
    /// already happened.
    async fn written(&self, db: &Db, name: &str, write: ProjectSecretWrite, sink: &Sink);

    /// The workspace secret `secret_id` is deleted: stop sharing it with every
    /// app. The apps it was shared with.
    async fn deleted(&self, db: &Db, secret_id: Uuid) -> Result<Vec<Uuid>, SecretHookError>;
}
