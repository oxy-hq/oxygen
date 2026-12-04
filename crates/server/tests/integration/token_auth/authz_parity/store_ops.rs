//! The store-ops app's access paths, asked of the functions the serving path
//! calls (a page, an asset and a `/fn` call all go through the first):
//!
//! - `open`: `user_can_access_app`, the gate every app-keyed surface asks
//!   (`shipped && allows(AppAccess)`).
//! - `appRole`: `resolve_app_role`, what `ctx.user.appRole` reports and what a
//!   Function gates its admin screens on.
//! - `reach`: `reach_of_viewer`, `ctx.user.reach` over the org's places.
//! - `fn_role`: `resolve_effective_role`, the workspace role a Function's
//!   queries run under (`FunctionQueryExecutor::resolve_caller_role`).
//!
//! The caller is built as the custom-app path builds it, from the user row.
//! The function isolate itself is not run: what it is handed is what these
//! return. Every pair is asked once: the access verdict and the no-role memo
//! are process-wide caches, and a second ask would read the first answer.

use entity::{apps, users};
use oxy_app_core::operating_graph::reach::Reach;
use oxy_auth::types::AuthenticatedUser;
use oxy_workspace_runtime::request::workspace_context::{
    WorkspaceAccessError, resolve_effective_role,
};
use sea_orm::EntityTrait;

use super::seed::{APPS, AppShape, ORG, PERSONAS, STORE_A, STORE_B, WS};
use super::{Snapshot, World, put};

pub(super) async fn cells(world: &World, snap: &mut Snapshot) {
    let membership = oxy_tenancy::membership::OrgMembership::new(world.db.clone());
    let reads = oxy_custom_apps::reach::StandingReads {
        db: &world.db,
        tenancy: &membership,
    };
    gate_cells(world, snap).await;
    // A deleted user is refused when the request is authenticated (the gate
    // cells above), before any of these is asked; asking them directly
    // would pin answers no request can reach.
    for p in PERSONAS.iter().filter(|p| !p.deleted) {
        let user = users::Entity::find_by_id(p.user_id())
            .one(&world.db)
            .await
            .expect("read persona")
            .expect("persona seeded");
        let caller = oxy_server_authz::Caller::from_user(&AuthenticatedUser::from(user));
        let caller = caller.as_contract();
        for shape in APPS {
            let app = app(world, shape).await;
            let open =
                match oxy_custom_apps::auth::user_can_access_app(&world.db, caller, &app).await {
                    Ok(true) => "allow".to_string(),
                    Ok(false) => "deny".to_string(),
                    Err(e) => format!("error {e}"),
                };
            put(
                snap,
                "store_ops",
                p.key,
                &format!("open {}", shape.key),
                open,
            );
            let role = match oxy_custom_apps::auth::resolve_app_role(&world.db, caller, &app).await
            {
                Ok(Some(role)) => role.to_string(),
                Ok(None) => "none".to_string(),
                Err(e) => format!("error {e}"),
            };
            put(
                snap,
                "store_ops",
                p.key,
                &format!("appRole {}", shape.key),
                role,
            );
            let reach = oxy_api_custom_apps::custom_apps_gates::reach_of_viewer(
                reads,
                ORG,
                caller,
                WS,
                Some(shape.id),
            )
            .await;
            put(
                snap,
                "store_ops",
                p.key,
                &format!("reach {}", shape.key),
                render(&reach),
            );
        }
        let fn_role = match resolve_effective_role(&world.db, WS, ORG, caller).await {
            Ok((membership, role, global_override)) => format!(
                "{} org={:?} override={global_override}",
                role.as_str(),
                membership.role
            ),
            Err(WorkspaceAccessError::Status(code)) => format!("refused {}", code.as_u16()),
            Err(WorkspaceAccessError::AssumeRequired { .. }) => "assume_required".to_string(),
        };
        put(snap, "store_ops", p.key, "fn_role", fn_role);
    }
}

/// The data plane's gate (`check_custom_app_gates`, behind `/query`, the
/// ask and every other custom-app data endpoint), with the persona's session
/// as the request carries it: authentication, the user lookup, and the
/// workspace verdict, in the order the request meets them.
async fn gate_cells(world: &World, snap: &mut Snapshot) {
    for who in super::http_callers() {
        let mut headers = axum::http::HeaderMap::new();
        for (name, value) in world.headers(who) {
            headers.insert(name, value.parse().expect("header value"));
        }
        let verdict = match oxy_custom_apps::gate::check_custom_app_gates(
            &headers,
            WS,
            oxy_api_custom_apps::gate_auth(),
        )
        .await
        {
            Ok(_) => "allow".to_string(),
            Err(e) => {
                let variant = format!("{e:?}");
                let name = variant
                    .split(['{', '(', ' '])
                    .next()
                    .unwrap_or("")
                    .to_string();
                format!("refused {} {name}", e.status())
            }
        };
        put(snap, "store_ops", who, "data-plane gate", verdict);
    }
}

async fn app(world: &World, shape: AppShape) -> apps::Model {
    apps::Entity::find_by_id(shape.id)
        .one(&world.db)
        .await
        .expect("read app")
        .expect("app seeded")
}

/// A reach with its places named, not by id.
fn render(reach: &Reach) -> String {
    let places: Vec<&str> = reach
        .locations
        .iter()
        .map(|id| match *id {
            id if id == STORE_A => "store_a",
            id if id == STORE_B => "store_b",
            _ => "other",
        })
        .collect();
    match (reach.everywhere, reach.via) {
        (true, via) => format!("everywhere via={} at={places:?}", via.unwrap_or("?")),
        (false, _) if places.is_empty() => "nowhere".to_string(),
        (false, _) => format!("only {places:?}"),
    }
}
