//! The Oxy Functions host and runtime, the job that runs a function, and a
//! function's schema and validation.
//!
//! A group of `oxy-api-custom-apps` modules, kept together because they are cut
//! out as one crate later (domain phase CA3). Each module is re-exported at the
//! crate root, so `oxy_api_custom_apps::<module>` paths still resolve.

/// A function run a sandbox agent token queued, admitted again before it
/// starts (out of the `agent` group with domain CA3, 2026-12-02).
pub(crate) mod app_function_agent;
pub mod app_function_executor;
pub mod custom_apps_functions;
// The production `FunctionProjectContext` and `FunctionQueryExecutor` are
// `oxy-server`'s (`surface_contexts::custom_apps`, domain S3-7).
pub mod function_runtime;
/// The adapter the notification write path's inbox port takes
/// (`oxy_notifications::ports::InboxWriter`), for `ctx.notify` and the
/// console's test notification. Out of the `oltp` group with custom-apps split
/// C5-prep.
pub mod notification_inbox;
pub(crate) mod notify_ports;
/// The org directory `ctx.org.*` reads (out of the `serve` group with
/// custom-apps split B5: the host is its one caller).
pub mod org_directory;
/// The one `app.staging.held` writer: the function host's held log, and the
/// agent piece through the `HeldLog` port (out of the `environments` group
/// with custom-apps split C6-prep).
pub mod staging_held;
/// The provider webhooks that queue a function run (out of the `events` group
/// with custom-apps split C5-prep: they read the function's webhook contract
/// and enqueue through `FunctionRuns`, nothing of app events).
pub mod webhooks;
/// The audit entries a custom app's writes and held calls are recorded as
/// (out of the `serve` group with custom-apps split B5).
pub mod write_record_audit;
