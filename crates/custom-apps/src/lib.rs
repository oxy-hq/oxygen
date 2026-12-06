//! Custom Apps domain logic: the modules of the custom-apps surface that need
//! nothing from `oxy-app` and no web framework (the serve resolver takes the
//! request's `http` headers and answers with an `http` status, nothing more).
//!
//! A domain crate in the sense of `internal-docs/domain-boundaries.md` rule S3:
//! it sits below `oxy-app` and every `api-*` surface, so a surface that needs
//! custom-app behavior imports it from here rather than reaching into `oxy-app`.
//! It holds no routes and no handlers. Built as pure relocations
//! (S6 step 3). `oxy-app`'s `server::api::custom_apps_*` re-exports went in
//! decompose SHM, all but `custom_apps_bundle_cache`.
//!
//! - `auth`: who may open an app, app and org roles, the access verdict cache.
//! - `cache`: the bounded TTL caches of the serve chain and their invalidation.
//! - `env_resolve`: which build an app environment serves.
//! - `non_production`: may this caller open a non-production environment.
//! - `agent_built`: the mark of a build a sandbox agent token published.
//! - `audience`: who can reach an app (the rule `ctx.org.*` and `ctx.notify` share).
//! - `calls`: app-to-app calls: the manifest's `calls` / `callable` keys, the budget and error labels.
//! - App events (the `OxyEvent` envelope, the manifest's `events` catalogue, the
//!   event store) and the OLTP change stream's provenance and relay marks are
//!   `oxy-custom-apps-data`'s since custom-apps split C2.
//! - `function_trigger`: why a one-off function job was queued, and what the queue reads back.
//! - `build_state`: what a build row says about whether it may go live.
//! - `environments`, `publish_authz`: pointer writes and publish authority.
//! - `staging_held`: the row a held staging call is recorded as, and the port
//!   (`HeldLog`) the surfaces record it through.
//! - `staging_pin`: a draft build's semantic pin: read it, validate it at publish,
//!   resolve it for a non-production request, and the promote drift notice.
//! - `resolve`, `authenticate`, `agent`: the one cached chain every app-keyed
//!   request runs (credential, user, app rows, access verdict), the flow handlers
//!   call over it, and the admission rules for a sandbox agent token.
//! - `storage`: the per-app S3 silo behind `ctx.storage` (quota, metering,
//!   retention, the sweeper).
//! - `build_store`, `precompress`, `asset_manifest`: where a published build's
//!   files live, their build-time brotli copies and the manifest the service
//!   worker reads. The byte cache in front of them is `oxy-api-custom-apps`'
//!   (`serve::bundle_cache`) since domain CA11.
//! - `manifest`, `source`, `sync`: `oxy-app.json`, where an app's source lives,
//!   and the channel a request reads it from.
//! - `sandbox_instance`: which instance of a sandbox a log line belongs to. The
//!   serve path's metrics and the availability reading over the observability
//!   store are `oxy-api-custom-apps`' (`usage::{telemetry, availability,
//!   open_builds}`) since domain CA4.
//! - `tracking`, `usage_queue`, `usage_airhouse`: page views and custom events,
//!   the bounded queue they are `try_send`-ed onto and the sink that drains it.
//! - `usage_backfill`: copies a workspace's usage history from Postgres into its
//!   Airhouse, one control-plane row per workspace.
//! - `usage_reads`: the Activity tab's and the weekly report's reads of usage,
//!   from a workspace's Airhouse once its backfill finished and from Postgres
//!   until then.
//! - `gate`: the data-plane gate's decision half (user, workspace row, access
//!   verdict) and the context it resolves; `oxy-app` keeps the request-facing entry.
//! - `call_trace`, `call_trace_store`: every `ctx.*` call of one function
//!   invocation as a timed record (the console's waterfall), and its table.
//! - `custom_domains`: customer-owned hostnames for an app — claim, DNS proof,
//!   removal — and the sign-in handoff that gives a browser a session on one.
//! - `planes`: the one read that resolves an environment's planes (`environment_planes`)
//!   and the snapshot window read (`planes::airhouse::snapshot_window`). The planes and
//!   their modes, the storage silo, the outbox prefix and the secret paths are kernel
//!   vocabulary, `oxy_shared::custom_apps_planes`.
//! - `updates`: how a long-open tab picks up a new build (the platform mode,
//!   an app's `autoUpdate`, the `/fn` build handshake headers).
//! - `automation_run`: an automation run's row state machine (`settle`: begin,
//!   close, the orphan reconcile) and the failure classifier.
//! - `sandbox_reach`: the route allow-list of a sandbox agent token (the
//!   `app_sandbox` table, the public routes' answers, the matcher) and the
//!   serve tree's fence, `serve_tree_refuses`; `oxy-app` keeps the `/api`
//!   middleware that reads the table.
//! - `env_policy`: what a function may do in the environment it runs in, one
//!   decision per host op, and the SQL fences of its isolated homes.
//! - `log_line`, `tail`: a function run's captured log line, and the producing
//!   half of an environment's live tail (events, follower, watched gate,
//!   leases); the serve surface holds the route that streams it.

// The usage sink's chained connector futures (`usage_airhouse`) exceed the
// default type-layout query depth of 128, as the same code did in `oxy-app`.
#![recursion_limit = "256"]

// The modules are grouped into directories that mirror the crates the CA1
// split cuts them into (`core`, `bundles`, `usage`, and `planes`, which is its
// own directory already), and re-exported here so every
// `oxy_custom_apps::<module>` path still resolves. `self::` is load-bearing: a
// bare `core::` here is ambiguous with the `core` crate. `storage` and `outbox`
// are children of `planes`, re-exported here as `oxy_custom_apps::{storage, outbox}`.
pub mod bundles;
pub mod core;
pub mod planes;
pub mod runtime;
pub mod usage;

pub use self::bundles::{
    asset_manifest, build_provenance, build_store, bundle_validation, function_schema, precompress,
    publish_attempts, updates,
};
pub use self::core::{
    agent, agent_built, app_check, app_migrations, app_names, app_templates, auth, authenticate,
    automation_run, build_checks, build_state, cache, calls, catalog, custom_domains,
    decision_uses, declared_migrations, env_resolve, environments, function_runs, function_trigger,
    gate, gate_user, manifest, non_production, nonproduction_destinations, platform_access,
    promotion, publish_authz, publisher, reach, read_only_sql, resolve, sandbox_activity,
    sandbox_instance, sandbox_own, sandbox_reach, sandbox_retention, secret_audit, secret_declared,
    secret_grants, shared_env, source, staging_build, staging_held, staging_pin, sync,
    thread_source, usage_probe, workspace_actions, write_record,
};
pub use self::planes::{outbox, storage};
pub use self::runtime::{env_policy, log_line, tail};
#[cfg(any(test, feature = "test-fixtures"))]
pub use self::usage::usage_fixtures;
pub use self::usage::{
    call_trace, call_trace_store, tracking, usage_airhouse, usage_backfill, usage_queue,
    usage_reads, usage_rows, usage_writes,
};

/// The shared in-source DB harness (`oxy_test_utils::db`), so these tests migrate
/// and lock the shared test database exactly the way `oxy-app`'s own do.
#[cfg(test)]
mod test_support {
    /// [`oxy_test_utils::db::test_db`] with the runtime migrator.
    pub(crate) async fn test_db() -> Option<sea_orm::DatabaseConnection> {
        oxy_test_utils::db::test_db::<agentic_runtime::migration::RuntimeMigrator>().await
    }
}

/// The platform database, as this crate connects to it (domain CA7): the
/// kernel's `PlatformDb` port, which the host implements over its process
/// database (`oxy_platform::ProcessPlatformDb`). A required argument wherever
/// the crate opens a connection of its own, so it names no platform crate.
pub type PlatformDatabase =
    std::sync::Arc<dyn entity::platform_db::PlatformDb<Error = oxy_shared::errors::OxyError>>;
