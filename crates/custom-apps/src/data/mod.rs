//! The custom-app data plane's store: app events now, migrations and the
//! OLTP change vocabulary next (custom-apps split B3). The future
//! `oxy-custom-apps-data` crate.
//!
//! Re-exported at the crate root (`oxy_custom_apps::event_store`), as the
//! other groups are.

pub mod event_store;
