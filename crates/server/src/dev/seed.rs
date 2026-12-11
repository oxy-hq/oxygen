//! `oxy dev seed`: the demo workspace, partners, tenants and platform grants,
//! written straight into a local database. The seed itself is
//! `oxy-commands`' `dev::seed` since domain G-root-a (2026-12-01), out of the
//! composition root; this module keeps the paths and signatures the
//! integration tests and `dev` call (`oxy_server::dev::seed::*`) and hands the
//! seed what only this crate has: the compile entry point
//! ([`compile_seeded_workspace`], over `crate::cli::run_compile`) and the
//! example apps (`oxy-api-custom-apps`, in [`fixture`]).
//!
//! Compiled, like the rest of `dev`, only with the `dev-tools` feature, so a
//! release binary cannot seed (`internal-docs/oxy-cli-to-oxyc.md`, "Dev tooling
//! (class d)").

use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;

use oxy_shared::errors::OxyError;
use oxy_surface_core::seams::ExampleAppsSeam;
use uuid::Uuid;

pub use oxy_commands::dev::seed::{
    CompileSeeded, SeedArgs, SeedOptions, clear_demo, facts, seeded_persona_emails,
};

/// Compile + promote one seeded workspace: `oxy compile --workspace-path
/// <path> --workspace-id <id> --promote --skip-migrations`, in-process, through
/// the same entry point as the command (`crate::cli::run_compile`), so the
/// revision write, the config gate and the OLTP apply-then-promote settle have
/// one code path. The seed's [`CompileSeeded`].
pub fn compile_seeded_workspace(
    workspace_path: PathBuf,
    workspace_id: Uuid,
) -> Pin<Box<dyn Future<Output = Result<(), OxyError>> + Send>> {
    let args = crate::cli::CompileArgs {
        workspace_path: Some(workspace_path),
        workspace_id: Some(workspace_id),
        git_sha: None,
        branch: None,
        // The seed just wrote rows through this connection, so the schema is there.
        skip_migrations: true,
        json: false,
        promote: true,
        // Only selects a migration set, and migrations are skipped.
        enterprise: false,
    };
    Box::pin(crate::cli::run_compile(args))
}

/// Seed rows only — the fixture integration tests drive. See [`seed_demo_with`].
pub async fn seed_demo(workspace_path: Option<PathBuf>) -> Result<(), OxyError> {
    oxy_commands::dev::seed::seed_demo(workspace_path, compile_seeded_workspace).await
}

/// Run the full demo seed (`oxy_commands::dev::seed::seed_demo_with`), its
/// compiles through [`compile_seeded_workspace`].
pub async fn seed_demo_with(
    workspace_path: Option<PathBuf>,
    options: SeedOptions,
    example_apps: Option<ExampleAppsSeam>,
) -> Result<(), OxyError> {
    oxy_commands::dev::seed::seed_demo_with(
        workspace_path,
        options,
        example_apps,
        compile_seeded_workspace,
    )
    .await
}

/// `oxy dev seed`, its compiles through [`compile_seeded_workspace`].
pub(crate) async fn handle_seed_command(
    seed_args: SeedArgs,
    example_apps: Option<ExampleAppsSeam>,
) -> Result<(), OxyError> {
    oxy_commands::dev::seed::handle_seed_command(seed_args, example_apps, compile_seeded_workspace)
        .await
}

/// The fixture the integration tests are built on, in `oxy-api-custom-apps`,
/// `oxy-api-workspace-config` and here: the demo seed with the example apps
/// (`oxy_custom_apps_seed::example_apps`). They were that crate's own
/// `seed::{seed_demo, clear_demo}` until decompose SD, when the seed they wrap
/// moved above it. It stays in this crate when the seed moves on down
/// (G-root-a): the example apps are `oxy-custom-apps-seed`'s (an adapter, as
/// `oxy-commands` is), which the seed's crate may not name.
pub mod fixture {
    use oxy_shared::errors::OxyError;

    pub use super::facts;

    /// Drop the demo workspace row and every seeded example app (`oxy dev seed --clear`).
    pub async fn clear_demo() -> Result<(), OxyError> {
        super::clear_demo(Some(oxy_custom_apps_seed::example_apps::<
            crate::custom_apps_seams::SeamPublisher,
        >()))
        .await
    }

    /// The demo seed's rows and the example apps, no compile, no LLM keys and
    /// no Airhouse tenants. [`super::seed_demo`] seeds the rows alone.
    pub async fn seed_demo(workspace_path: Option<std::path::PathBuf>) -> Result<(), OxyError> {
        super::seed_demo_with(
            workspace_path,
            super::SeedOptions {
                compile: false,
                llm_keys: false,
                fixtures: false,
                airhouse: false,
            },
            Some(oxy_custom_apps_seed::example_apps::<
                crate::custom_apps_seams::SeamPublisher,
            >()),
        )
        .await
    }
}

#[cfg(test)]
mod tests {
    /// The dev sign-in's persona table (`oxy-api-identity`) names the emails
    /// this seed creates. The table is compiled in; the seed is generated from
    /// name pools and partner operator counts. Derive the same answers from the
    /// seed itself. `oxy-api-identity`'s until decompose SD, when the seed it
    /// reads came up here: a surface's `src` may not take `oxy-server`. Here,
    /// beside the seed's re-export, since G-root-a moved the seed down into
    /// `oxy-commands`, which may not name a surface either.
    #[test]
    fn seeded_personas_match_the_seed() {
        for (name, email) in super::seeded_persona_emails() {
            let persona = oxy_api_identity::sign_in::dev_login_persona_email(name)
                .unwrap_or_else(|| panic!("seed names unknown persona {name}"));
            assert_eq!(persona, Some(email.as_str()), "{name}");
        }
    }
}
