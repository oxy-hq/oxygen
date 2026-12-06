//! A custom app's declared migrations, with no database in sight: what can go
//! wrong and what was declared ([`types`]), bundle bytes to a plan
//! ([`plan`]), the Airhouse schema and rules a file is held to
//! ([`airhouse_rules`]), and a build's declarations re-read from the build
//! store ([`declared`]), and the ledger it is planned against
//! ([`ledger`]).
//!
//! Here since domain CA3: the publish saga, the promote plan and the
//! environments all read them. Applying them (the ledger, the app's OLTP and
//! Airhouse connections) stays in `oxy-api-custom-apps`'
//! `custom_apps_migrations`, which re-exports each at its old path.

pub mod airhouse_rules;
pub mod declared;
pub mod ledger;
pub mod plan;
pub mod types;
