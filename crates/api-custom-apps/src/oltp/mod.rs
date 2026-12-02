//! The OLTP change stream and a bundle's OLTP and Airhouse migrations.
//!
//! A group of `oxy-api-custom-apps` modules, kept together because they are cut
//! out as one crate later (domain phase CA3). Each module is re-exported at the
//! crate root, so `oxy_api_custom_apps::<module>` paths still resolve.

/// Whether a catalog app's install has its OLTP store (domain CA4).
pub(crate) mod catalog_store;
pub mod custom_apps_migrations;
/// The adapter the notification write path's inbox port takes
/// (`oxy_notifications::ports::InboxWriter`).
pub mod notification_inbox;
/// The OLTP change stream: who made each change to a table an app declares
/// under `oltpChanges`, signed.
pub mod oltp_changes;
