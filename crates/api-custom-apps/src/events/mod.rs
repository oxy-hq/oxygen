//! App events, the outbox they leave by, and the provider webhooks.
//!
//! A group of `oxy-api-custom-apps` modules, kept together because they are cut
//! out as one crate later (domain phase CA3). Each module is re-exported at the
//! crate root, so `oxy_api_custom_apps::<module>` paths still resolve.

pub mod app_events;
pub mod custom_apps_outbox;
pub mod webhooks;
