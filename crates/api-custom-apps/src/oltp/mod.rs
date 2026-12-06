//! The OLTP change stream.
//!
//! A group of `oxy-api-custom-apps` modules, kept together because they are cut
//! out as one crate later (domain phase CA3). Each module is re-exported at the
//! crate root, so `oxy_api_custom_apps::<module>` paths still resolve. A
//! bundle's OLTP and Airhouse migrations (`custom_apps_migrations`) and the
//! catalog store check are the `environments` group's, and the notification
//! inbox adapter the `functions` group's, since custom-apps split C5-prep:
//! none of them shared code with the change stream.

/// The OLTP change stream: who made each change to a table an app declares
/// under `oltpChanges`, signed.
pub mod oltp_changes;
