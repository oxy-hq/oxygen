//! The one cached prelude for every app-keyed custom-app surface.
//!
//! Bundle bytes (`serve_pretty`), function invocation (`/fn`), health, debug,
//! logs and availability all start the same way: authenticate, load the
//! user, turn `(org_slug, app_slug)` into rows, decide whether this caller may
//! open this app. The bundle path had every step cached and the others ran
//! two uncached row reads per call; this module is the single resolver both
//! take, so a step cached here is cached for all of them, and a step added
//! here is added once.
//!
//! The chain, in order — the ORDER is a contract, not a convenience:
//!
//! 1. **Authenticate**, before any database read. An anonymous probe must not
//!    learn whether an `(org, app)` pair exists.
//! 2. **User**, from the 60 s cache keyed by who the credential names
//!    (`custom_apps_auth::user_cache_key`). A sandbox agent token bypasses it
//!    in both directions: its minter's row is read now, so a change to the
//!    minter is seen by the next request. An account that is not active
//!    (deleted) is refused `403` here, before any row, as `/api` refuses it.
//! 3. **Rows**, from the `(org_slug, app_slug)` cache; a miss costs the org,
//!    the app and the environment builds, together, and is cached together.
//! 4. **Existence to this caller.** A token with no grant on the app's
//!    workspace, or a sandbox agent token whose grants do not name this app,
//!    is told the app does not exist — the same answer an unknown slug gets.
//! 5. **Access**, from the `(user_id, app_id)` verdict cache: the combined
//!    (member | grant | staff) rule for production, the staff draft rule for
//!    any other environment. A token that narrows its bearer is never cached.
//! 6. **Staff reach**, `platform_reaches(DevelopApps, org)`, which is itself
//!    memoised per address in `oxy_server_authz::globals` for the same 60 s,
//!    so it costs no query on a warm replica and needs no second cache here.
//!
//! Warm steady state is **zero** database round trips for every caller but a
//! sandbox agent token (one, by design).
//!
//! What a refusal carries is what the two callers need to answer it in their
//! own voice: `serve_pretty` redirects an unauthenticated browser to login,
//! answers `no_store_404` and records a 403 against the app for the SLI;
//! `authenticate_and_authorize` maps the same refusals to bare statuses.

use contracts_authz::{
    AuthRefused, Caller, CredentialView, RequestAuthenticator, UserLookup, UserLookupError, UserRow,
};
use entity::prelude::{Apps, Organizations};
use entity::{apps, organizations};
use http::HeaderMap;
use oxy_authz::{Identity, SandboxAgent};
use sea_orm::{ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter};
use tracing::Instrument;
use uuid::Uuid;

use oxy_shared::custom_app_environment::AppEnvironment;

use crate::agent;
use crate::auth::{user_cache_key, user_can_access_app};
use crate::cache::{
    ResolvedApp, cached_app_resolution, cached_user, set_cached_app_resolution, set_cached_user,
};
use crate::env_resolve::{EnvironmentBuilds, load_environment_builds, may_open_environment};
use crate::gate_user::{GateAuth, GateUser};

/// A request resolved to the app it addresses and the caller who may open it.
pub struct AppRequest {
    /// The user, with the credential the request arrived with attached.
    pub user: GateUser,
    pub caller: Caller,
    pub org: organizations::Model,
    pub app: apps::Model,
    /// The builds the app's environments serve, read with the app row.
    pub environments: EnvironmentBuilds,
    /// The builds the page serves and whose they are: `environments` and the
    /// app itself, except for a catalog install (`crate::catalog`).
    pub serving: crate::catalog::ServingBuilds,
    /// The connection the resolver opened — reused by the caller so a request
    /// pays for one pool checkout, not two.
    pub db: DatabaseConnection,
    /// `platform_reaches(DevelopApps, org)`: the same call the access check
    /// makes, so a staff viewer is never "allowed but flagged a customer".
    pub is_staff: bool,
}

/// Why the chain stopped. Each variant is one HTTP answer; what it carries is
/// what the surface needs to record or explain it.
pub enum Refusal {
    /// No usable credential. The authenticator's error, for the operator's
    /// log line ("no cookie" vs "stale JWT" vs "wrong domain").
    Unauthenticated(String),
    /// A credential that names nobody (a dangling token, a user id with no
    /// row).
    UnknownUser,
    /// A credential naming a user whose account is not active (deleted):
    /// `403`, as `/api`'s `auth_middleware` answers the same session. Not
    /// [`Self::Forbidden`], which is a known user refused one app; this one is
    /// refused every app, before any row is read.
    NotActive,
    /// No such org, no such app — or none *to this caller*.
    NotFound,
    /// Known app, known user, no access. The app is carried so the serve
    /// path can record the 403 against it.
    Forbidden(Box<Denied>),
    /// A platform failure mid-chain, logged where it happened.
    Internal(Box<Failure>),
}

/// The app a known user was refused.
pub struct Denied {
    pub app: apps::Model,
    pub user_id: Uuid,
}

/// A failed step. `app` and `user_id` are set when the chain had already
/// resolved them, so the serve path's SLI can attribute the 500.
pub struct Failure {
    pub app: Option<apps::Model>,
    pub user_id: Option<Uuid>,
}

impl Refusal {
    /// The bare status: what `authenticate_and_authorize` answers.
    pub fn status(&self) -> http::StatusCode {
        use http::StatusCode;
        match self {
            Refusal::Unauthenticated(_) | Refusal::UnknownUser => StatusCode::UNAUTHORIZED,
            Refusal::NotFound => StatusCode::NOT_FOUND,
            Refusal::NotActive | Refusal::Forbidden(_) => StatusCode::FORBIDDEN,
            Refusal::Internal(_) => StatusCode::INTERNAL_SERVER_ERROR,
        }
    }

    fn internal(app: Option<&apps::Model>, user_id: Option<Uuid>) -> Self {
        Refusal::Internal(Box::new(Failure {
            app: app.cloned(),
            user_id,
        }))
    }
}

/// Which door a request is resolved for: what decides, beside the
/// environment, whether the platform checker (`app_check`) is asked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Door {
    /// The bundle path: an environment's page, its assets and its reserved
    /// `__oxy/` names. The checker opens staging's and production's.
    Page,
    /// Every other app-keyed surface: the function route, logs, health,
    /// debug, availability, the events door, the custom-domain handoff. The
    /// checker is never asked for production here.
    Surface,
}

/// Resolve `(org_slug, app_slug)` for the caller behind `headers`, for the
/// `environment` the request addresses (production decides access by the
/// customer rule, anything else by the staff rule).
///
/// `sandbox_agent` is the surface's answer to a sandbox agent token: `/fn`
/// admits one, the bundle path and the operator surfaces refuse it.
///
/// `auth` is what the request is authenticated through and its caller
/// ([`AppRequest::caller`]) built with, which the surface supplies
/// (`ServerAuthz` and app-core's `PlatformAuthenticator` in the server).
pub async fn resolve_app_request(
    headers: &HeaderMap,
    (org_slug, app_slug): (&str, &str),
    sandbox_agent: SandboxAgent,
    environment: &AppEnvironment,
    auth: GateAuth,
) -> Result<AppRequest, Refusal> {
    resolve(
        headers,
        (org_slug, app_slug),
        sandbox_agent,
        (environment, Door::Surface),
        auth,
    )
    .await
}

/// [`resolve_app_request`] for the bundle path alone (`serve_pretty`): the
/// one resolver that also admits the platform checker to **production's**
/// page, its assets and the beacon (`Action::AppCheckProduction`), beside what
/// production already asks of a viewer. Everything else that resolves an app
/// takes [`resolve_app_request`], so the checker's production reach on this
/// tree is the page and nothing more.
pub async fn resolve_page_request(
    headers: &HeaderMap,
    (org_slug, app_slug): (&str, &str),
    sandbox_agent: SandboxAgent,
    environment: &AppEnvironment,
    auth: GateAuth,
) -> Result<AppRequest, Refusal> {
    resolve(
        headers,
        (org_slug, app_slug),
        sandbox_agent,
        (environment, Door::Page),
        auth,
    )
    .await
}

async fn resolve(
    headers: &HeaderMap,
    (org_slug, app_slug): (&str, &str),
    sandbox_agent: SandboxAgent,
    (environment, door): (&AppEnvironment, Door),
    auth: GateAuth,
) -> Result<AppRequest, Refusal> {
    let (identity, credential) = authenticate(&*auth.authn, headers, sandbox_agent).await?;
    let user = principal(&*auth.authn, &identity, credential).await?;
    // The request's caller, from what authentication projected: the user
    // with the credential `principal` attached, as `Caller::from_user` built it.
    let caller: Caller = user.caller(auth.authz);

    let db = auth.platform.connect().await.map_err(|e| {
        tracing::error!("DB connection failed serving custom app {org_slug}/{app_slug}: {e}");
        Refusal::internal(None, Some(user.id))
    })?;
    let ResolvedApp {
        org,
        app,
        environments,
        serving,
    } = resolve_rows(&db, org_slug, app_slug).await?;

    // An API token with no grant on the app's workspace answers exactly as an
    // unknown app does, so it cannot probe which apps exist; a sandbox agent
    // token's workspace grant stands for the apps it names, not for every app
    // of the workspace.
    if caller
        .workspace_ceiling(app.org_id, app.project_id)
        .is_none()
        || !agent::admits_app(&caller, &app)
    {
        return Err(Refusal::NotFound);
    }

    if !authorize(&db, &caller, &app, environment, door).await? {
        return Err(Refusal::Forbidden(Box::new(Denied {
            user_id: user.id,
            app,
        })));
    }

    // Literally the same call, capability and scope, as the access check's
    // staff term — the two drifting apart is a staff viewer silently losing
    // draft previews.
    let is_staff = caller
        .authz()
        .platform_reaches(&caller, oxy_authz::Cap::DevelopApps, app.org_id)
        .await;

    Ok(AppRequest {
        user,
        caller,
        org,
        app,
        environments,
        serving,
        db,
        is_staff,
    })
}

/// Step 1: the credential, before any database read.
async fn authenticate(
    authn: &dyn RequestAuthenticator,
    headers: &HeaderMap,
    sandbox_agent: SandboxAgent,
) -> Result<(Identity, Option<CredentialView>), Refusal> {
    authn
        .authenticate(headers, sandbox_agent)
        .instrument(tracing::info_span!(
            target: "custom_apps_serve",
            "custom_app_authenticate"
        ))
        .await
        .map(|found| (found.identity, found.credential))
        .map_err(|AuthRefused(message)| Refusal::Unauthenticated(message))
}

/// Step 2: the user the credential names, through the 60 s cache — except
/// for a sandbox agent token, whose minter is read now (`custom_apps_agent`).
/// The credential is attached AFTER the cache: the cached row is the user,
/// never the credential one request happened to arrive with.
async fn principal(
    authn: &dyn RequestAuthenticator,
    identity: &Identity,
    credential: Option<CredentialView>,
) -> Result<GateUser, Refusal> {
    crate::usage_probe::seen(credential.as_ref().map(|c| c.token_id));
    let user = if agent::is_agent(credential.as_ref()) {
        // Boxed, so the token's branch adds a pointer to this future, which
        // the function route awaits inline.
        admitted(Box::pin(agent::fresh_user(authn, identity)).await)?
    } else {
        cached_or_loaded_user(authn, identity).await?
    };
    Ok(GateUser::new(user, credential))
}

async fn cached_or_loaded_user(
    authn: &dyn RequestAuthenticator,
    identity: &Identity,
) -> Result<UserRow, Refusal> {
    let cache_key = user_cache_key(identity);
    if let Some(user) = cached_user(&cache_key) {
        return Ok(user);
    }
    let user = admitted(
        authn
            .user_by_identity(identity)
            .instrument(tracing::info_span!(
                target: "custom_apps_serve",
                "custom_app_user_lookup"
            ))
            .await,
    )?;
    set_cached_user(cache_key, user.clone());
    Ok(user)
}

/// The row a lookup admits, or the refusal: nobody is `401`, an account that
/// is not active `403` (refused, and logged, by the authenticator), a failed
/// read `500`. Both of step 2's branches answer through this, so the cached
/// path and the sandbox agent token's fresh read cannot disagree.
fn admitted(lookup: Result<UserLookup, UserLookupError>) -> Result<UserRow, Refusal> {
    match lookup {
        Ok(UserLookup::Active(user)) => Ok(user),
        Ok(UserLookup::Nobody) => Err(Refusal::UnknownUser),
        Ok(UserLookup::NotActive { .. }) => Err(Refusal::NotActive),
        Err(e) => {
            tracing::error!("user lookup failed: {e}");
            Err(Refusal::internal(None, None))
        }
    }
}

/// Step 3: the rows, through the `(org_slug, app_slug)` cache. A miss is not
/// cached — a newly created app is reachable at once.
async fn resolve_rows(
    db: &DatabaseConnection,
    org_slug: &str,
    app_slug: &str,
) -> Result<ResolvedApp, Refusal> {
    if let Some(resolved) = cached_app_resolution(org_slug, app_slug) {
        return Ok(resolved);
    }
    let org = Organizations::find()
        .filter(organizations::Column::Slug.eq(org_slug))
        .one(db)
        .instrument(tracing::info_span!(
            target: "custom_apps_serve",
            "custom_app_resolve_org"
        ))
        .await
        .map_err(|e| {
            tracing::error!("Failed to look up org {org_slug}: {e}");
            Refusal::internal(None, None)
        })?
        .ok_or(Refusal::NotFound)?;
    let app = Apps::find()
        .filter(apps::Column::OrgId.eq(org.id))
        .filter(apps::Column::Slug.eq(app_slug))
        .one(db)
        .instrument(tracing::info_span!(
            target: "custom_apps_serve",
            "custom_app_resolve_app"
        ))
        .await
        .map_err(|e| {
            tracing::error!("Failed to look up custom app {org_slug}/{app_slug}: {e}");
            Refusal::internal(None, None)
        })?
        .ok_or(Refusal::NotFound)?;
    let environments = load_environment_builds(db, &app)
        .instrument(tracing::info_span!(
            target: "custom_apps_serve",
            "custom_app_resolve_environments"
        ))
        .await
        .map_err(|e| {
            tracing::error!(
                "Failed to read the environments of custom app {org_slug}/{app_slug}: {e}"
            );
            Refusal::internal(Some(&app), None)
        })?;
    let serving = crate::catalog::serving_builds(db, &app, &environments)
        .instrument(tracing::info_span!(
            target: "custom_apps_serve",
            "custom_app_resolve_serving"
        ))
        .await
        .map_err(|e| {
            tracing::error!(
                "Failed to read the builds custom app {org_slug}/{app_slug} serves: {e}"
            );
            Refusal::internal(Some(&app), None)
        })?;
    let resolved = ResolvedApp {
        org,
        app,
        environments,
        serving,
    };
    set_cached_app_resolution(org_slug, app_slug, resolved.clone());
    Ok(resolved)
}

/// **The one place a sandbox agent token skips the production `AppAccess`
/// door** (decided 2026-12-03, DOMAIN-DESIGN §20.6 option 1).
///
/// `Ring::AppAccess` gives the token no tenant standing, so it refuses the token
/// on every app by design: what the token may open is `Action::AppNonProduction`
/// on its own environment. `/fn` and `/logs` resolve every caller at production
/// and decide the environment a token's call runs in afterwards
/// (`environment_gate`, `may_open_environment`), and the page path refuses the
/// token at production itself (`ServeContext::prepare`). So at this door the
/// token is asked what it can hold here, `AppNonProduction` of its own
/// sandboxes of this app (`may_open_new_sandbox`), not `AppAccess`; production
/// itself stays closed to it downstream. Every other caller takes
/// [`user_can_access_app`], `existing && allows(AppAccess)`.
fn sandbox_agent_skips_app_access(caller: &Caller) -> bool {
    caller.is_sandbox_agent()
}

/// Step 5: may this caller open this environment of the app? Production: the
/// combined access check (org member | grant | staff), cached per
/// `(user_id, app_id)` — see `custom_apps_auth::user_can_access_app`. Any
/// other environment: Oxy staff reaching the org, decided by oxy-authz — an
/// unreleased build is never a customer's to open.
///
/// A sandbox agent token differs on both arms. Any other environment is decided
/// for **that** environment, uncached (`may_open_environment`) — a `dev-*`
/// sandbox it created, or the staging it was granted, and nothing else. At
/// production it skips `Action::AppAccess` ([`sandbox_agent_skips_app_access`])
/// and is asked `Action::AppNonProduction` of its own sandboxes instead.
///
/// **The platform checker** (`app_check`) is asked beside both arms: staging's
/// check wherever staging is resolved (only the bundle path resolves it), and
/// production's check at the bundle path alone ([`Door::Page`]), and only
/// after the ordinary rule said no, so a viewer's request never pays for it.
async fn authorize(
    db: &DatabaseConnection,
    caller: &Caller,
    app: &apps::Model,
    environment: &AppEnvironment,
    door: Door,
) -> Result<bool, Refusal> {
    let access = async {
        if *environment == AppEnvironment::Production {
            if sandbox_agent_skips_app_access(caller) {
                return Ok(crate::non_production::may_open_new_sandbox(caller, app).await);
            }
            // The checker opens production's page, assets and beacon and
            // nothing else; the serve tree's fence keeps it to reads.
            match user_can_access_app(db, caller, app).await {
                Ok(false) if door == Door::Page => {
                    Ok(crate::app_check::may_check(db, caller, app, environment).await)
                }
                decided => decided,
            }
        } else {
            // For every caller but a sandbox agent token this is
            // `may_open_non_production`, unchanged. The platform checker opens
            // staging's page, assets and beacon and nothing else
            // (`app_check`); the serve tree's fence keeps it to reads.
            Ok(may_open_environment(db, caller, app, environment).await
                || crate::app_check::may_check_staging(db, caller, app, environment).await)
        }
    };
    access
        .instrument(tracing::info_span!(
            target: "custom_apps_serve",
            "custom_app_authorize"
        ))
        .await
        .map_err(|e| {
            tracing::error!("Access check failed for custom app {}: {e}", app.id);
            Refusal::internal(Some(app), Some(caller.user_id))
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use contracts_authz::UserStatus;

    /// Step 2's three outcomes, as the two branches (cached, and a sandbox
    /// agent token's fresh read) both answer them: only an active row is
    /// admitted; nobody is `401`; a deleted account is `403`, `/api`'s answer.
    #[test]
    fn only_an_active_row_passes_step_two() {
        let row = UserRow {
            id: Uuid::from_u128(1),
            email: None,
            name: "Crew".into(),
            picture: None,
            status: UserStatus::Active,
        };
        assert!(
            matches!(admitted(Ok(UserLookup::Active(row))), Ok(r) if r.id == Uuid::from_u128(1))
        );
        let status = |lookup| admitted(lookup).err().map(|r: Refusal| r.status());
        assert_eq!(
            status(Ok(UserLookup::Nobody)),
            Some(http::StatusCode::UNAUTHORIZED)
        );
        assert_eq!(
            status(Ok(UserLookup::NotActive {
                user_id: Uuid::from_u128(2),
                status: UserStatus::Deleted,
            })),
            Some(http::StatusCode::FORBIDDEN)
        );
        assert_eq!(
            status(Err(UserLookupError::Unreachable("reset".into()))),
            Some(http::StatusCode::INTERNAL_SERVER_ERROR)
        );
    }
}
