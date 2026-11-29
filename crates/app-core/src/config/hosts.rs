//! The hosts and zones a deployment answers on: `oxy_host_dispatch::hosts`
//! since depth D5, where the host dispatch that reads them moved. Still a
//! field of [`super::BootConfig`] (`BootConfig::init` installs it there too, so
//! the host dispatch's ambient reader and this config never disagree), and
//! re-exported here at its old path for one release.

pub use oxy_host_dispatch::hosts::{HostsConfig, InvalidHosts};

impl From<InvalidHosts> for super::ConfigError {
    fn from(e: InvalidHosts) -> Self {
        Self {
            var: e.var,
            value: e.value,
            problem: e.problem,
        }
    }
}
