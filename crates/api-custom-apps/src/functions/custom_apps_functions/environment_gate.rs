//! **The one place a function run is admitted or refused by its environment.**
//!
//! Every path that runs a function — a route call (`/fn`), a scheduled fire, a
//! queued job — resolves its environment first
//! (`custom_apps_env_resolve::resolve_function_environment`) and then asks
//! [`admit`]. Nothing else in the runtime decides by environment, and no host
//! call re-derives one: an [`Admission`] carries the environment's
//! [`EnvPolicy`], which the runtime hands to `ProjectFunctionHost` at
//! construction, and every host op asks that policy.
//!
//! **Production, and every non-production environment for Oxy staff.**
//! Production is admitted for every caller, with a policy that allows every op
//! — byte-identical to before environments. Staging and a sandbox
//! (`dev-<handle>`, `internal-docs/custom-app-sandboxes.md`) share one rule:
//! admitted only for a **route** call from a viewer who may open
//! non-production (`AppNonProduction`, the rule the staging host uses to serve
//! staging HTML), with that environment's policy, which isolates a write to
//! the environment's own home or holds it (`env_policy`): nothing a
//! non-production function does reaches production, which is invariant 2 held
//! by the host rather than by refusing the run. Such a run reads production
//! data, runs the environment's build, and sees `ctx.channel` as the
//! environment's name.
//!
//! A queued run outside production is not admitted here on its own
//! (`Entrance::Queued` is refused). The runner first applies the rule for
//! what queued it (`queued_admission`, design §4.5: a check, Run now
//! `as=schedule`, a cron fire the environment turned on, a webhook its build
//! declares) and then passes `Entrance::Route { non_production_reach: true }`
//! — who may ask was decided when the run was queued, and the task carries
//! that decision; this gate adds no entrance for it.
//!
//! What an environment's policy *does* lands in `env_policy`, not here. The
//! facts it needs from the database are decided here, once per admitted run:
//! the modes of its planes ([`with_planes`]), then where its `ctx.oltp` lands
//! ([`with_oltp_home`], P4b). The org has at most one OLTP staging branch;
//! staging runs in the app's schema there, and a sandbox in a schema of its
//! own, when its row records one ready (`oxy_custom_apps_runtime::oltp_state`).

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use entity::app_environments;
use oxy_surface_core::custom_app_environment::AppEnvironment;
use sea_orm::{DbErr, EntityTrait};

use crate::custom_apps_env_resolve::{ResolvedEnvironment, may_open_non_production};
use crate::custom_apps_staging_pin::PinNotReady;
use oxy_custom_apps::planes::planes_from_row;
use oxy_custom_apps_runtime::env_policy::{
    EnvBranchHomes, EnvPolicy, OltpHome, SandboxUnready, own_branch_mode,
};
use oxy_shared::custom_apps_planes::ResolvedPlanes;

/// How a run reached the gate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Entrance {
    /// `/fn` with an authenticated viewer; `non_production_reach` is whether
    /// that viewer may open this app's non-production environments.
    Route { non_production_reach: bool },
    /// `/fn` with a **sandbox agent token** (`oxy_sbx_`). `own_sandbox` is
    /// whether the environment is a sandbox that token created, of an app it
    /// is granted (`agent_gate`). The token runs a function there and nowhere
    /// else — not in production, which every other caller is admitted to.
    SandboxAgent { own_sandbox: bool },
    /// `/fn` with a sandbox agent token that names **staging**. `granted` is
    /// whether that token holds this app's staging — its own `app_staging`
    /// grant, and its minter's reach (`agent_gate`). Admitted to staging and
    /// to nothing else; a token minted without staging is refused as it
    /// always was.
    StagingAgent { granted: bool },
    /// A schedule, webhook, Airway step or manual job: no viewer.
    Queued,
}

/// A run the gate let through: where it runs, and what it may do there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Admission {
    pub environment: ResolvedEnvironment,
    pub policy: EnvPolicy,
}

/// Why a run was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RefusedReason {
    /// Staging and sandboxes are Oxy staff's; this viewer is not.
    NotStaff,
    /// A queued run outside production that no trigger's rule admitted.
    QueuedOutsideProduction,
    /// A sandbox agent token, anywhere but a sandbox it created — or, for a
    /// token granted an app's staging, that staging.
    NotOwnSandbox,
    /// The environment follows a semantic branch whose head has no ready
    /// compile: the plane's home is not ready, so the run is refused rather
    /// than read from another model. [`EnvironmentRefused::pin_not_ready`]
    /// names the commit.
    SemanticPinNotReady,
    /// The environment's `planes` could not be read (an unknown plane or
    /// mode), so what it may do is not known. Never answered with the
    /// defaults: a run on modes nobody chose is not the run that was asked
    /// for. [`EnvironmentRefused::detail`] holds the parse error.
    PlanesUnreadable,
}

/// A function run refused because of the environment it would run in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct EnvironmentRefused {
    pub environment: AppEnvironment,
    pub reason: RefusedReason,
    /// Set exactly when `reason` is `SemanticPinNotReady`.
    pub pin_not_ready: Option<PinNotReady>,
    /// What the reason adds to its message: for
    /// [`RefusedReason::PlanesUnreadable`], the parse error. `None` otherwise.
    pub detail: Option<String>,
}

impl EnvironmentRefused {
    pub(crate) fn message(&self) -> String {
        let env = &self.environment;
        match self.reason {
            RefusedReason::SemanticPinNotReady => self
                .pin_not_ready
                .as_ref()
                .map(PinNotReady::fix)
                .unwrap_or_else(|| format!("the {env} environment's semantic branch is not ready")),
            RefusedReason::NotStaff => format!(
                "functions in the {env} environment run for Oxy staff only; call the function \
                 in production"
            ),
            RefusedReason::QueuedOutsideProduction => format!(
                "a queued run in the {env} environment runs only as a check, a schedule or a \
                 webhook its build declares"
            ),
            RefusedReason::NotOwnSandbox => {
                "a sandbox agent token runs functions only in a sandbox it created".to_string()
            }
            RefusedReason::PlanesUnreadable => format!(
                "the {env} environment's planes cannot be read ({}); fix them with `oxyc env \
                 update <app> {env} --plane <key>=<mode>`",
                self.detail.as_deref().unwrap_or("unreadable")
            ),
        }
    }

    /// `403` with the reason — except to a sandbox agent token, which is
    /// answered as an unknown app is: `404 not_found` in the token's one body
    /// (`custom_apps_agent_body`), the same bytes, so it learns nothing of
    /// production, staging or another creator's sandbox. Unreadable planes are
    /// `409`: the caller may open the environment, and its state is the
    /// obstacle.
    pub(crate) fn into_response(self) -> Response {
        if self.reason == RefusedReason::NotOwnSandbox {
            return crate::custom_apps_agent_body::Refusal::not_found().into_response();
        }
        if self.reason == RefusedReason::SemanticPinNotReady {
            return self.not_ready_response();
        }
        let status = match self.reason {
            RefusedReason::PlanesUnreadable => StatusCode::CONFLICT,
            _ => StatusCode::FORBIDDEN,
        };
        (
            status,
            axum::Json(serde_json::json!({
                "error": "EnvironmentRefused",
                "environment": self.environment.name(),
                "message": self.message(),
            })),
        )
            .into_response()
    }
}

/// May a function run in `resolved`, reached through `entrance`? See the
/// module docs for the rule.
pub(crate) fn admit(
    resolved: &ResolvedEnvironment,
    entrance: Entrance,
) -> Result<Admission, EnvironmentRefused> {
    let refused = |reason| EnvironmentRefused {
        environment: resolved.environment.clone(),
        reason,
        pin_not_ready: None,
        detail: None,
    };
    use AppEnvironment::{Dev, Production, Staging};
    match (&resolved.environment, entrance) {
        // Stated first, so the arm that admits production to every caller
        // never sees this entrance. This is the second refusal of a
        // production call by a sandbox agent token (sandbox agent credential
        // design, decision 6): it reads the entrance and the environment and
        // nothing the route allow-list reads.
        (Dev { .. }, Entrance::SandboxAgent { own_sandbox: true }) => Ok(Admission {
            environment: resolved.clone(),
            policy: EnvPolicy::for_environment(resolved.environment.clone()),
        }),
        // The staging a token was granted, under staging's own policy: every
        // write isolated or held, exactly as for a staff route call there.
        (Staging, Entrance::StagingAgent { granted: true }) => Ok(Admission {
            environment: resolved.clone(),
            policy: EnvPolicy::for_environment(resolved.environment.clone()),
        }),
        (_, Entrance::SandboxAgent { .. } | Entrance::StagingAgent { .. }) => {
            Err(refused(RefusedReason::NotOwnSandbox))
        }
        (Production, _)
        | (
            Staging | Dev { .. },
            Entrance::Route {
                non_production_reach: true,
            },
        ) => Ok(Admission {
            environment: resolved.clone(),
            policy: EnvPolicy::for_environment(resolved.environment.clone()),
        }),
        (Staging | Dev { .. }, Entrance::Route { .. }) => Err(refused(RefusedReason::NotStaff)),
        (Staging | Dev { .. }, Entrance::Queued) => {
            Err(refused(RefusedReason::QueuedOutsideProduction))
        }
    }
}

/// Why [`with_planes`] did not admit a run: a lookup failed, or the
/// environment's planes cannot be read.
#[derive(Debug)]
pub(crate) enum GateError {
    /// A database failure: the caller refuses the run rather than start it on
    /// a policy it could not finish, as for every other lookup outside
    /// production.
    Db(DbErr),
    /// The row's `planes` do not parse; see [`RefusedReason::PlanesUnreadable`].
    Refused(EnvironmentRefused),
}

impl From<DbErr> for GateError {
    fn from(error: DbErr) -> Self {
        Self::Db(error)
    }
}

impl From<EnvironmentRefused> for GateError {
    fn from(refused: EnvironmentRefused) -> Self {
        Self::Refused(refused)
    }
}

/// `admission`, with the modes of its planes read from the environment's
/// `app_environments` row — once, here, for the whole invocation, and before
/// [`with_oltp_home`]. Production has no planes and pays no lookup. Outside
/// it, one primary-key read ([`planes_for`]); a row whose `planes` cannot be
/// read **refuses** the run ([`RefusedReason::PlanesUnreadable`]) and never
/// falls back to the defaults.
pub(crate) async fn with_planes(
    db: &sea_orm::DatabaseConnection,
    mut admission: Admission,
    app: &entity::apps::Model,
) -> Result<Admission, GateError> {
    if admission.policy.is_production() {
        return Ok(admission);
    }
    let environment = admission.policy.environment();
    let row = app_environments::Entity::find_by_id((app.id, environment.name()))
        .one(db)
        .await?;
    if let Some(planes) = planes_for(row.as_ref(), environment)? {
        admission.policy = admission.policy.with_planes(planes);
    }
    Ok(admission)
}

/// The planes `environment` runs with, from its `row`
/// (`oxy_custom_apps::planes::planes_from_row`, the one rule `oxy-app`'s
/// readers share): the row's choices over the defaults for its kind, none for
/// production. A row whose `planes` do not parse is refused with the parse
/// error as its detail.
fn planes_for(
    row: Option<&app_environments::Model>,
    environment: &AppEnvironment,
) -> Result<Option<ResolvedPlanes>, EnvironmentRefused> {
    planes_from_row(row, environment).map_err(|detail| EnvironmentRefused {
        environment: environment.clone(),
        reason: RefusedReason::PlanesUnreadable,
        pin_not_ready: None,
        detail: Some(detail),
    })
}

/// `admission`, with where its `ctx.oltp` lands decided — once, here, for the
/// whole invocation (env design §4.2; `env_policy::OltpHome`). Production
/// always writes its own database and pays no lookup. Outside production, one
/// lookup of the org's staging branch ([`oltp_home_for`]); a sandbox in an
/// org that has one also reads its own row ([`sandbox_oltp_home`]). A sandbox
/// whose planes ask for an OLTP branch of its own (`env_policy::own_branch_mode`)
/// skips the staging lookup and asks `homes` (`EnvBranchHomes`, the environment
/// branches' reading, which `oxy-server` wires).
pub(crate) async fn with_oltp_home(
    (db, homes): (&sea_orm::DatabaseConnection, &dyn EnvBranchHomes),
    mut admission: Admission,
    app: &entity::apps::Model,
) -> Result<Admission, sea_orm::DbErr> {
    if admission.policy.is_production() {
        return Ok(admission);
    }
    if let Some(mode) = own_branch_mode(&admission.policy) {
        let home = homes
            .home_for(db, app, admission.policy.environment(), mode)
            .await?;
        admission.policy = admission.policy.with_oltp_home(home);
        return Ok(admission);
    }
    let (_, branch) =
        oxy_oltp::branches::find(db, app.org_id, oxy_oltp::OltpBranch::Staging).await?;
    let home = match (oltp_home_for(branch.as_ref()), branch.as_ref()) {
        (OltpHome::StagingBranch(_), Some(row)) if is_sandbox(&admission) => {
            let cut = oxy_oltp::branches::cut_of(row);
            sandbox_oltp_home(db, app, admission.policy.environment(), &cut).await?
        }
        (home, _) => home,
    };
    admission.policy = admission.policy.with_oltp_home(home);
    Ok(admission)
}

fn is_sandbox(admission: &Admission) -> bool {
    matches!(admission.policy.environment(), AppEnvironment::Dev { .. })
}

/// A sandbox's OLTP home in an org whose staging branch is cut as `cut`: its
/// own schema there when its row records one ready on that cut, and a refusal
/// that says why otherwise — never the schema staging uses.
async fn sandbox_oltp_home(
    db: &sea_orm::DatabaseConnection,
    app: &entity::apps::Model,
    environment: &AppEnvironment,
    cut: &oxy_shared::oltp_writer::BranchCut,
) -> Result<OltpHome, sea_orm::DbErr> {
    use oxy_custom_apps_runtime::oltp_state;
    let Some(schema) = sandbox_schema_of(&app.slug, environment) else {
        return Ok(OltpHome::SandboxUnready(SandboxUnready::NoSchemaName));
    };
    let state = oltp_state::read(db, app.id, environment).await?;
    Ok(oltp_state::home_for(state.as_ref(), &schema, cut))
}

/// The schema `environment` of the app `slug` has on the org's staging
/// branch, when the two name one: derived, as `ctx.oltp`'s writer is, from
/// the slug — never from a manifest or a request.
pub(crate) fn sandbox_schema_of(
    slug: &str,
    environment: &AppEnvironment,
) -> Option<oxy_shared::oltp_writer::SandboxSchema> {
    let label = match environment {
        AppEnvironment::Dev { .. } => environment.schema_label()?,
        _ => return None,
    };
    let writer = oxy_oltp::schema::app_writer_name(slug)
        .and_then(|name| oxy_oltp::WriterRef::app(name).ok())?;
    oxy_shared::oltp_writer::SandboxSchema::for_writer(&writer, &label).ok()
}

/// The home a staging run's `ctx.oltp` gets from the org's branch row: the
/// branch only when it is `active`. None, or one mid-reset or half-made,
/// keeps production's database read-only (Phase 3's hold) for this whole
/// invocation.
fn oltp_home_for(branch: Option<&oxy_oltp::entity::branches::Model>) -> OltpHome {
    match branch {
        Some(row) if row.status == oxy_oltp::entity::branches::BranchStatus::Active => {
            OltpHome::StagingBranch(row.provider_branch_id.clone())
        }
        _ => OltpHome::Production,
    }
}

/// The [`Entrance`] of a route call. Only a call outside production pays for
/// the reach decision (`may_open_non_production`, cached 60 s). A sandbox
/// agent token takes an entrance of its own (`agent_gate`).
pub(crate) async fn route_entrance(
    db: &sea_orm::DatabaseConnection,
    resolved: &ResolvedEnvironment,
    caller: &oxy_authz::Caller,
    app: &entity::apps::Model,
) -> Entrance {
    if caller.is_sandbox_agent() {
        // Boxed: this is awaited inside the function route's future, whose
        // size every caller pays for; the token's branch adds a pointer to it.
        return Box::pin(super::agent_gate::entrance(db, resolved, caller, app)).await;
    }
    let non_production_reach =
        !resolved.is_production() && may_open_non_production(caller, app).await;
    Entrance::Route {
        non_production_reach,
    }
}

#[cfg(test)]
#[path = "environment_gate_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "environment_gate_staging_tests.rs"]
mod staging_tests;

#[cfg(test)]
#[path = "environment_gate_planes_tests.rs"]
mod planes_tests;
