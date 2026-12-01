//! App events and the provider webhooks. (An environment's outbox of captured
//! messages is `oxy_custom_apps::outbox`.)
//!
//! A group of `oxy-api-custom-apps` modules, kept together because they are cut
//! out as one crate later (domain phase CA3). Each module is re-exported at the
//! crate root, so `oxy_api_custom_apps::<module>` paths still resolve.

pub mod app_events;
pub mod webhooks;
