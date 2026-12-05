//! What this surface reads of an app's traffic over the observability store,
//! and writes to it: the serve path's wide events and metrics ([`telemetry`]),
//! the availability reading a list row carries ([`availability`]) and how many
//! open tabs still run an older build than the live one ([`open_builds`]).
//! Here since domain CA4, so `oxy-custom-apps` names no observability crate;
//! the `/fn` and `/logs` token usage count ([`usage_probe`]) since CA5.

pub mod airhouse_usage_sink;
pub mod auth_view_roles;
pub mod availability;
pub mod open_builds;
pub mod telemetry;
pub mod usage_probe;
