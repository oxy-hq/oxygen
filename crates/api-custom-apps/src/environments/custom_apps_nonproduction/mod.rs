//! The staging migrations a publish queues and the worker fleet runs. The
//! `nonProduction` block they serve (its parse, the destination mapping and
//! its publish check) is the core's, `oxy_custom_apps::nonproduction_destinations`,
//! since custom-apps split B2.

pub mod queued_migrations;
pub mod staging_task;
pub mod staging_task_executor;
