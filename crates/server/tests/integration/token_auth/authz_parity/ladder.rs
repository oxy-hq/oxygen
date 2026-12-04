//! The role ladder: the workspace role the workspace middleware derives
//! (`resolve_effective_role`: the org role, raised by a `workspace_members`
//! row and never lowered by one, then capped at the credential's ceiling),
//! asked through `workspace_access_middleware` under the served auth stack,
//! around routes that take the real role guards and one that reports the
//! role itself.
//!
//! Asked under each persona's session, and under a personal token granted
//! the workspace at each ceiling for the personas whose role a ceiling can
//! move (`cap_workspace_role`).

use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Router, middleware};
use contracts_authz::workspace_role::EffectiveWorkspaceRole;
use oxy_authz::RoleCeiling;
use oxy_server_authz::role_guards::{WorkspaceAdmin, WorkspaceEditor};
use oxy_workspace_runtime::request::workspace_context::workspace_access_middleware;

use super::super::stack::{Reach, mint, workspace_grant};
use super::seed::{ORG, OTHER_WS, PERSONAS, WS};
use super::{Snapshot, World, http_callers, put, send, status};

/// The workspace tree: reach it, edit in it, administer it, and the role.
fn tree() -> Router {
    let inner = Router::new()
        .route("/read", get(|| async { StatusCode::NO_CONTENT }))
        .route(
            "/write",
            post(|_: WorkspaceEditor| async { StatusCode::NO_CONTENT }),
        )
        .route(
            "/manage",
            post(|_: WorkspaceAdmin| async { StatusCode::NO_CONTENT }),
        )
        .route(
            "/role",
            // The workspace role and the org row the middleware leaves for the
            // handler, both after the credential's ceiling.
            get(
                |role: EffectiveWorkspaceRole,
                 axum::Extension(org): axum::Extension<entity::org_members::Model>| async move {
                    format!("{} org={:?}", role.0.as_str(), org.role)
                },
            ),
        )
        .layer(middleware::from_fn_with_state(
            oxy_server_authz::enforcer(),
            workspace_access_middleware,
        ))
        .with_state(crate::workspace_ports::platform_db());
    oxy_server::router::api_auth_layers(Router::new().nest("/{workspace_id}", inner))
}

/// The four doors, as cells of `who` under `credential`.
async fn ask(
    router: &Router,
    snap: &mut Snapshot,
    who: &str,
    credential: &str,
    headers: &[(&str, String)],
) {
    for (method, path) in [
        ("GET", "/read"),
        ("POST", "/write"),
        ("POST", "/manage"),
        ("GET", "/role"),
    ] {
        let (code, body) = send(router, method, &format!("/{WS}{path}"), headers, None).await;
        let value = if path == "/role" && code == StatusCode::OK {
            format!("200 {body}")
        } else {
            status(code)
        };
        let action = format!(
            "{credential} {}",
            if method == "GET" {
                path.to_string()
            } else {
                format!("POST {path}")
            }
        );
        put(snap, "ladder", who, &action, value);
    }
    if credential != "session" {
        return;
    }
    // Another org's workspace: reached only by its members.
    let (code, body) = send(router, "GET", &format!("/{OTHER_WS}/role"), headers, None).await;
    let value = if code == StatusCode::OK {
        format!("200 {body}")
    } else {
        status(code)
    };
    put(
        snap,
        "ladder",
        who,
        &format!("{credential} other_org /role"),
        value,
    );
}

/// The personas a ceiling can move, and the ceilings.
const CEILINGS: [(&str, RoleCeiling); 4] = [
    ("viewer", RoleCeiling::Viewer),
    ("member", RoleCeiling::Member),
    ("admin", RoleCeiling::Admin),
    ("owner", RoleCeiling::Owner),
];
const CAPPED: &[&str] = &[
    "org_owner",
    "org_admin",
    "org_member",
    "member+ws_admin",
    "member+ws_owner",
    "admin+ws_viewer",
];

pub(super) async fn cells(world: &World, snap: &mut Snapshot) {
    let router = tree();
    for who in http_callers() {
        ask(&router, snap, who, "session", &world.headers(who)).await;
    }
    for p in PERSONAS.iter().filter(|p| CAPPED.contains(&p.key)) {
        for (name, ceiling) in CEILINGS {
            let (_, secret) = mint(
                &world.db,
                p.user_id(),
                Reach::granted(vec![workspace_grant(ORG, WS, ceiling)]),
            )
            .await;
            let bearer = vec![("authorization", format!("Bearer {secret}"))];
            ask(&router, snap, p.key, &format!("token@{name}"), &bearer).await;
        }
    }
}
