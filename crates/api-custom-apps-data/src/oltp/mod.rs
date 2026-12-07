//! The OLTP change stream.
//!
//! Cut out of `oxy-api-custom-apps` with the `events` group in custom-apps
//! split C5; [`oltp_changes`] is re-exported at the crate root
//! (`oxy_api_custom_apps_data::oltp_changes`). A
//! bundle's OLTP and Airhouse migrations (`custom_apps_migrations`) and the
//! catalog store check are `oxy-api-custom-apps`' `environments` group's, and the notification
//! inbox adapter the `functions` group's, since custom-apps split C5-prep:
//! none of them shared code with the change stream.

/// The OLTP change stream: who made each change to a table an app declares
/// under `oltpChanges`, signed.
pub mod oltp_changes;
