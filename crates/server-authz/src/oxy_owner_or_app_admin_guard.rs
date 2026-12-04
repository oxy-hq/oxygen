//! `OxyOwnerOrAppAdminGuard` — gate that allows either OXY_OWNER or an
//! entry in the `app_admins` table.
//!
//! Used for admin surfaces that span both roles (Internal Jobs in
//! particular — operators need to triage failed tasks regardless of which
//! flavor of admin they hold). Returns `403 FORBIDDEN` when neither role
//! matches and `401 UNAUTHORIZED` when no authenticated user is present.

use axum::extract::State;
use axum::http::StatusCode;
use axum::middleware::Next;
use axum::response::Response;
use oxy_authz::RequestPrincipal;

use crate::PlatformDatabase;
use crate::oxy_app_admin_guard::is_oxy_app_admin;

/// Mounted with `from_fn_with_state(platform, ..)`: `platform` is the platform
/// database port the app-admin half and the facts are read through.
pub async fn oxy_owner_or_app_admin_guard_middleware(
    State(platform): State<PlatformDatabase>,
    request: axum::http::Request<axum::body::Body>,
    next: Next,
) -> Result<Response, StatusCode> {
    let user = request
        .extensions()
        .get::<RequestPrincipal>()
        .cloned()
        .ok_or(StatusCode::UNAUTHORIZED)?;
    // Owner is a synchronous env-var check; app-admin hits the DB. Order the check so
    // owners (the more common admin caller) get the fast path and we only hit the DB
    // for non-owners.
    //
    // Read for the CALLER, so an API token without platform standing is not staff.
    let caller = crate::Caller::of_request(request.extensions(), &user);
    let legacy =
        crate::globals::is_global_owner(&caller) || is_oxy_app_admin(&*platform, &caller).await;

    // Platform tier through the shared model — see `Ring::GlobalAdminOrOwner` in
    // `oxy_authz`. `existing && unified`; the ring reads only the global flags.
    let facts = match crate::platform_db::connect(&*platform).await {
        Ok(db) => crate::loader::load_platform_facts(&db, &caller).await,
        Err(_) => None,
    };
    // The door records the caller's reach for everything behind it (`AdminScope`),
    // from the facts it just read: no handler reads the grant again.
    let mut request = request;
    crate::staff::admin_scope::AdminScope::insert_from_facts(
        request.extensions_mut(),
        facts.as_ref(),
        crate::globals::is_global_owner(&caller),
    );
    let allowed = match facts {
        Some(facts) => crate::enforce(
            "guard.oxy_owner_or_app_admin",
            &facts,
            crate::Action::PlatformOps,
            &crate::Resource::platform(),
            legacy,
        ),
        // Fail-safe: unknown standing (no connection, or the lookup errored) defers to
        // the legacy verdict rather than locking operators out.
        None => legacy,
    };

    if !allowed {
        return Err(StatusCode::FORBIDDEN);
    }
    Ok(next.run(request).await)
}
