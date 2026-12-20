//! A function's `access` at the route door: refused before an invocation row,
//! a rate-limit slot, a cache lookup or an isolate. The vocabulary and its
//! rules are `oxy_custom_apps::function_access`; this is where a call meets
//! them.
//!
//! The answer is the one `ctx.user.appRole` would have given the same call
//! (`viewer_facts::app_role_of`, the model's `Ring::AppAdmin`), including a
//! sandbox's `x-oxy-fn-as-role: member`, so what an author sees in
//! `ctx.user.appRole` and what the gate does cannot differ. A function that
//! declares no `access` costs nothing here: no read is made for it.
//!
//! Ahead of the result cache and an idempotent replay, as the device gate is:
//! neither may hand a caller what a call they could not make produced.

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use oxy_custom_apps::authenticate::AuthOutcome;
use oxy_custom_apps::function_access::{self, FunctionAccess};
use oxy_custom_apps_runtime::function_ctx::CtxIdentityKind;
use tracing::{error, warn};

use super::pipeline::Admitted;
use super::read_plane::viewer_facts::{RoleAsk, app_role_of};

/// `Ok` when the function states no `access` or the caller meets it.
pub(super) async fn gate(
    db: &sea_orm::DatabaseConnection,
    outcome: &AuthOutcome,
    admitted: &Admitted,
    function_name: &str,
    as_member: bool,
) -> Result<(), Response> {
    let access = FunctionAccess::of_spec(admitted.manifest_json.as_ref());
    if access == FunctionAccess::Anyone {
        return Ok(());
    }
    let kind = if outcome.device.is_some() {
        CtxIdentityKind::Device
    } else {
        CtxIdentityKind::User
    };
    let role = app_role_of(
        db,
        &outcome.caller,
        &outcome.app,
        &admitted.resolved.environment,
        RoleAsk { kind, as_member },
    )
    .await
    .unwrap_or_else(|e| {
        // Fails closed, as the role it gates on does: no role admits no one.
        error!("app role lookup failed for the access gate of {function_name}: {e}");
        None
    });
    if access.admits(role) {
        return Ok(());
    }
    warn!(
        app = %outcome.app.id,
        org = %outcome.app.org_id,
        user = %outcome.user_id,
        function = function_name,
        environment = %admitted.resolved.environment.name(),
        lowered = as_member,
        "function refused: its `access` is `{}` and the caller is not an app admin",
        function_access::ADMIN,
    );
    Err(refusal(function_name, access))
}

/// Why a call or a delivered send made for a person does not run this
/// function, or `None` to run it. `ctx.apps.call` and a send run the callee as
/// the person behind them, with that person's own app role, so the route's
/// gate would be walked around through another app. Publish refuses `access`
/// beside `callable`; this keeps a stored build that holds the pair closed.
/// A run with no person is the system and is not asked.
pub(super) fn person_run_refusal(
    admitted: &Admitted,
    for_a_person: bool,
    function_name: &str,
) -> Option<String> {
    let access = FunctionAccess::of_spec(admitted.manifest_json.as_ref());
    if !access.refuses_a_person_run(for_a_person) {
        return None;
    }
    warn!(
        function = function_name,
        environment = %admitted.resolved.environment.name(),
        "function refused: it declares `access`, and a call or send made for a person does \
         not pass a route gate",
    );
    Some(format!(
        "function '{function_name}' declares `access`, which gates its route: it cannot be \
         called or sent to for a person"
    ))
}

/// `403 FunctionAccessDenied`: the stable answer a client branches on. It
/// names the function and the access it declares, and nothing about the caller.
fn refusal(function_name: &str, access: FunctionAccess) -> Response {
    let (declared, message) = match access {
        FunctionAccess::Unrecognised => (
            "unrecognised",
            format!(
                "function '{function_name}' declares an `access` this release does not know, so \
                 no one may call it; re-publish with `\"access\": \"admin\"` or none"
            ),
        ),
        FunctionAccess::Admin | FunctionAccess::Anyone => (
            function_access::ADMIN,
            format!(
                "function '{function_name}' declares `access: \"admin\"`: only an app admin may \
                 call it"
            ),
        ),
    };
    (
        StatusCode::FORBIDDEN,
        axum::Json(serde_json::json!({
            "error": "FunctionAccessDenied",
            "message": message,
            "function": function_name,
            "access": declared,
        })),
    )
        .into_response()
}

#[cfg(test)]
#[path = "access_gate_tests.rs"]
mod tests;
