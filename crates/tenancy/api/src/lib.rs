//! The Tenancy HTTP surface: who belongs to an org, and how orgs and their
//! workspaces come to exist.
//!
//! One bounded context, one crate (`internal-docs/domain-boundaries.md` S1).
//! It began as two sibling crates that split along the CALLER, not the
//! context — `oxy-api-onboarding` (an org admin creating a workspace) and
//! `oxy-api-partner-console` (a partner managing its client orgs) — which
//! left the org/workspace provisioning they share with nowhere to live but
//! `oxy-app`. Merged, that shared code had one owner, which is what let the
//! rest of tenancy (`organizations`, the org-team handlers, the org logo,
//! the staff console's org and workspace sections) move here too.
//!
//! `oxy-server` mounts it through the seams: [`routes`] and the onboarding /
//! partner-console routers through `SurfaceSeams::api`, onboarding's
//! workspace half and [`workspace_routes`] through `::workspace`, the staff
//! console's org and workspace sections through `::admin`
//! ([`admin_sections`]), and the documented operations through `::openapi`
//! ([`openapi`]).
//!
//! Since 2026-11-16 it also holds three leaves that were still in `oxy-app`'s
//! `server/api/`: the org's partner-publish consent switch
//! ([`partner_publish_consent`], under `/orgs/{org_id}`), and two
//! workspace-scoped reads of the org a workspace belongs to, its subdomain's
//! status ([`org_subdomain`]) and its uploaded logo ([`workspace_logo`]).

// Laying out `create_org`'s future takes 103 of rustc's default query depth of
// 128 at opt-level 3 (measured in #3476), and the `--release` build that produces
// the image takes more — a build PR CI never runs. Raised before it overflows there.
#![recursion_limit = "256"]

pub mod admin;
/// LLM API-key validation for onboarding's "test key" (from `oxy-llm`, depth G1).
pub mod llm_key_validation;
pub mod onboarding;
pub mod org_logo;
pub mod org_subdomain;
pub mod org_teams;
pub mod organizations;
pub mod partner_console;
pub mod partner_publish_consent;
pub mod workspace_logo;
pub mod workspace_provisioning;

use std::sync::Arc;

use axum::Router;
use axum::middleware::from_fn_with_state;
use axum::routing::{delete, get, patch, post};
use oxy_access::PlatformDatabase;
use oxy_access::org_context::org_middleware;
use oxy_custom_apps_contracts::caches::AppCacheInvalidation;
use oxy_shared::fleet_role::{RouteRole, RouteRoleDecl};
use oxy_surface_core::seams::AdminSection;

/// The [`AppCacheInvalidation`] port as a handler takes it: [`routes`],
/// [`partner_console::routes`] and [`admin_routes`] layer it on.
pub(crate) type Caches = axum::Extension<Arc<dyn AppCacheInvalidation>>;

/// The [`Caller`](oxy_access::Caller) behind a request's actor: its user
/// and the key or token it authenticated with — what every email-keyed
/// authorization door takes, so an API token's narrowing reaches it.
pub(crate) fn caller_of(actor: &oxy_surface_core::audit::RequestActor) -> oxy_access::Caller {
    oxy_access::Caller::of(&actor.user, actor.credential.as_ref())
}

/// The org-facing tenancy routes: the caller's orgs and invitations at the
/// root, and one org's settings, members, invitations, teams and app access
/// under `/orgs/{org_id}`.
///
/// Moved out of `oxy-app`'s `build_global_routes` / `build_org_routes` with
/// their middleware: the org subtree runs `org_middleware` (which resolves
/// `{org_id}` into the `OrgContext` the guards read). All Postgres, so all
/// FleetOk. The routes moved
/// in by #3460 take the FleetOk default; the consent switch, which left
/// `oxy-app` later, keeps the declaration `route_fleet` gave it
/// ([`route_roles`]).
///
/// Concrete over its own state (domain S1): `platform`, the platform database
/// port the org guards (`OrgAdmin`, `OrgOwner`, `WorkspaceAdmin`) read their
/// facts through, is the one piece of router state the handlers take. It is
/// applied here, so the router never names `AppState`; `org_middleware` is
/// mounted with the same port.
///
/// `caches` is the custom-app serve caches a membership, role, team, org or
/// app-access write clears once it commits ([`AppCacheInvalidation`]);
/// `oxy-server` hands it in, and every handler reads it as an `Extension`.
pub fn routes(platform: PlatformDatabase, caches: Arc<dyn AppCacheInvalidation>) -> Router {
    surface_routes(&platform)
        .with_state(platform)
        .layer(axum::Extension(caches))
}

/// [`routes`] before its state is applied.
fn surface_routes(platform: &PlatformDatabase) -> Router<PlatformDatabase> {
    Router::new()
        // Read-only. Customers do not create orgs: Oxy staff (`POST
        // /admin/orgs`) and partners (`POST /partners/{id}/orgs`) onboard them.
        .route("/orgs", get(organizations::list_orgs))
        .route("/invitations/mine", get(organizations::list_my_invitations))
        .route(
            "/invitations/{token}/accept",
            post(organizations::accept_invitation),
        )
        .merge(
            Router::new()
                .nest("/orgs/{org_id}", org_routes())
                .layer(from_fn_with_state(platform.clone(), org_middleware)),
        )
}

fn org_routes() -> Router<PlatformDatabase> {
    Router::new()
        .route(
            "/",
            get(organizations::get_org)
                .patch(organizations::update_org)
                .delete(organizations::delete_org),
        )
        .route(
            "/logo",
            get(org_logo::get_org_logo)
                .put(org_logo::upload_org_logo)
                .delete(org_logo::delete_org_logo),
        )
        .route("/members", get(organizations::list_members))
        .route(
            "/members/{user_id}",
            patch(organizations::update_member_role).delete(organizations::remove_member),
        )
        .route(
            "/invitations",
            post(organizations::create_invitation).get(organizations::list_invitations),
        )
        .route(
            "/invitations/bulk",
            post(organizations::create_bulk_invitations),
        )
        .route(
            "/invitations/{invitation_id}",
            delete(organizations::revoke_invitation),
        )
        .route(
            "/teams",
            get(org_teams::handlers::list_teams).post(org_teams::handlers::create_team),
        )
        .route(
            "/teams/{team_id}",
            get(org_teams::handlers::get_team)
                .patch(org_teams::handlers::update_team)
                .delete(org_teams::handlers::delete_team),
        )
        .route(
            "/teams/{team_id}/members",
            post(org_teams::handlers::add_team_member),
        )
        .route(
            "/teams/{team_id}/members/{user_id}",
            delete(org_teams::handlers::remove_team_member),
        )
        .merge(app_routes())
        .route(
            "/partner-publish-consent",
            get(partner_publish_consent::get_consent).put(partner_publish_consent::set_consent),
        )
}

/// Who can open an org's apps: the list, the grants, the resolved audience,
/// and the whole org's roles in one read.
fn app_routes() -> Router<PlatformDatabase> {
    Router::new()
        .route("/apps", get(org_teams::app_access::list_org_apps))
        .route(
            "/apps/{app_id}/access",
            get(org_teams::app_access::get_app_access).put(org_teams::app_access::set_app_access),
        )
        .route(
            "/apps/{app_id}/audience",
            get(org_teams::app_access::get_app_audience),
        )
        .route("/role-map", get(org_teams::app_access::get_org_role_map))
}

const fn fleet(path: &'static str) -> RouteRoleDecl {
    RouteRoleDecl {
        method: "*",
        path,
        role: RouteRole::FleetOk,
    }
}

/// Pod placement for [`routes`], relative to `/api`: the client's opt-in for
/// partner publishing (behind the subscription guard like the rest of the org
/// tree, as `build_org_routes` had it; the read takes `OrgAdmin`, the write the
/// strict officer guard), FleetOk
/// for every method as `oxy-app`'s `route_fleet` declared it (one Postgres row
/// and its audit). The rest of [`routes`] takes the FleetOk default.
pub fn route_roles() -> &'static [RouteRoleDecl] {
    const ROLES: &[RouteRoleDecl] = &[fleet("/orgs/{org_id}/partner-publish-consent")];
    ROLES
}

/// The workspace seam's share, merged inside `/api/{workspace_id}` (both
/// modes), where `build_workspace_routes` mounted them: the org subdomain's
/// read-only status (owner-only, in the handler) and the org's uploaded logo.
/// Both read Postgres only.
///
/// Needs no router state (domain S1): neither handler nor extractor reads any,
/// so the router is `Router<()>` and never names `AppState`.
pub fn workspace_routes() -> Router {
    Router::new()
        .route("/org-subdomain", get(org_subdomain::get_org_subdomain))
        .route("/logo", get(workspace_logo::get_workspace_logo))
}

/// Pod placement for [`workspace_routes`], relative to the workspace tree:
/// the two rows `oxy-app`'s `route_fleet` declared, method `*`, FleetOk.
pub fn workspace_route_roles() -> &'static [RouteRoleDecl] {
    const ROLES: &[RouteRoleDecl] = &[fleet("/org-subdomain"), fleet("/logo")];
    ROLES
}

/// The staff console's org and workspace administration, mounted under
/// `/api/admin` through the admin seam. The first section: all three (orgs,
/// workspaces, and an org's subdomain) sit behind `PlatformOrgs`, the
/// capability they had in `oxy-app`; `create_org` additionally asks for
/// `PlatformOrgCreate` inside the handler.
///
/// The second section is the partner registry (`/partners*`, the staff half of
/// [`partner_console`]), behind `PlatformPartners`, the capability it had in
/// `oxy-app` before the admin split (PR 2) moved `admin::partners` here.
/// The per-org data-plane provisioning fences (`PlatformOltp`,
/// `PlatformAirhouse`), the third and fourth sections here from the admin
/// split's PR 4, are `oxy_api_data_plane::admin_sections` since crate-depth
/// B2, beside the handlers they fence; `oxy-server` chains them right after
/// these.
///
/// None declares anything: the console's `/{*rest}` FleetOk wildcard places
/// them all, as before.
///
/// `caches`: what the org rename, delete and ownership transfer clear once
/// they commit ([`admin_routes`]).
pub fn admin_sections(caches: Arc<dyn AppCacheInvalidation>) -> Vec<AdminSection> {
    vec![
        AdminSection {
            capability: oxy_authz::Action::PlatformOrgs,
            reach: oxy_surface_core::seams::SectionReach::PerOrg,
            // Lifted into the console's tree: the section needs no router state.
            routes: admin_routes(caches).with_state(()),
            decls: vec![],
        },
        AdminSection {
            capability: oxy_authz::Action::PlatformPartners,
            // A partnership relates two orgs and the registry spans every one, so a
            // bounded grant gets no access (ruled 2026-10-03).
            reach: oxy_surface_core::seams::SectionReach::PlatformWide,
            routes: admin_partner_routes().with_state(()),
            decls: vec![],
        },
    ]
}

/// Relative to `/admin`. Its own function so the route catalog can seed it.
/// Needs no router state (domain S1); `caches` rides as an `Extension`.
pub fn admin_routes(caches: Arc<dyn AppCacheInvalidation>) -> Router {
    admin::orgs::router()
        .merge(admin::workspaces::router())
        .merge(admin::org_subdomains::router())
        .layer(axum::Extension(caches))
}

/// The partner registry, relative to `/admin`. Its own function (and its own
/// section) because it sits behind a different capability from
/// [`admin_routes`], and so the route catalog can seed it.
pub fn admin_partner_routes() -> Router {
    Router::new().merge(admin::partners::router())
}

/// The OpenAPI operations this crate documents, merged into the served
/// document by `oxy-server`. `/orgs` is one of the lookups an agent needs to
/// turn a customer into the ids everything else takes.
pub fn openapi() -> utoipa::openapi::OpenApi {
    utoipa_axum::router::OpenApiRouter::<()>::new()
        .routes(utoipa_axum::routes!(organizations::list_orgs))
        .into_openapi()
}

#[cfg(test)]
mod tests {
    use axum::body::Body;
    use axum::http::{Method, Request, StatusCode};
    use oxy_custom_apps_contracts::caches::AppCacheInvalidation;
    use oxy_shared::fleet_role::RouteRole;
    use std::sync::Arc;
    use tower::ServiceExt;

    /// The caches port for a router whose handlers these tests never reach.
    struct NoCaches;

    impl AppCacheInvalidation for NoCaches {
        fn access_changed(&self) {}
        fn app_changed(&self, _app_id: uuid::Uuid) {}
        fn org_changed(&self, _org_slug: &str) {}
        fn all_apps_changed(&self) {}
    }

    /// Customers do not create orgs — staff and partners onboard them — so
    /// `POST /orgs` is a 405: the path stays mounted for the list, and nothing
    /// handles the write. Moved from `oxy-app`'s router tests with the route.
    #[tokio::test]
    async fn self_serve_org_creation_is_not_mounted() {
        let router = super::routes(crate::workspace_ports::platform_db(), Arc::new(NoCaches));
        let req = Request::builder()
            .method("POST")
            .uri("/orgs")
            .body(Body::empty())
            .unwrap();
        let resp = router.oneshot(req).await.expect("oneshot");
        assert_eq!(
            resp.status(),
            StatusCode::METHOD_NOT_ALLOWED,
            "POST /orgs must not reach a handler"
        );
    }

    async fn trace(router: &axum::Router, uri: &str) -> StatusCode {
        router
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::TRACE)
                    .uri(uri)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap()
            .status()
    }

    /// The three routes that left `oxy-app` on 2026-11-16 were `route_fleet`
    /// there. Here the role is a declaration, so hold it: each is DECLARED
    /// FleetOk for every method, exactly once — not merely unclassified, which
    /// `classify` also answers FleetOk and is what a dropped row looks like.
    #[test]
    fn the_leaves_from_oxy_app_are_declared_fleet_ok_exactly_once() {
        for (declared, want) in [
            (
                super::route_roles(),
                vec!["/orgs/{org_id}/partner-publish-consent"],
            ),
            (
                super::workspace_route_roles(),
                vec!["/org-subdomain", "/logo"],
            ),
        ] {
            let got: Vec<_> = declared.iter().map(|d| d.path).collect();
            assert_eq!(got, want);
            for decl in declared {
                assert_eq!(
                    (decl.method, decl.role),
                    ("*", RouteRole::FleetOk),
                    "{}",
                    decl.path
                );
            }
        }
    }

    /// Moved from `oxy-app`'s `role_manifest_tests::org_subdomain_routes_are_fleet_ok`
    /// (its workspace half; the staff half, `/admin/orgs/{id}/subdomain`, is
    /// still `oxy-app`'s), which asked `classify` and would now pass on the
    /// FleetOk default. Classified against this crate's declarations, as the
    /// served router installs them, so a dropped row fails. The logo and the
    /// consent switch are held the same way.
    #[test]
    fn the_leaves_classify_fleet_ok_against_their_declarations() {
        use oxy_surface_core::pods::role_manifest::declared_role_in;
        let id = "d9830be4-c6a4";
        let api: Vec<_> = super::route_roles()
            .iter()
            .map(|d| (d.method, format!("/api{}", d.path), d.role))
            .collect();
        let ws: Vec<_> = super::workspace_route_roles()
            .iter()
            .map(|d| (d.method, format!("/api/{{workspace_id}}{}", d.path), d.role))
            .collect();
        for (decls, method, uri) in [
            // Customer read-only status (workspace-scoped). Postgres only (read
            // workspace -> org, then the `org_subdomains` row), no workspace FS,
            // so any replica serves it, like `oxy-access`. See
            // `internal-docs/org-subdomain-infra.md`.
            (&ws, "GET", format!("/api/{id}/org-subdomain")),
            (&ws, "GET", format!("/api/{id}/logo")),
            (
                &api,
                "GET",
                format!("/api/orgs/{id}/partner-publish-consent"),
            ),
            (
                &api,
                "PUT",
                format!("/api/orgs/{id}/partner-publish-consent"),
            ),
        ] {
            assert_eq!(
                declared_role_in(decls, method, &uri),
                Some(RouteRole::FleetOk),
                "{method} {uri} must match a FleetOk declaration"
            );
        }
    }

    /// A declaration with no route behind it (or a route moved without its
    /// declaration) leaves the two lists disagreeing. TRACE, which no route
    /// here takes, answers 405 from a mounted path and 404 from an unmounted
    /// one, without running a handler. The consent switch sits behind the org
    /// middleware, which answers first for an org it cannot parse, so it is
    /// probed through the served router in `oxy-server` instead.
    #[tokio::test]
    async fn the_workspace_routes_are_mounted() {
        let router = super::workspace_routes();
        for uri in ["/org-subdomain", "/logo"] {
            assert_eq!(
                trace(&router, uri).await,
                StatusCode::METHOD_NOT_ALLOWED,
                "{uri}: not mounted"
            );
        }
        assert_eq!(
            trace(&router, "/nothing-mounts-this").await,
            StatusCode::NOT_FOUND,
            "control"
        );
    }
}

#[cfg(test)]
#[path = "../../../server/src/workspace_ports.rs"]
// The real workspace ports (depth G5b): oxy-server's opener and DuckDB pool.
#[allow(dead_code)]
mod workspace_ports;
