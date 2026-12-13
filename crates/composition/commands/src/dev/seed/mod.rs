//! `oxy dev seed`: the demo workspace, partners, tenants and platform grants,
//! written straight into a local database. Up from `oxy-app`'s
//! `cli/commands/seed*` in decompose SD (2026-11-24), and compiled, like the
//! rest of `dev`, only with the `dev-tools` feature, so a release binary cannot
//! seed (`internal-docs/oxy-cli-to-oxyc.md`, "Dev tooling (class d)").
//!
//! The custom-app half of the seed (the example apps, their storage figures,
//! the demo fixture) is `oxy-api-custom-apps`', reached through the
//! `ExampleAppsSeam` the composition root builds. What that half needs to know
//! about the seed goes to it as an argument ([`facts`]), so the surface never
//! depends on the seed. `oxy-server`'s `dev::seed::fixture` composes the two
//! for the integration tests.
//!
//! `oxy-server`'s `dev::seed` until domain G-root-a (2026-12-01), which moved
//! it here, out of the composition root. What it took from there, the compile
//! entry point, comes in as [`CompileSeeded`]; `oxy-server`'s `dev::seed`
//! re-exports this module and keeps its old signatures over it.
//!
//! The files keep the names they had in `oxy-app` (`seed.rs`, `seed_partners.rs`,
//! …), so the `super::seed_*` paths between them did not change in the move.

pub mod manifest;
mod retire_workspaces;
mod seed;
mod seed_airhouse;
mod seed_anomalies;
mod seed_compile;
mod seed_llm_keys;
mod seed_org_workspace;
mod seed_partners;
mod seed_platform_grants;
mod seed_threads;

use clap::Parser;
use oxy_shared::errors::OxyError;
use oxy_surface_core::seams::{DemoSeedFacts, ExampleAppsSeam};

pub use seed::{
    SeedOptions, clear_demo, demo_workspace_id, seed_demo, seed_demo_with, seeded_persona_emails,
};
pub use seed_compile::CompileSeeded;

/// Write or re-date the seeded threads and anomalies as of `now`. The clock seam of the database
/// test (`api-custom-apps` integration group): a re-run moves seeded rows only when they are
/// off their target, so a test that runs it twice passes two different times, not two real runs.
pub async fn reseed_threads_and_anomalies_at(
    conn: &sea_orm::DatabaseConnection,
    workspace_id: uuid::Uuid,
    now: chrono::DateTime<chrono::Utc>,
) -> Result<(), OxyError> {
    seed_threads::seed_demo_threads_at(conn, workspace_id, now).await?;
    seed_anomalies::seed_at(conn, workspace_id, now).await
}

/// What the seed knows that its custom-app half asks
/// (`ExampleAppsSeam::{deploy, fixtures}`): the three lookups
/// `oxy-api-custom-apps` called on `oxy_app::surface::seed` until decompose SD.
pub fn facts() -> DemoSeedFacts {
    DemoSeedFacts {
        is_local_db: seed_partners::is_local_db,
        seeded_workspace_id: seed_partners::seeded_workspace_id,
        unscoped_app_operator_email: seed_platform_grants::unscoped_app_operator_email,
    }
}

#[derive(Parser, Debug)]
pub struct SeedArgs {
    /// Override the workspace path (defaults to `./examples`).
    #[clap(long)]
    pub workspace_path: Option<std::path::PathBuf>,
    /// Tear down instead of seeding: drops the demo workspace AND the seeded
    /// partner + tenant rows. Leaves the Local org in place.
    #[clap(long)]
    pub clear: bool,
    /// Seed nothing: print which demo surfaces have rows (`manifest`), and exit
    /// non-zero when one the seed fills is empty. Run it after
    /// `oxy dev seed --fixtures`; a surface marked "not seeded" never fails it.
    #[clap(long, conflicts_with_all = ["clear", "no_compile", "llm_keys", "fixtures", "org_workspace", "retire_extra_workspaces"])]
    pub check: bool,
    /// Skip compiling + promoting the seeded workspaces. Without the compile a
    /// seeded workspace answers `503 needs_recompile` until `oxy dev compile
    /// --promote` runs for it.
    #[clap(long, conflicts_with = "clear")]
    pub no_compile: bool,
    /// Copy the LLM keys each seeded workspace's `config.yml` references from
    /// this shell's environment into its secrets store. Opt-in because the
    /// values are your real credentials: a URL can look local and still reach a
    /// shared database (a port-forward), so the locality check alone is not
    /// consent. `just up` passes it; the database guard still applies.
    #[clap(long, conflicts_with = "clear")]
    pub llm_keys: bool,
    /// Also build the demo fixture app (`local/pulse-demo`): five real builds,
    /// a seven-day release history with the bad release live, seeded traffic
    /// and a few real runs. Local DB only; `just up` passes it.
    #[clap(long, conflicts_with = "clear")]
    pub fixtures: bool,
    /// Only give the existing org with this slug a local workspace (a Ready
    /// `Default` with a minimal `config.yml`, no repository) and print its id
    /// last. For a single-process dev or CI box: the product makes a workspace
    /// only from a GitHub import. Reuses the org's workspace when it has one.
    #[clap(long, conflicts_with_all = ["clear", "no_compile", "llm_keys", "fixtures"])]
    pub org_workspace: Option<String>,
    /// Delete the workspaces an earlier seed made that an org may no longer
    /// have — one per org is a rule of the table (`uq_workspaces_org_id`), and
    /// `oxy start` refuses to migrate a database where any org has two. Removes
    /// only rows this seed made, by their derived ids. Local DB only.
    #[clap(
        long,
        conflicts_with_all = ["clear", "no_compile", "llm_keys", "fixtures", "org_workspace"]
    )]
    pub retire_extra_workspaces: bool,
}

/// `oxy dev seed`. `compile` compiles a seeded workspace (`oxy-server`'s
/// `cli::run_compile`), run unless `--no-compile`.
pub async fn handle_seed_command(
    seed_args: SeedArgs,
    example_apps: Option<ExampleAppsSeam>,
    compile: CompileSeeded,
) -> Result<(), OxyError> {
    if seed_args.check {
        return manifest::run_check().await;
    }
    if seed_args.retire_extra_workspaces {
        return retire_workspaces::retire_extra_workspaces()
            .await
            .map(|_| ());
    }
    if let Some(slug) = seed_args.org_workspace.as_deref() {
        return seed_org_workspace::seed_org_workspace(slug)
            .await
            .map(|_| ());
    }
    if seed_args.clear {
        // Guard BOTH teardowns UP FRONT. clear_demo has no is_local() gate of its
        // own, so without this it would run (unguarded) before clear_partner_tenants
        // rejected a non-local DB — a partial, guard-bypassing teardown. Refuse
        // first; delete nothing on a remote DB.
        seed_partners::refuse_if_not_local()?;
        clear_demo(example_apps).await?;
        seed_partners::clear_partner_tenants().await
    } else {
        // Seeds the demo workspace AND (folded in) the partner + tenant data —
        // one command, no `--partners` flag — then compiles, and stores LLM keys
        // only when asked to (`--llm-keys`).
        let options = SeedOptions {
            compile: !seed_args.no_compile,
            llm_keys: seed_args.llm_keys,
            fixtures: seed_args.fixtures,
            airhouse: true,
        };
        seed_demo_with(seed_args.workspace_path, options, example_apps, compile).await
    }
}
