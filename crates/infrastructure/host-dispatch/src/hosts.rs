//! Loading the hosts and zones a deployment answers on. The value and its
//! derivations are the kernel's ([`oxy_shared::hosts::HostsConfig`], re-exported
//! here); this module reads it from the environment ([`from_env`]) and keeps the
//! process's copy ([`install`], [`current`]).
//!
//! This file is the second half of the central config module
//! (`oxy-server`'s `boot_config`, which validates and installs it
//! beside `BootConfig::init`; until domain S2-c it was a `BootConfig` field): it moved down with the host dispatch that
//! reads it (depth D5), and the `env_reads` guard counts it as central.
//!
//! # The ambient reader, and why it is still here
//!
//! The middlewares read the hosts from their [`crate::HostDispatch`] state,
//! which `oxy-server` builds. About sixty call sites of the zero-argument
//! helpers (`parse_app_host`, `parse_org_subdomain`, `admin_base_url`, …) do
//! not have that state, so they read [`current`]: what [`install`] stored at
//! boot (`oxy-server`'s `boot_config::init` calls it), or, in a process that never booted a
//! server (a test, a CLI command), a fresh lenient parse of the environment,
//! exactly as `BootConfig::current` behaves. It fails closed: an unset or
//! malformed variable derives no zone, so a host matches nothing rather than
//! everything. Threading the hosts to those sites, and deleting this reader,
//! is a follow-up.

use std::sync::{Arc, OnceLock};

pub use oxy_shared::hosts::{HostsConfig, InvalidHosts};

static INSTALLED: OnceLock<Arc<HostsConfig>> = OnceLock::new();

/// Parse the process environment, leniently.
pub fn from_env() -> HostsConfig {
    HostsConfig::parse(&|name| std::env::var(name).ok())
}

/// Keep `hosts` as this process's hosts. Called by `oxy-server`'s
/// `boot_config::init` with the value it validated. The first install wins and
/// later ones are ignored; returns what is stored.
pub fn install(hosts: HostsConfig) -> Arc<HostsConfig> {
    Arc::clone(INSTALLED.get_or_init(|| Arc::new(hosts)))
}

/// This process's hosts: what [`install`] stored, or, in a process that never
/// called it, a fresh lenient parse of the environment.
pub fn current() -> Arc<HostsConfig> {
    match INSTALLED.get() {
        Some(stored) => Arc::clone(stored),
        None => Arc::new(from_env()),
    }
}
