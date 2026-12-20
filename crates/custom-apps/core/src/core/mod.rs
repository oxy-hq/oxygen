//! The custom-app domain proper: who may open an app and the cached chain
//! every app-keyed request runs, which build an environment serves, publish
//! authority, the manifest, secrets, app calls, and the automation
//! run's row state machine. The future `custom-apps-core` crate (CA1).
//!
//! Grouped here as a pure move (CA0): `lib.rs` re-exports every module at the
//! crate root, so `oxy_custom_apps::<module>` paths are unchanged.

pub mod agent;
pub mod agent_built;
/// The platform checker on a custom app's staging (`Action::AppCheck`) and
/// its production (`Action::AppCheckProduction`).
pub mod app_check;
/// A custom app's declared migrations: the vocabulary, the plan, the Airhouse
/// rules and a build's declarations (domain CA3).
pub mod app_migrations;
pub mod app_names;
/// The baked-in custom-app templates: the registry the gallery lists (domain CA3).
pub mod app_templates;
pub mod auth;
pub mod authenticate;
pub mod automation_run;
pub mod build_checks;
pub mod build_state;
pub mod cache;
pub mod cache_broadcast;
pub mod calls;
pub mod catalog;
pub mod custom_domains;
pub mod decision_uses;
/// A build's declared migrations read from its manifest and build store, the
/// half of `app_migrations` that names them (CA split B1).
pub mod declared_migrations;
pub mod env_resolve;
pub mod environments;
pub mod gate;
pub mod gate_user;
pub mod manifest;
pub mod non_production;
/// The `nonProduction` block of `oxy-app.json`: where a non-production
/// write lands instead of production, checked at publish (custom-apps split B2).
pub mod nonproduction_destinations;
/// The org owner a run with no invoking person acts as.
pub mod org_owner;
/// The promote saga's vocabulary the promote checks read, and its two ports.
pub mod promotion;
pub mod publish_authz;
/// The publish saga's carrier and its four ports (domain CA3).
pub mod publisher;
pub mod reach;
/// The data plane's read-only SQL gate and row cap (`/query`, `ctx.query`).
pub mod read_only_sql;
pub mod resolve;
pub mod sandbox_activity;
pub mod sandbox_instance;
pub mod sandbox_own;
pub mod sandbox_reach;
pub mod sandbox_retention;
/// The audit event a sandbox agent token's sweep writes through
/// (`SandboxTokenAudit`, custom-apps split C6-prep).
pub mod sandbox_token_audit;
pub mod secret_audit;
/// The secrets a build's `oxy-app.json` declares (domain CA3).
pub mod secret_declared;
pub mod secret_grants;
/// Which `required` keys a build leaves unset in production (custom-apps split C10b-prep).
pub mod secret_required;
/// The manifest's `"shared": true` env keys and their conflict rule (domain CA3).
pub mod shared_env;
pub mod source;
/// The build staging now serves, as a move hands it on.
pub mod staging_build;
pub mod staging_held;
pub mod staging_pin;
pub mod sync;
pub mod thread_source;
pub mod usage_probe;
pub mod verdicts;
pub mod workspace_actions;
pub mod write_record;
