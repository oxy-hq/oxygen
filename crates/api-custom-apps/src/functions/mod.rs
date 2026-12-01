//! The Oxy Functions host and runtime, the job that runs a function, and a
//! function's schema and validation.
//!
//! A group of `oxy-api-custom-apps` modules, kept together because they are cut
//! out as one crate later (domain phase CA3). Each module is re-exported at the
//! crate root, so `oxy_api_custom_apps::<module>` paths still resolve.

pub mod app_function_executor;
pub mod custom_apps_functions;
pub mod function_runtime;
pub(crate) mod notify_ports;
