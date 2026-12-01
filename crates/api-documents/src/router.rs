//! Where this crate's routes mount, and which pod may serve them.
//!
//! Two halves, both merged at the protected-tree root by `oxy-server` through
//! the `extra_api_routes` seam — the same place `build_global_routes` sat when
//! these lived in `oxy-app`, so they inherit the standard auth stack from
//! `apply_middleware` rather than reproducing it.

use agentic_ports::drivers::AgenticDrivers;
use axum::Router;
use axum::middleware::from_fn;
use axum::routing::{get, patch, post};
use oxy_app_core::sub_states::RuntimePorts;
use oxy_server_authz::org_context::org_middleware;
use oxy_shared::fleet_role::RouteRoleDecl;

use crate::{ask, ask_sessions, categories, handlers, manage, review, search, shelf, versions};

/// Every document route: the read side at the root, the manage side under
/// `/orgs/{org_id}`. `drivers` answers the ask (`/documents/ask`):
/// `oxy-server` builds this router once it has them (its `driver_seams`, depth
/// agentic-4 B2).
///
/// Concrete over this surface's own state (domain S1, decided 2026-12-01):
/// `state` is applied here, so the handlers' code is generated in this crate,
/// not in the crate that mounts it. The state is exactly what the handlers and
/// extractors take, never `AppState`: today [`RuntimePorts`], which
/// `/documents/ask` builds its runtime host from. `oxy-server` builds it from
/// its `AppState` at the mount (`RuntimePorts::from_ref`).
pub fn routes(drivers: &AgenticDrivers, state: RuntimePorts) -> Router {
    surface_routes(drivers).with_state(state)
}

/// [`routes`] before its state is applied: what the tests build without a
/// state value.
fn surface_routes(drivers: &AgenticDrivers) -> Router<RuntimePorts> {
    Router::new()
        .merge(read_routes(drivers))
        .nest("/orgs/{org_id}", org_routes())
}

/// The routes in [`routes`] that may not take the FleetOk default.
///
/// Stated here because `oxy-app` owns `RoleRouter` and cannot see these
/// handlers — the same reason `oxy-api-tenancy`'s `onboarding` module carries `route_roles()`.
/// Paths are absolute: `oxy-server` merges this crate at the protected-tree
/// root, so there is no prefix to join.
///
/// Empty: every route here is Postgres for the rows and a presigned
/// object-store URL for the bytes, and `ask` reads its agent from the compiled
/// revision (`DocumentAgent::resolve`, `ConfigManager::agent_by_ref`), so all of
/// them take the FleetOk default. The seam stays so a future route that does
/// need a Factory has somewhere to say so.
pub fn route_roles() -> &'static [RouteRoleDecl] {
    &[]
}

/// Documents — read side. NOT nested under `/orgs/{org_id}`, and that is the
/// whole reason these exist at the root: nesting would put `org_middleware` in
/// front, which rejects exactly the frontline workers a Knowledge base is for.
/// The `org_id` therefore arrives as a query parameter and is checked, never
/// trusted, by `visibility::resolve_standing`.
fn read_routes(drivers: &AgenticDrivers) -> Router<RuntimePorts> {
    Router::new()
        .route("/documents", get(handlers::list))
        // Static segment, so the router matches it ahead of `/documents/{id}`
        // rather than reading "search" as a document id.
        .route("/documents/search", get(search::search))
        // The one document route that is NOT on the fleet (see `route_roles`).
        // Kept a separate route from `/documents/search` precisely so that pin
        // does not spread to every search in the product — see `ask`.
        .route(
            "/documents/ask",
            post(ask::ask_with(drivers.analytics.clone())),
        )
        // The session store, one segment deeper and on the OTHER side of the
        // fleet split. These read and write Postgres and nothing else, so
        // looking back at what you asked survives the ide restarting even
        // though asking again does not.
        .route(
            "/documents/ask/sessions",
            get(ask_sessions::list).post(ask_sessions::create),
        )
        .route(
            "/documents/ask/sessions/{id}",
            get(ask_sessions::read).delete(ask_sessions::delete),
        )
        .route("/documents/{id}", get(handlers::get))
        .route("/documents/{id}/download", get(handlers::download))
        .route("/documents/{id}/versions", get(versions::list))
        // Reading ONE version — the half the history list could not reach.
        .route("/documents/{id}/versions/{version_no}", get(versions::read))
        .route(
            "/documents/{id}/versions/{version_no}/download",
            get(versions::download),
        )
        .route("/document-folders", get(handlers::list_folders))
        .route("/document-categories", get(categories::list))
        // Favoriting is a personal act on something the caller can already
        // read, so it sits with the reads and takes no org on the path.
        .route(
            "/documents/{id}/favorite",
            post(shelf::favorite).delete(shelf::unfavorite),
        )
}

/// Documents — manage side. Nested under `/orgs/{org_id}` because the
/// `OrgAdmin` extractor needs the org on the path, and because these are the
/// writes. `every_org_scoped_document_write_takes_the_orgadmin_extractor`
/// reads THIS function and every signature it names — being inside it is what
/// puts a handler under that rule.
///
/// Carries `org_middleware`, as oxy-app's `build_org_routes` (where these used
/// to live) did: it inserts the `OrgContext` the `OrgAdmin` extractor reads.
fn org_routes() -> Router<RuntimePorts> {
    Router::new()
        .route("/document-folders", post(manage::create_folder))
        .route("/document-categories", post(categories::create))
        .route(
            "/document-categories/{category_id}",
            patch(categories::rename).delete(categories::delete),
        )
        .route(
            "/document-folders/{folder_id}",
            patch(manage::update_folder).delete(manage::trash_folder),
        )
        .route(
            "/document-folders/{folder_id}/restore",
            post(manage::restore_folder),
        )
        .route("/documents", post(manage::create_document))
        .route(
            "/documents/{document_id}",
            patch(manage::update_document).delete(manage::trash_document),
        )
        .route(
            "/documents/{document_id}/restore",
            post(manage::restore_document),
        )
        .route("/documents/{document_id}/review", post(review::decide))
        .route(
            "/documents/{document_id}/pin",
            post(shelf::pin).delete(shelf::unpin),
        )
        .route("/documents/{document_id}/versions", post(versions::create))
        .route(
            "/documents/{document_id}/versions/{version_no}/confirm",
            post(versions::confirm),
        )
        .layer(from_fn(org_middleware))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// axum 0.8 checks for route conflicts eagerly as a router is built, so
    /// constructing it is enough to catch a duplicate path within this surface.
    #[test]
    fn routes_build_without_conflict() {
        let _ = surface_routes(&agentic_pipeline::drivers::PipelineDrivers::detached());
    }

    /// The surface builds from its own state alone (domain S1): every handler,
    /// `/documents/ask` included, is a `Handler` for [`RuntimePorts`], with no
    /// `AppState` in sight, or this does not compile. A handler that comes to
    /// need another piece of router state must add it to this surface's state
    /// type, where the mount in `oxy-server` has to supply it.
    #[test]
    fn routes_build_from_the_surface_state_alone() {
        let _: Router<RuntimePorts> =
            surface_routes(&agentic_pipeline::drivers::PipelineDrivers::detached());
    }

    /// Reproduce the merge point against a stand-in of oxy-app's protected
    /// root, which nests its own `/orgs/{org_id}` tree. A collision then
    /// surfaces here, where axum panics eagerly on `.merge`, instead of as a
    /// boot panic. Keep the stand-in in sync with `build_global_routes`.
    #[test]
    fn merges_into_the_protected_root_without_conflict() {
        async fn h() {}
        let _root: Router<RuntimePorts> = Router::new()
            .route("/work", get(h))
            .nest("/orgs/{org_id}", Router::new().route("/members", get(h)))
            .merge(surface_routes(
                &agentic_pipeline::drivers::PipelineDrivers::detached(),
            ));
    }
}
