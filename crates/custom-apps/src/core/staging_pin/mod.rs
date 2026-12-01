//! A custom-app draft build's **semantic pin** — the compiled revision its
//! staging requests read (`internal-docs/customer-apps-staging.md` D4,
//! mechanics in `internal-docs/compile-boundary.md` § "Staging revisions").
//!
//! Four modules here, and two parts that live in other crates:
//!
//! * here — read a build's pin ([`pinned_revision_for`]) and validate one at
//!   publish ([`validate_pin_for_publish`]); the rule it applies, and
//!   [`check_pinnable`] for a workspace preview header, are
//!   `oxy_compile::servability`'s, re-exported here;
//! * [`environment`] — an environment's own pin
//!   ([`environment::environment_pin`]) and how it combines with a build's
//!   ([`effective_pin`]); a branch with no ready compile is refused;
//! * [`resolve`] — name the app a request is for and resolve the pin a
//!   non-production request for it reads ([`resolve::pin_for_environment`]);
//! * [`drift`] — the promote notice: which semantic views/topics differ between
//!   a promoted build's pin and the revision live actually reads;
//! * `oxy_shared::pin_scope` — run a future under a pin
//!   (`with_staging_pin`) and read it back;
//! * [`request`] — read the app and the environment out of a browser
//!   data-plane request's headers, then call [`resolve::pin_for_environment`].
//!
//! **The live channel ignores pins.** Nothing here is consulted for a request
//! that is not a staging request (the app's staging host, for a viewer who may
//! open it), so a promoted build always reads `workspaces.current_revision_id` and promote
//! stays a pointer move.

pub mod drift;
pub mod environment;
pub mod request;
pub mod resolve;

use sea_orm::{ConnectionTrait, DatabaseBackend, DatabaseConnection, EntityTrait, Statement};
use uuid::Uuid;

pub use drift::{SemanticPinNotice, pin_drift};
pub use environment::{EnvironmentPin, NotReadyCause, PinNotReady, effective_pin, environment_pin};
// The pin rule itself is `oxy_compile::servability`'s (since depth G0b), as a
// workspace preview (`oxy-previews`) applies it too; re-exported under its old
// names for one release (`internal-docs/crate-tiers.md`, stage C follow-ups).
pub use oxy_compile::servability::PinRefusal;
use oxy_compile::servability::check_revision;

/// [`oxy_compile::servability::check_pinnable`] over this binary's config type,
/// the non-generic form this module has always exported (depth G2d). It reads
/// the one validity cache `oxy::config::servability`'s wrappers read, since the
/// cache is keyed by the config type and both name `oxy_config::model::Config`.
pub async fn check_pinnable(
    db: &DatabaseConnection,
    workspace_id: Uuid,
    revision_id: Uuid,
) -> Result<entity::revisions::Model, PinRefusal> {
    oxy_compile::servability::check_pinnable::<oxy_config::model::Config>(
        db,
        workspace_id,
        revision_id,
    )
    .await
}

/// The semantic revision `build_id` (an `app_builds.id`) pins, if any.
///
/// For the staging function invocation: call it with the **draft** build the
/// staging request resolved, and run the invocation inside
/// `with_staging_pin` with the result. Never call it for a live invocation —
/// the live channel ignores pins by design.
///
/// Returns `Some` only when the pinned revision still exists, is `ready`, and
/// belongs to the build's app's workspace — so a pin can never make a request
/// read another workspace's model (`open_compiled_revision` trusts a pin
/// without re-checking the workspace). Any lookup error reads as "no pin":
/// the request then serves the promoted revision, which is today's behaviour.
pub async fn pinned_revision_for(db: &DatabaseConnection, build_id: Uuid) -> Option<Uuid> {
    let sql = "SELECT r.revision_id FROM app_builds b \
               JOIN apps a ON a.id = b.app_id \
               JOIN revisions r ON r.revision_id = b.semantic_revision_id \
               WHERE b.id = $1 AND r.workspace_id = a.project_id AND r.status = 'ready'";
    let row = db
        .query_one_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            sql,
            [build_id.into()],
        ))
        .await;
    match row {
        Ok(Some(r)) => r.try_get::<Uuid>("", "revision_id").ok(),
        Ok(None) => None,
        Err(e) => {
            tracing::warn!(%build_id, error = %e, "staging pin lookup failed; serving the promoted revision");
            None
        }
    }
}

/// Check a publish's requested pin: never with promote, and the revision must
/// be a `ready` `staging`/`main` revision of the app's own workspace.
pub async fn validate_pin_for_publish(
    db: &DatabaseConnection,
    project_id: Uuid,
    revision_id: Uuid,
    promote: bool,
) -> Result<(), PinRefusal> {
    if promote {
        return Err(PinRefusal::WithPromote);
    }
    let rev = entity::revisions::Entity::find_by_id(revision_id)
        .one(db)
        .await
        .map_err(|e| PinRefusal::Db(e.to_string()))?
        .ok_or(PinRefusal::NotFound(revision_id))?;
    check_revision(&rev, project_id)
}
