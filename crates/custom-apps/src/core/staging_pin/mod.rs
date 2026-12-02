//! A custom-app draft build's **semantic pin** — the compiled revision its
//! staging requests read (`internal-docs/customer-apps-staging.md` D4,
//! mechanics in `internal-docs/compile-boundary.md` § "Staging revisions").
//!
//! Four modules here, and two parts that live in other crates:
//!
//! * here — read a build's pin ([`pinned_revision_for`]); validating one at
//!   publish (`validate_pin_for_publish`) and `check_pinnable` for a workspace
//!   preview header are `oxy-api-custom-apps`' (`custom_apps_staging_pin`),
//!   over the rule in `oxy_compile::servability`;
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

use sea_orm::{ConnectionTrait, DatabaseBackend, DatabaseConnection, Statement};
use uuid::Uuid;

pub use drift::{SemanticPinNotice, pin_drift};
pub use environment::{EnvironmentPin, NotReadyCause, PinNotReady, effective_pin, environment_pin};
// The pin rule (`oxy_compile::servability`) and the two checks over it, a
// publish's requested pin and a revision's pinnability, are
// `oxy-api-custom-apps`' `custom_apps_staging_pin` since domain CA4: their one
// caller is the publish, and they read the compile crate's validity cache.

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
