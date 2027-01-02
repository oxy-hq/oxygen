//! Airhouse integration for Oxy.
//!
//! Airhouse is a managed analytics warehouse that speaks the PostgreSQL wire
//! protocol but executes SQL in the DuckDB dialect. This crate owns everything
//! Oxy needs to talk to Airhouse:
//!
//! - The query connector, `AirhouseConnector` (pgwire transport, DuckDB
//!   dialect), is not here: it is `agentic_connector::airhouse`, beside every
//!   other backend, since depth agentic-4 P2 (2026-11-30; it was this crate's
//!   `connector` feature, and the `airhouse -> agentic-connector` tier line).
//! - **`credentials`** feature — Sea-ORM entity for `airhouse_tenants` plus
//!   the airhouse migrator. Pulled in by `oxy` core to surface
//!   `DatabaseType::AirhouseManaged` config errors and run airhouse
//!   migrations on startup.
//! - **`admin`** feature — implies `credentials`. Adds the admin HTTP client
//!   (`AirhouseAdminClient`), tenant provisioner, SA-backed token broker and
//!   env-driven config loader.
//!
//! No HTTP: the `/airhouse/me/*` routes are `oxy-api-data-plane`'s and the
//! staff console's handlers are `oxy-api-tenancy`'s, and the local-mode seeder
//! is `oxy-server`'s, so this client does not depend on `oxy-authn`.
//! - **`sql-rules`** feature — what SQL a custom app may send to its own
//!   schema (`sql_rules`).
//! - **`import`** feature — implies `admin`. Loads a CSV or
//!   Parquet file into a table in a workspace's tenant (`import`), reading it
//!   with DuckDB in this process.
//! - **`preview-sql`** feature — implies `sql-rules`. The AST rewrite and the
//!   independent verifier that keep a workspace preview's Airhouse writes in
//!   `preview_<key>__<schema>` (`preview_sql`), and the same overlay for a
//!   custom-app environment's sibling schema.
//! - **`preview-registry`** feature — implies `preview-sql`. The Postgres
//!   store of which tables an overlay holds (`preview_sql::registry`).

// `TenantImporter::import` awaits the provisioner and the broker inside one
// `async_trait` future, whose layout exceeds the default query depth.
#![recursion_limit = "256"]

/// The schemas a custom app owns, and how a non-production environment's
/// sibling of one is named — pure, so every feature can hide the siblings.
/// The kernel SQL-rules contract's (`oxy_sql_rules::app_schema`) since domain
/// A1 (it was `oxy-shared`'s from depth agentic-4 P2); re-exported at its old
/// path.
pub use oxy_sql_rules::app_schema;

/// The SQL a custom app may send to its own Airhouse schema, how SQL is parsed
/// wherever a check depends on it, and an app's statement moved to a
/// non-production sibling: the kernel SQL-rules contract's since domain A1,
/// re-exported at their old paths.
#[cfg(feature = "sql-rules")]
pub use oxy_sql_rules::{sql_parse, sql_retarget, sql_rules};

/// Which statements in a SQL string write, and which tables a read reads: the
/// checks the pipeline tables read (`oxy-server`'s
/// `custom_apps_pipeline_tables`) puts its own statements through before it
/// sends them on a `pipeline-read` credential.
#[cfg(feature = "sql-rules")]
pub use oxy_sql_rules::{read_tables, sql_kind};

/// The rewrite and verifier that keep a workspace preview's Airhouse writes in
/// the preview's own schemas (the kernel contract's since domain A1), and the
/// Postgres store of what an overlay holds, which stays here.
#[cfg(feature = "preview-sql")]
pub mod preview_sql;

#[cfg(test)]
#[path = "sql_rules_contract_tests.rs"]
mod sql_rules_contract_tests;

#[cfg(feature = "credentials")]
pub mod entity;

#[cfg(feature = "credentials")]
pub mod migration;

#[cfg(feature = "admin")]
pub mod admin;

#[cfg(feature = "admin")]
pub mod broker;

#[cfg(feature = "admin")]
pub mod metrics;

#[cfg(feature = "admin")]
pub mod config;

/// Airhouse's Quack endpoint: where it is, and what a DuckDB client runs to attach.
#[cfg(feature = "admin")]
pub mod quack;

#[cfg(feature = "admin")]
pub mod provisioner;

#[cfg(feature = "admin")]
pub mod post_provision;

/// Read-only client for the numbers Airhouse reports about itself: storage,
/// file health and maintenance runs per tenant, and each process's counters.
#[cfg(feature = "admin")]
pub mod stats;

/// The kernel `PlatformDb` port the broker and provisioner take, and the
/// process-wide install their factories forward to.
#[cfg(feature = "admin")]
pub mod platform;

/// Give a workspace its tenant when it has none (idempotent).
#[cfg(feature = "admin")]
pub mod ensure_tenant;

/// Remove the tenants of workspaces that are being deleted.
#[cfg(feature = "admin")]
pub mod workspace_delete;

/// The system-purpose tenant client every Oxy Airhouse writer shares.
#[cfg(feature = "tenant")]
pub mod tenant;

/// Load a CSV or Parquet file into a table in a workspace's tenant.
#[cfg(feature = "import")]
pub mod import;

// ── Re-exports ────────────────────────────────────────────────────────────────

#[cfg(feature = "admin")]
pub use admin::{
    AirhouseAdminClient, AirhouseError, CreatedServiceAccount, EphemeralCredential,
    ServiceAccountRecord, TenantRecord, TokenAuth, UserRecord, UserRole,
};

#[cfg(feature = "admin")]
pub use broker::{
    AirhouseTokenBroker, BrokerError, BrokerSubject, DEFAULT_EXTERNAL_TTL, DEFAULT_INTERNAL_TTL,
    SystemPurpose, airhouse_role_for,
};

#[cfg(feature = "admin")]
pub use config::{
    AIRHOUSE_ADMIN_TOKEN_VAR, AIRHOUSE_ANALYTICS_WIRE_HOST_VAR, AIRHOUSE_ANALYTICS_WIRE_PORT_VAR,
    AIRHOUSE_BASE_URL_VAR, AIRHOUSE_CATALOG_VAR, AIRHOUSE_WIRE_HOST_VAR, AIRHOUSE_WIRE_PORT_VAR,
    AirhouseConfig, AirhouseRuntimeConfig, LOCAL_ORG_ID, REQUIRED_VARS, WireEndpoint,
    analytics_wire_endpoint, ducklake_catalog, provisioner_for, token_broker, wire_endpoint,
};

#[cfg(feature = "admin")]
pub use quack::{
    AIRHOUSE_QUACK_HOST_VAR, AIRHOUSE_QUACK_PORT_VAR, QuackAccess, quack_access, quack_endpoint,
};

#[cfg(feature = "admin")]
pub use platform::{InstalledPlatformDb, SharedPlatformDb, install_platform_db};

#[cfg(feature = "admin")]
pub use post_provision::{HookError, PostProvisionHook, register_post_provision_hook};

#[cfg(feature = "admin")]
pub use provisioner::{
    DetachedTenant, ProvisionerError, RotatedServiceAccount, TenantProvisioner, TenantRemoval,
    tenant_name_for_workspace,
};

#[cfg(feature = "admin")]
pub use ensure_tenant::{EnsureTenantError, EnsuredTenant, ensure_tenant};
