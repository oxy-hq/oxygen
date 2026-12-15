//! The request-facing half of custom-app access control: the auth flow every
//! handler calls ([`authenticate_and_authorize`]) and its outcome. They take
//! the request's headers and run the shared serve resolver
//! ([`resolve`](crate::resolve)), so they sit beside it rather than with the
//! decisions in [`auth`](crate::auth).

use entity::{app_members, apps};
use tracing::error;
use uuid::Uuid;

use crate::auth::resolve_app_role;

// ── Auth helper ──────────────────────────────────────────────────────────────

/// Narrow an [`AuthOutcome`] from "may open this app" to "may operate it".
///
/// [`authenticate_and_authorize`] ends at [`user_can_access_app`](crate::auth::user_can_access_app), which for a
/// default-visibility published app is true for **every member of the owning
/// org** — the app's ordinary viewers. That is the right gate for the bundle's
/// own bytes. It is the wrong gate for anything that exposes the app's
/// *operator-facing* internals: server-side `ctx.log()` output (which routinely
/// carries query results and upstream API responses the author printed while
/// debugging), and client stacks resolved against source maps (original file
/// paths and function names). An app's data is what it chose to show a viewer;
/// its log output is not, and "the same gate the app's own data already has" is
/// not a defence for the second one.
///
/// The verdict comes from `oxy-authz`'s `Ring::AppAdmin` via
/// [`resolve_app_role`] — never a hand-rolled staff/owner check here — so it
/// already covers Oxy staff, the org owner and an app-admin row.
///
/// `platform` is the platform database the role is read from (domain CA10).
pub async fn require_app_admin(
    outcome: &AuthOutcome,
    platform: &crate::PlatformDatabase,
) -> Result<(), http::StatusCode> {
    let db = platform.connect().await.map_err(|e| {
        error!("db connect failed for app-admin check: {e}");
        http::StatusCode::INTERNAL_SERVER_ERROR
    })?;
    let role = resolve_app_role(&db, &outcome.caller, &outcome.app)
        .await
        .map_err(|e| {
            error!("app role lookup failed: {e}");
            http::StatusCode::INTERNAL_SERVER_ERROR
        })?;
    if role == Some(app_members::ROLE_ADMIN) {
        Ok(())
    } else {
        Err(http::StatusCode::FORBIDDEN)
    }
}

/// What the auth flow returns on success.
pub struct AuthOutcome {
    pub app: apps::Model,
    /// The builds the app's environments serve, from the same cached
    /// resolution as `app`: what a hot path (`/fn`) resolves production from
    /// without a query of its own.
    pub environments: crate::env_resolve::EnvironmentBuilds,
    /// The builds the row serves and whose they are (`crate::catalog`): the
    /// row's own for an `s3` app, its catalog app's for an install. What `/fn`
    /// runs from.
    pub serving: crate::catalog::ServingBuilds,
    pub user_id: Uuid,
    /// `None` for a frontline worker enrolled without a mailbox. Reaches an
    /// app as `ctx.user.email`, so an app that assumes a string gets `null`
    /// rather than `""` — the difference between "has no address" and "has an
    /// address that is empty" is exactly what a notification feature needs.
    pub user_email: Option<String>,
    /// `users.name`. Display identity, carried so a function reading
    /// `ctx.user.name` doesn't have to take the client's word for it — the whole
    /// value of server-side identity is that it can't be spoofed by the caller.
    pub user_name: String,
    /// `users.picture`, when they have one.
    pub user_picture: Option<String>,
    pub is_staff: bool,
    /// The user with the credential the request arrived with — what every
    /// further authorization question about this request must be asked of, so
    /// an API token's grants and standing flags hold on the custom-app paths too.
    ///
    /// For a [`Self::device`] call this is a caller with **no** standing: the
    /// device's id, no email, no credential. Every ring a person could hold
    /// refuses it (no membership, grant or staff row names that id), which is
    /// the fail-closed default for anything downstream that asks it.
    pub caller: oxy_authz::Caller,
    /// Set when a bound frontline device called with its own device token
    /// (`device::admit`) rather than a person. `user_id` is then the device's
    /// id — never a `users.id` — `user_email` is `None` and `user_name` the
    /// device's label.
    pub device: Option<DevicePrincipal>,
}

/// The frontline device behind a route call, as the device gate admitted it:
/// bound, unrevoked, holding the secret its token was minted from, of the
/// app's org, and granted this app.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DevicePrincipal {
    pub id: uuid::Uuid,
    pub org_id: uuid::Uuid,
    pub location_id: Option<uuid::Uuid>,
    pub name: String,
}

/// Authenticate the request and confirm the caller has access to
/// (org, app). Returns the app row + user info on success; an HTTP
/// status on any failure.
///
/// One call into the shared resolver (`custom_apps_serve::resolve`), so the
/// function, health, debug, logs and availability surfaces run the same
/// cached chain the bundle path does: user, rows and verdict all from the
/// 60 s caches, zero queries on a warm replica. The statuses are the
/// resolver's refusals, unchanged: a credential naming nobody is `401`; an
/// unknown org or app, or one outside an API token's grant, is `404`; a known
/// app the caller may not open is `403`.
///
/// Access is decided by the production rule whatever environment the request
/// addresses — a surface that serves a non-production environment asks
/// `may_open_environment` itself afterwards, as `/fn` does.
///
/// `sandbox_agent` is this caller's answer to a sandbox agent token. `/fn` and
/// `/logs` admit one; `/errors`, `/debug`, `/health` and `/availability` share
/// this function and refuse it, which is why the answer is an argument and not
/// a property of the function (sandbox agent credential design §3.1).
///
/// `auth` is what the request is authenticated through and
/// [`AuthOutcome::caller`] built with, which the surface supplies.
pub async fn authenticate_and_authorize(
    headers: &http::HeaderMap,
    org_slug: &str,
    app_slug: &str,
    sandbox_agent: oxy_authz::SandboxAgent,
    auth: crate::gate_user::GateAuth,
) -> Result<AuthOutcome, http::StatusCode> {
    let request = crate::resolve::resolve_app_request(
        headers,
        (org_slug, app_slug),
        sandbox_agent,
        &oxy_shared::custom_app_environment::AppEnvironment::Production,
        auth,
    )
    .await
    .map_err(|refusal| refusal.status())?;
    let user = request.user;
    Ok(AuthOutcome {
        app: request.app,
        environments: request.environments,
        serving: request.serving,
        user_id: user.id,
        user_email: user.email,
        user_name: user.name,
        user_picture: user.picture,
        is_staff: request.is_staff,
        caller: request.caller,
        device: None,
    })
}

/// Authorize a frontline device's call to `(org_slug, app_slug)`: the device
/// the token gate already resolved (`oxy_authn::frontline_device_token`) —
/// bound, unrevoked, holding the secret its token was minted from.
///
/// The shipped rule is the app being of the device's org **and** a grant row
/// (`org_kiosk_device_apps`) naming it, read now, uncached, so a removed
/// grant holds on the next call. It is ANDed with the model,
/// `oxy_authz::KioskDeviceReach::allows(KioskDeviceCall, ..)`, which can only
/// subtract. An unknown org or app, another org's app and an ungranted app
/// all answer the same `404`: a device learns nothing about apps it may not
/// call.
///
/// The outcome's `caller` has **no** standing — the device's id, no email, no
/// credential — so anything downstream that asks it a person's question is
/// refused. `user_id` is the device's id; the run keys its rate limit,
/// result cache and idempotency on it, per device.
pub async fn authorize_device(
    db: &sea_orm::DatabaseConnection,
    (org_slug, app_slug): (&str, &str),
    device: DevicePrincipal,
    authz: std::sync::Arc<dyn oxy_authz::AuthzEnforcer>,
) -> Result<AuthOutcome, http::StatusCode> {
    use sea_orm::{ColumnTrait, EntityTrait, QueryFilter, QuerySelect};
    let resolved = crate::resolve::resolve_rows(db, org_slug, app_slug)
        .await
        .map_err(|refusal| refusal.status())?;
    // The app-side term of `shipped_app_access` holds for a device too: an app
    // nobody has published is no device's to call. A precondition rather than
    // a term of `existing_allow`, because the model below knows nothing of
    // publication and would disagree on every call to a granted draft.
    if resolved.app.published_at.is_none() {
        return Err(http::StatusCode::NOT_FOUND);
    }
    let granted: Vec<Uuid> = entity::org_kiosk_device_apps::Entity::find()
        .select_only()
        .column(entity::org_kiosk_device_apps::Column::AppId)
        .filter(entity::org_kiosk_device_apps::Column::DeviceId.eq(device.id))
        .into_tuple()
        .all(db)
        .await
        .map_err(|e| {
            error!("device grants lookup failed for device {}: {e}", device.id);
            http::StatusCode::INTERNAL_SERVER_ERROR
        })?;
    let app = resolved.app;
    // The caller-side terms of `shipped_app_access` (membership, grants to
    // people, staff) are a person's and do not apply; a device's are the org
    // and the grant, the same two the model states.
    let existing_allow = app.org_id == device.org_id && granted.contains(&app.id);
    let reach = oxy_authz::KioskDeviceReach {
        device_id: device.id,
        org_id: device.org_id,
        apps: granted,
    };
    let facts = oxy_authz::PrincipalFacts {
        user_id: device.id,
        kiosk_device: Some(reach),
        ..Default::default()
    };
    if !oxy_authz::enforce(
        "custom_apps.device_call",
        &facts,
        oxy_authz::Action::KioskDeviceCall,
        &oxy_authz::Resource::app(app.id, app.org_id),
        existing_allow,
    ) {
        return Err(http::StatusCode::NOT_FOUND);
    }
    Ok(AuthOutcome {
        environments: resolved.environments,
        serving: resolved.serving,
        user_id: device.id,
        user_email: None,
        user_name: device.name.clone(),
        user_picture: None,
        is_staff: false,
        caller: oxy_authz::Caller::without_credential(device.id, "", authz),
        app,
        device: Some(device),
    })
}
