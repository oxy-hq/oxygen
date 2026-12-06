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
pub(crate) mod notify_ports;
/// The org directory `ctx.org.*` reads (out of the `serve` group with
/// custom-apps split B5: the host is its one caller).
pub mod org_directory;
/// The audit entries a custom app's writes and held calls are recorded as
/// (out of the `serve` group with custom-apps split B5).
pub mod write_record_audit;
