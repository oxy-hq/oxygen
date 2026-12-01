//! The agent ask, its run stream, the automation run, the agent a function
//! acts as, and the data-plane twins a bundle reads through.
//!
//! A group of `oxy-api-custom-apps` modules, kept together because they are cut
//! out as one crate later (domain phase CA3). Each module is re-exported at the
//! crate root, so `oxy_api_custom_apps::<module>` paths still resolve.

pub mod agent_ask;
pub mod agent_ask_staging;
pub mod agent_run_stream;
pub(crate) mod app_function_agent;
pub mod automation_run;
pub mod custom_apps_agent_built;
pub mod custom_apps_agent_refusal;
pub mod custom_apps_threads;
pub mod data_plane;
