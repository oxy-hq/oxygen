//! The demo seed's custom-app half, handed to the seed command
//! (`SurfaceSeams::example_apps`; `oxy dev seed` is `oxy-server`'s dev tooling):
//! the example apps, their storage figures, and the teardown. The seed writes
//! the rows they belong to (orgs, workspaces, teams) and calls back here, with
//! what it knows about them (`DemoSeedFacts`): this crate never reaches the
//! seed itself (decompose SD, 2026-11-24). The integration-test fixture that
//! composes the two is `oxy_server::dev::seed::fixture`.

use std::path::Path;
use std::sync::Arc;

use airhouse::LOCAL_ORG_ID;
use async_trait::async_trait;
use chrono::Utc;
use oxy_custom_apps::publisher::Publisher;
use oxy_custom_apps_runtime::function_runs::FunctionRuns;
use oxy_shared::errors::OxyError;
use oxy_shared::theme::StyledText;
use oxy_surface_core::audit::RequestActor;
use oxy_surface_core::seams::{DemoSeedFacts, ExampleAppsSeam};
use sea_orm::DatabaseConnection;
use uuid::Uuid;

use crate::seed_apps::{AppTarget, clear_example_apps, seed_example_apps, seeded_app_workspace_of};
use crate::seed_fixture;
use crate::seed_llm_usage::seed_example_llm_usage;
use crate::seed_storage::{clear_storage_usage, seed_storage_usage};

/// Deploy the example custom app to the demo workspace, and to Acme's (so the
/// admin cockpit and the partner console both have a real app to show).
///
/// **Warns instead of failing.** The rest of the seed is the part a developer
/// can't work without; the example app is a bonus on top. The one failure that's
/// actually likely — `OXY_ROLE` exported in the shell, which makes the build
/// store refuse a filesystem write — would otherwise turn a stray env var into a
/// completely failed seed.
///
/// `facts` is what the seed knows: Acme's seeded workspace, and whether the
/// database is one a seed may touch.
pub async fn deploy_example_apps(
    (conn, moves): (&DatabaseConnection, &dyn SeedMoves),
    workspace_id: Uuid,
    path: &str,
    acme_restricted_team: Option<Uuid>,
    facts: DemoSeedFacts,
) {
    let mut targets = vec![AppTarget::open(
        LOCAL_ORG_ID,
        "local".to_string(),
        workspace_id,
    )];
    // Absent when the partner seed skipped (non-local DB) — deploy to the demo
    // workspace anyway rather than treating that as an error.
    match seeded_app_workspace_of(conn, "acme", facts.seeded_workspace_id).await {
        Ok(Some(acme)) => {
            // A SECOND, restricted app beside the open one — never instead of it.
            // Acme's only app being invisible to most of Acme would read as a broken
            // seed; two apps show the contrast the feature is about, with the open
            // one still on everyone's launcher.
            if let Some(team) = acme_restricted_team {
                targets.push(acme.restricted(team));
            }
            targets.push(acme);
        }
        Ok(None) => {}
        Err(e) => println!("{} could not resolve Acme's workspace: {e}", "⚠️".warning()),
    }

    if let Err(e) = seed_example_apps((conn, moves), path, &targets).await {
        println!(
            "{} example app not deployed: {e}\n  \
             Everything else seeded. Re-run `oxy dev seed` once the cause is fixed.",
            "⚠️".warning()
        );
    }

    // After the apps exist — storage usage hangs off `apps.id` (with an
    // ON DELETE CASCADE foreign key), so seeding it earlier would insert
    // nothing. Warn rather than fail: demo storage numbers are a nicety, and
    // the rest of the seed is what a developer cannot work without.
    if let Err(e) = seed_storage_usage(conn, facts.is_local_db).await {
        println!("{} storage usage not seeded: {e}", "⚠️".warning());
    }

    // Likewise the Model calls panel's counts: they hang off `apps.id` too, and
    // need no model key, only the model's name from the workspace's config.
    if let Err(e) =
        seed_example_llm_usage(conn, facts.is_local_db, Path::new(path), Utc::now()).await
    {
        println!("{} model calls not seeded: {e}", "⚠️".warning());
    }
}

/// Where the seed's publisher comes from (domain CA3): the composition root's
/// door, named by type. The seam's callbacks are plain `fn` pointers, which
/// capture nothing, so the door is a type parameter of [`example_apps`] rather
/// than a value it holds.
pub trait SeedPublisher {
    /// The publisher the demo fixture's publishes, promotes and clear run
    /// their steps through.
    fn publisher() -> Publisher;

    /// The function runtime's run trigger, the one `FunctionRuns` adapter
    /// (`QueuedFunctionRuns`), which the demo fixture's real runs queue
    /// through as the console's Run now does.
    fn function_runs() -> Arc<dyn FunctionRuns>;

    /// The seed's moves through the publish saga ([`SeedMoves`]).
    fn moves() -> Arc<dyn SeedMoves>;
}

/// The seed's moves through the publish saga (custom-apps split C10a): the
/// example app made live, and the demo fixture's releases published and
/// promoted. The saga's functions are another group's (and, after the split,
/// a crate only `oxy-server` may depend on), so the seed asks through this
/// port. `oxy-server` implements it over the publish group's
/// `custom_apps_seed_moves`, whose bodies are the seed's own, moved; one
/// implemented in publish would make the saga name this group.
#[async_trait]
pub trait SeedMoves: Send + Sync {
    /// Make the example app's build `build_pk` live: the event gate, staging's
    /// `publish` event and production's move, in one transaction.
    async fn point_live(
        &self,
        conn: &DatabaseConnection,
        app_id: Uuid,
        build_pk: Uuid,
    ) -> Result<(), OxyError>;

    /// Publish one fixture release to staging as `actor`, with the publish
    /// audit row the HTTP handler writes. A refusal is its sentence.
    async fn publish_release(
        &self,
        db: &DatabaseConnection,
        actor: &RequestActor,
        release: FixtureRelease<'_>,
    ) -> Result<(), String>;

    /// Promote one fixture release to production as `actor`. `release` is
    /// `(build_id, expect_current)`: the build, and what production serves
    /// until then. A refusal is its sentence.
    async fn promote_release(
        &self,
        db: &DatabaseConnection,
        actor: &RequestActor,
        app_id: Uuid,
        release: (&str, Option<Uuid>),
    ) -> Result<(), String>;
}

/// One demo fixture release, as [`SeedMoves::publish_release`] publishes it.
pub struct FixtureRelease<'a> {
    pub org_id: Uuid,
    pub workspace_id: Uuid,
    pub app_slug: &'a str,
    pub build_id: &'a str,
    pub tarball: Vec<u8>,
}

/// The seam `oxy dev seed` and the integration-test fixture pass to the seed,
/// its publisher from `P`.
pub fn example_apps<P: SeedPublisher>() -> ExampleAppsSeam {
    ExampleAppsSeam {
        deploy: |conn, workspace_id, path, team, facts| {
            Box::pin(async move {
                let moves = P::moves();
                deploy_example_apps((conn, moves.as_ref()), workspace_id, path, team, facts).await
            })
        },
        fixtures: |conn, workspace_id, compiled, facts| {
            Box::pin(async move {
                let publisher = P::publisher();
                let runs = P::function_runs();
                let moves = P::moves();
                seed_fixture::seed_demo_fixture(
                    (conn, &publisher, runs.as_ref(), moves.as_ref()),
                    workspace_id,
                    compiled,
                    facts,
                )
                .await
            })
        },
        clear_storage: |conn| Box::pin(clear_storage_usage(conn)),
        clear_apps: |conn| Box::pin(clear_apps((conn, P::publisher()))),
    }
}

/// The example apps, then the demo fixture (whose clear retires its schedules
/// before it deletes the app).
async fn clear_apps((conn, publisher): (&DatabaseConnection, Publisher)) -> Result<u64, OxyError> {
    let examples = clear_example_apps(conn).await?;
    let fixture = seed_fixture::clear_fixture((conn, &publisher))
        .await
        .map_err(|e| OxyError::RuntimeError(format!("clear the demo fixture: {e}")))?;
    Ok(examples + fixture)
}
