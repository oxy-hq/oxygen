//! How a request's host is read: the hosts and zones a deployment answers on
//! ([`HostsConfig`]), and the pure parsers over them — custom-app hosts
//! ([`app_host`]), bare org subdomains ([`org_host`]) and customer-owned
//! custom domains ([`custom_domain`]), and which app environment a request
//! addresses ([`env_request`]).
//!
//! Vocabulary only. Every function takes the [`HostsConfig`] (or the zones
//! derived from it) as an argument, and nothing here reads the environment,
//! a database or a cache. Loading the config, the lookups and the
//! middlewares are `oxy-host-dispatch`'s, which re-exports these at their old
//! paths. `url` is here as a pure parser (`OXY_API_URL`, a customer's
//! hostname), the reason `crate-layers.toml` names it for this crate.

pub mod app_host;
mod config;
pub mod custom_domain;
pub mod env_request;
pub mod mail_address;
pub mod org_host;

pub use config::{HostsConfig, InvalidHosts};
