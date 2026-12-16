//! Database connection: pool initialization, auth-mode dispatch, RDS IAM
//! token refresher, and the task-router listener factory.
//!
//! Public surface is intentionally tiny — most users only need
//! [`establish_connection`] (the main pool) and
//! [`listener_factory_from_env`] (the agentic task router's dedicated
//! LISTEN connection). [`DatabaseAuthMode`] and [`IamConfig`] are also
//! exported so callers that need to validate env-var config before
//! attempting a connection (e.g. `oxy worker`) can share the canonical
//! parser without duplicating the logic.

pub(crate) mod auth_mode;
mod client;
mod direct;
pub mod errors;
pub(crate) mod iam;
mod listener;
mod migration_session;
mod pool_metrics;
mod pool_probe;
mod session_lock;
mod session_name;
mod session_timeouts;
pub mod statement_report;
mod statement_text;

pub use auth_mode::{DatabaseAuthMode, IamConfig, SslMode};
pub use client::establish_connection;
pub use direct::DirectEndpoint;
/// Now `entity::db_failure`; re-exported here so no caller changed.
pub use entity::db_failure::DbFailure;
/// Out of `oxy::database::errors` in domain S7-2.
pub use errors::is_unique_violation;
pub use listener::{
    ListenerConnectFactory, listener_factory, listener_factory_from_env, listener_ssl_mode_from_env,
};
pub use migration_session::{MigrationSessionSettings, close_migration_pool, open_migration_pool};
pub use session_lock::{AdvisoryKey, SessionLock, configure_lock_sessions};
pub use session_name::{MIGRATION_APPLICATION_NAME, configure_application_name};
pub use session_timeouts::{SessionTimeouts, configure_session_timeouts};
