//! `x-oxy-fn-as-role: member`: try a function as a member of the app.
//!
//! A dev sandbox runs its developer as an admin, so nobody can see what a
//! member sees without a second account. This header lowers the caller to
//! `member` **for that one request**, on both things an author wants to test:
//! `ctx.user.appRole` (and the reach derived from it) and the function's
//! `access` gate.
//!
//! - **Only ever lowers.** `member` is the only value. It never raises: a
//!   member stays a member and a caller with no standing stays without it
//!   (`viewer_facts::lowered`). It never changes who the user is: `id`,
//!   `email`, `orgRole`, `teams` and `positions` are the caller's own.
//! - **Only on a `dev-<handle>` sandbox.** Production and staging *refuse* the
//!   call (403 `AsRoleNotAllowed`) instead of ignoring the header. Honouring it
//!   there would be wrong, and ignoring it would be worse in practice: an
//!   author who believes they are looking at the member view would be looking
//!   at the admin one and conclude the wrong thing. A refusal costs the sender
//!   nothing they did not ask for, and cannot be used against anyone else: the
//!   header lowers, so there is nothing to protect.
//! - **A value other than `member` is refused on a sandbox** (400
//!   `AsRoleInvalid`), `admin` included: the header never raises.
//! - **A lowered call is never answered from, or kept in, the result cache**
//!   (`cache.ttlSeconds`): that cache is keyed by user, and an admin's answer
//!   must not be what the member view reads.
//!
//! Never reaches app code: `x-oxy-*` is stripped from the headers a function
//! sees (`sanitize_request_headers`).

use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use oxy_surface_core::custom_app_environment::AppEnvironment;

use super::json_error;

/// The request header, and its only value.
pub(super) const HEADER: &str = "x-oxy-fn-as-role";
const MEMBER: &str = "member";

/// Whether this call asked to be a member. `Err` is the refusal.
pub(super) fn requested(
    headers: &HeaderMap,
    environment: &AppEnvironment,
) -> Result<bool, Response> {
    let Some(raw) = headers.get(HEADER) else {
        return Ok(false);
    };
    if !matches!(environment, AppEnvironment::Dev { .. }) {
        return Err(json_error(
            StatusCode::FORBIDDEN,
            "AsRoleNotAllowed",
            &format!(
                "{HEADER} is honoured only on a dev-<handle> sandbox; this call is for {}. Remove \
                 the header, or call the sandbox with --app-env dev-<handle>",
                environment.name()
            ),
        ));
    }
    let value = raw.to_str().unwrap_or("").trim();
    if value.eq_ignore_ascii_case(MEMBER) {
        return Ok(true);
    }
    Err(json_error(
        StatusCode::BAD_REQUEST,
        "AsRoleInvalid",
        &format!("{HEADER} can only lower the caller: its one value is `{MEMBER}`"),
    ))
}

#[cfg(test)]
#[path = "as_role_tests.rs"]
mod tests;
