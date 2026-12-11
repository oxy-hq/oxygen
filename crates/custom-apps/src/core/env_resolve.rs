//! Which build an app environment serves, and who may open one that is not
//! production — the read side of `app_environments`
//! (`internal-docs/2026-09-10-custom-app-environments-design.md` §3, Phase 1b).
//!
//! `app_environments.build_id` is the only store of the build an environment
//! serves (the `apps` build-id columns are gone), so every
//! reader asks one question — [`resolve_environment`] — and the answer is the
//! environment's row.
//!
//! **A missing row serves nothing.** `custom_apps_environments::record_move` is
//! the only writer of a pointer and creates the row of a fixed environment on
//! its first move, so an app with no `production` row has never been promoted
//! and one with no `staging` row has never been published to.
//!
//! **Production costs one read, like staging, unless the caller holds the
//! cache.** [`resolve_environment`] and [`resolve_function_environment`] read
//! the app's `production` and `staging` rows together in one query
//! (`custom_apps_environments::fixed_pointers`), a primary-key prefix lookup on
//! `app_environments`. The serve path and the `/fn` route do not pay it per
//! request: the app resolution cache carries the [`EnvironmentBuilds`]
//! (`custom_apps_cache::ResolvedApp`), and [`resolve_function_environment_cached`]
//! answers production from them. Webhooks and the scheduled runner have no
//! cache and pay the read.
//!
//! **The functions fallback is today's, kept on purpose.** Every function
//! reader resolved `published_build_id.or(draft_build_id)`: an app that has
//! never been promoted runs its draft build's functions on the production path
//! (a staff draft preview of a new app depends on it).
//! [`EnvironmentBuilds::production_runs`] keeps exactly that for production;
//! removing it is a production behaviour change that belongs to the promote
//! path (Phase 3), not to this switch.
//!
//! **With one exception: never a build a sandbox agent token published.** A
//! token granted an app's staging publishes drafts nobody approved, and an app
//! unpublished afterwards would run one as production's functions. So the
//! fallback is taken only for a build with no `published_token_id`
//! (`custom_apps_agent_built::production_fallback`); otherwise production
//! serves nothing, as an app with neither build does. That is the one read
//! the production path makes, and only an app with no production build of its
//! own pays it — cached per build for a minute.
//!
//! **"Does production run this build" has one answer:**
//! [`EnvironmentBuilds::production_runs`], fallback and exception included.
//! The function runtime acts on it ([`resolve_function_environment`]) and the
//! reader that sorts a build into production's or not reads it
//! ([`non_production_environment_serving`]). There is no unguarded variant to
//! reach for: a second rule here once called an agent's draft production's
//! build on an unpublished app, while the runtime ran nothing there.
//!
//! **A sandbox resolves from its own row, uncached, with no fallback.** A
//! `dev-<handle>` environment (`internal-docs/custom-app-sandboxes.md`) is one
//! `app_environments` row of `kind = 'dev'`. [`resolve_environment`] and
//! [`resolve_function_environment`] read it directly ([`sandbox_row`]) rather
//! than through [`EnvironmentBuilds`], which stays the two fixed environments:
//! a sandbox with no build, no row, or a row being torn down serves nothing —
//! never staging's or production's build.
//!
//! **The semantic pin rides the build, unchanged.** A staging build may pin a
//! compiled semantic revision (`app_builds.semantic_revision_id`, the staging
//! semantic-model work in `internal-docs/customer-apps-staging.md`). Nothing here
//! copies or re-derives it: whatever resolves the staging environment gets
//! `staging`'s `build_id`, and the pin is read from that build
//! (`custom_apps_staging_pin::pinned_revision_for`) exactly as the draft preview
//! reads it — the build staging's row names.

use entity::{app_environments, apps};
use oxy_shared::custom_app_environment::{AppEnvironment, AppEnvironmentKind};
use sea_orm::{ColumnTrait, ConnectionTrait, DbErr, EntityTrait, QueryFilter, QueryOrder};
use uuid::Uuid;

use crate::environments::{self as custom_apps_environments, FixedPointers};

/// One app environment and the build it serves right now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedEnvironment {
    pub environment: AppEnvironment,
    /// `None`: the environment serves nothing (no row, or a row with no build).
    pub build_id: Option<Uuid>,
}

impl ResolvedEnvironment {
    pub fn is_production(&self) -> bool {
        self.environment == AppEnvironment::Production
    }
}

/// The builds an app's **fixed** environments serve, read once per app and
/// cached with the app's resolution. A sandbox is not in here: it resolves by
/// its own uncached row read ([`sandbox_row`]), so [`Self::resolve`] answers
/// nothing for one — ask [`resolve_environment`] instead.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EnvironmentBuilds {
    pub production: Option<Uuid>,
    pub staging: Option<Uuid>,
}

impl EnvironmentBuilds {
    /// The build most readers call "active": production's, else staging's.
    pub fn active(&self) -> Option<Uuid> {
        self.production.or(self.staging)
    }

    /// The build `environment` itself serves.
    pub fn resolve(&self, environment: &AppEnvironment) -> ResolvedEnvironment {
        let build_id = match environment {
            AppEnvironment::Production => self.production,
            AppEnvironment::Staging => self.staging,
            AppEnvironment::Dev { .. } => None,
        };
        ResolvedEnvironment {
            environment: environment.clone(),
            build_id,
        }
    }

    /// The build production's **functions** run: its own — or, for an app
    /// with none, staging's (the fallback in the module docs), unless a
    /// sandbox agent token published that build, and then nothing. The one
    /// answer to "does production run this build" (module docs).
    ///
    /// Asks the database only for an app with no production build and a
    /// staging one, and then one cached column
    /// (`custom_apps_agent_built::production_fallback`). `Err` when that read
    /// fails: the caller runs nothing rather than a build nobody approved.
    pub async fn production_runs<C: ConnectionTrait>(&self, db: &C) -> Result<Option<Uuid>, DbErr> {
        match self.production {
            Some(build) => Ok(Some(build)),
            None => crate::agent_built::production_fallback(db, self.staging).await,
        }
    }

    /// [`Self::resolve`], except that production's answer is
    /// [`Self::production_runs`] — what the function readers have always
    /// done, less a build nobody approved. Staging never falls back.
    pub async fn resolve_for_functions<C: ConnectionTrait>(
        &self,
        db: &C,
        environment: &AppEnvironment,
    ) -> Result<ResolvedEnvironment, DbErr> {
        let mut resolved = self.resolve(environment);
        if resolved.is_production() {
            resolved.build_id = self.production_runs(db).await?;
        }
        Ok(resolved)
    }

    /// Whether staging serves `build` while production does not run it —
    /// `production` being [`Self::production_runs`]' answer, the one the
    /// function runtime acts on. So the build a never-promoted app runs on
    /// the production path is production's, and a draft production will not
    /// fall back to is staging's alone. `false` for a retained build nothing
    /// points at any more.
    ///
    /// A sandbox is not in here (see the type docs), so this is staging's
    /// half: [`non_production_environment_serving`] is the whole rule,
    /// sandboxes included, and what a reader should ask.
    fn only_staging_serves(&self, production: Option<Uuid>, build: Uuid) -> bool {
        production != Some(build) && self.staging == Some(build)
    }
}

/// Read `app`'s `production` and `staging` rows.
pub async fn load_environment_builds<C: ConnectionTrait>(
    db: &C,
    app: &apps::Model,
) -> Result<EnvironmentBuilds, DbErr> {
    Ok(custom_apps_environments::fixed_pointers(db, app.id)
        .await?
        .into())
}

/// [`load_environment_builds`] for many apps in **one** query — for list
/// endpoints, which must not pay a query per row. Every id asked for is in
/// the map.
pub async fn load_environment_builds_batch<C: ConnectionTrait>(
    db: &C,
    apps: &[apps::Model],
) -> Result<std::collections::HashMap<Uuid, EnvironmentBuilds>, DbErr> {
    let app_ids: Vec<Uuid> = apps.iter().map(|app| app.id).collect();
    Ok(custom_apps_environments::fixed_pointers_batch(db, &app_ids)
        .await?
        .into_iter()
        .map(|(id, pointers)| (id, pointers.into()))
        .collect())
}

/// [`LiveBuilds`](oxy_custom_apps_contracts::live_builds::LiveBuilds) over the
/// pointer rows: the build production runs for each app, by
/// [`EnvironmentBuilds::production_runs`], for another domain that reads what
/// an app's live build declares (notifications' catalogue, identity's
/// platform-access approvals). One read of every app's environments, then the
/// fallback marks of every app with no production build, primed in one read
/// (`crate::agent_built::prime_marks`), so `production_runs` answers each from
/// the cache.
pub struct PointerLiveBuilds;

#[async_trait::async_trait]
impl oxy_custom_apps_contracts::live_builds::LiveBuilds<sea_orm::DatabaseConnection>
    for PointerLiveBuilds
{
    type Error = DbErr;

    async fn live_builds(
        &self,
        db: &sea_orm::DatabaseConnection,
        app_ids: &[Uuid],
    ) -> Result<std::collections::HashMap<Uuid, Option<Uuid>>, DbErr> {
        let environments: std::collections::HashMap<Uuid, EnvironmentBuilds> =
            custom_apps_environments::fixed_pointers_batch(db, app_ids)
                .await?
                .into_iter()
                .map(|(id, pointers)| (id, pointers.into()))
                .collect();
        let none = EnvironmentBuilds::default();
        let fallbacks = app_ids
            .iter()
            .map(|id| environments.get(id).unwrap_or(&none))
            .filter(|builds| builds.production.is_none())
            .filter_map(|builds| builds.staging);
        crate::agent_built::prime_marks(db, fallbacks).await?;
        let mut live = std::collections::HashMap::with_capacity(app_ids.len());
        for id in app_ids {
            let builds = environments.get(id).unwrap_or(&none);
            live.insert(*id, builds.production_runs(db).await?);
        }
        Ok(live)
    }
}

impl From<FixedPointers> for EnvironmentBuilds {
    fn from(pointers: FixedPointers) -> Self {
        Self {
            production: pointers.production,
            staging: pointers.staging,
        }
    }
}

/// The build `environment` of `app` serves. Every reader outside the function
/// runtime asks this.
pub async fn resolve_environment<C: ConnectionTrait>(
    db: &C,
    app: &apps::Model,
    environment: &AppEnvironment,
) -> Result<ResolvedEnvironment, DbErr> {
    if matches!(environment, AppEnvironment::Dev { .. }) {
        return resolve_sandbox(db, app.id, environment).await;
    }
    Ok(load_environment_builds(db, app).await?.resolve(environment))
}

/// [`resolve_function_environment`] for a caller that already holds the app's
/// builds from the serve path's resolution cache (`/fn`, through
/// `AuthOutcome::environments`): production is answered from them without a
/// query, as the `apps` row in hand once answered it. Staging and a sandbox are
/// read from their rows as ever, so a publish to either is seen at once.
///
/// `cached` is what the row serves (`crate::catalog::ServingBuilds`). For a
/// catalog install that is its catalog app's builds, and a route call runs the
/// catalog app's production build, never a fallback and never staging's or a
/// sandbox's: what an install's functions may do is decided per function
/// (`custom_apps_functions::pipeline::install_gate`).
pub async fn resolve_function_environment_cached<C: ConnectionTrait>(
    db: &C,
    app: &apps::Model,
    cached: &crate::catalog::ServingBuilds,
    environment: &AppEnvironment,
) -> Result<ResolvedEnvironment, DbErr> {
    if crate::source::is_catalog_install(app) {
        return Ok(install_route_environment(cached, environment));
    }
    if *environment == AppEnvironment::Production {
        return cached
            .environments
            .resolve_for_functions(db, environment)
            .await;
    }
    resolve_function_environment(db, app, environment).await
}

/// [`resolve_environment`] for the function readers: `/fn`, the scheduled
/// runner, a queued job, and the manifest-derived function policy.
pub async fn resolve_function_environment<C: ConnectionTrait>(
    db: &C,
    app: &apps::Model,
    environment: &AppEnvironment,
) -> Result<ResolvedEnvironment, DbErr> {
    if crate::source::is_catalog_install(app) {
        return Ok(runs_nothing(environment));
    }
    if matches!(environment, AppEnvironment::Dev { .. }) {
        // No fallback: a sandbox with no build runs nothing, never staging's
        // or production's functions.
        return resolve_sandbox(db, app.id, environment).await;
    }
    // The fallback, and only the fallback, asks whose build it is: production
    // with a build of its own never reaches that read (`production_runs`).
    load_environment_builds(db, app)
        .await?
        .resolve_for_functions(db, environment)
        .await
}

/// What a route call to a catalog install runs: the catalog app's production
/// build in production, nothing anywhere else.
fn install_route_environment(
    serving: &crate::catalog::ServingBuilds,
    environment: &AppEnvironment,
) -> ResolvedEnvironment {
    if *environment != AppEnvironment::Production {
        return runs_nothing(environment);
    }
    serving.environments.resolve(environment)
}

/// What a catalog install's functions run off the route (a schedule, a
/// webhook, an event, a queued job): nothing, in every environment
/// (`crate::catalog`). Its own pointers are empty anyway, since nobody
/// publishes to an install, but the function readers say so by the row's
/// type rather than by the absence of a pointer, so a pointer written by hand
/// still runs nothing.
fn runs_nothing(environment: &AppEnvironment) -> ResolvedEnvironment {
    ResolvedEnvironment {
        environment: environment.clone(),
        build_id: None,
    }
}

/// The row of the sandbox `environment` of `app_id`: `None` when there is no
/// such sandbox, when it is being torn down (`deleting_at` set — it serves
/// nothing from that moment), and for an environment that is not a sandbox.
///
/// One primary-key read, **uncached** on purpose
/// (`internal-docs/custom-app-sandboxes.md`): a publish to a sandbox and a
/// delete of one take effect at once on every replica, where the fixed
/// environments' builds ride the 60 s app-resolution cache. Only a request
/// that names a sandbox pays it; production and staging never reach here.
pub async fn sandbox_row<C: ConnectionTrait>(
    db: &C,
    app_id: Uuid,
    environment: &AppEnvironment,
) -> Result<Option<app_environments::Model>, DbErr> {
    if !matches!(environment, AppEnvironment::Dev { .. }) {
        return Ok(None);
    }
    serving_sandboxes(app_id)
        .filter(app_environments::Column::Name.eq(environment.name()))
        .one(db)
        .await
}

/// `app_id`'s sandboxes that can serve: rows of `kind = 'dev'` not being torn
/// down. The one statement of it — [`sandbox_row`] narrows it to a name (the
/// primary key), [`non_production_environment_serving`] to builds.
fn serving_sandboxes(app_id: Uuid) -> sea_orm::Select<app_environments::Entity> {
    app_environments::Entity::find()
        .filter(app_environments::Column::AppId.eq(app_id))
        .filter(app_environments::Column::Kind.eq(AppEnvironmentKind::Dev.as_str()))
        .filter(app_environments::Column::DeletingAt.is_null())
}

/// The non-production environment that serves one of `builds` while
/// production does not run it — for a reader deciding whether naming a build
/// names a non-production environment. "Production runs it" is
/// [`EnvironmentBuilds::production_runs`], the function runtime's own answer,
/// so a draft a sandbox agent token published on an app unpublished since is
/// staging's here exactly as it is there. Staging's half is
/// `EnvironmentBuilds::only_staging_serves`; a sandbox's is its own row, the
/// one [`sandbox_row`] resolves it from, read for every sandbox of the app in
/// **one** query. `None` when production runs every named build, or when no
/// environment serves one (a retained build nothing points at any more, a
/// torn-down sandbox's included).
///
/// Not on a hot path: the invocation listings ask it, once for a request
/// that names a build.
pub async fn non_production_environment_serving<C: ConnectionTrait>(
    db: &C,
    app: &apps::Model,
    builds: &[Uuid],
) -> Result<Option<AppEnvironment>, DbErr> {
    if builds.is_empty() {
        return Ok(None);
    }
    let fixed = load_environment_builds(db, app).await?;
    let production = fixed.production_runs(db).await?;
    let staging = |build: &Uuid| fixed.only_staging_serves(production, *build);
    if builds.iter().any(staging) {
        return Ok(Some(AppEnvironment::Staging));
    }
    let outside = builds.iter().copied().filter(|b| Some(*b) != production);
    let sandbox = serving_sandboxes(app.id)
        .filter(app_environments::Column::BuildId.is_in(outside))
        .order_by_asc(app_environments::Column::Name)
        .one(db)
        .await?;
    Ok(sandbox.and_then(|row| AppEnvironment::parse(&row.name)))
}

/// A sandbox's own build, or nothing — never another environment's.
async fn resolve_sandbox<C: ConnectionTrait>(
    db: &C,
    app_id: Uuid,
    environment: &AppEnvironment,
) -> Result<ResolvedEnvironment, DbErr> {
    let row = sandbox_row(db, app_id, environment).await?;
    Ok(ResolvedEnvironment {
        environment: environment.clone(),
        build_id: row.and_then(|row| row.build_id),
    })
}

pub use crate::non_production::environment_facet;
pub use crate::non_production::{
    may_open_environment, may_open_new_sandbox, may_open_non_production,
};

#[cfg(test)]
#[path = "env_resolve_tests.rs"]
mod tests;
