//! App events. (An environment's outbox of captured messages is
//! `oxy_custom_apps::outbox`; the provider webhooks, which only queue a
//! function run, are `oxy-api-custom-apps`' `functions` group's since custom-apps split
//! C5-prep.)
//!
//! Cut out of `oxy-api-custom-apps` with the `oltp` group in custom-apps split
//! C5; [`app_events`] is re-exported at the crate root
//! (`oxy_api_custom_apps_data::app_events`).

pub mod app_events;
