//! What an Oxy Function may do where it runs: the environment policy, one
//! decision per host op (custom-apps split B2b); a run's captured log line and
//! the producing half of the live tail (B5). The future
//! `oxy-custom-apps-runtime` crate.
//!
//! Re-exported at the crate root (`oxy_custom_apps::env_policy`), as the
//! other groups are.

pub mod env_policy;
pub mod log_line;
pub mod tail;
