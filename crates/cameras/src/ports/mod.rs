//! The camera domain's driven ports: what it needs from infrastructure,
//! in its own types. Adapters implement them one tier up, in
//! `oxy-api-cameras`, and `oxy-server` or the routes hand them in as
//! required arguments (domain phase, wave D).

pub mod airhouse;
pub mod org_secrets;
pub mod unifi;
