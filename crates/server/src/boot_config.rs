//! The boot configuration this process refuses to start without:
//! `oxy_app_core::config::BootConfig`, and the hosts it answers on
//! (`oxy_host_dispatch::hosts::HostsConfig`).
//!
//! The hosts were a field of `BootConfig`, validated by `BootConfig::init` and
//! installed into the host dispatch's store there, until domain S2-c moved that
//! here so `oxy-app-core` names no host crate. Every server command that called
//! `BootConfig::init` calls [`init`] instead (`serve`, `worker`, `decision-run`),
//! so the hosts are still validated at boot and installed before anything reads
//! them. A malformed `OXY_API_URL` still refuses the boot, naming the variable,
//! in the same `VAR="value": problem` words.

use std::sync::Arc;

use oxy_app_core::config::BootConfig;
use oxy_host_dispatch::hosts::{self, HostsConfig};

/// Parse the environment once, refuse a value the process cannot use, keep the
/// configuration, and install the hosts for the host dispatch. The error is the
/// message `BootConfig::init` gave (`VAR="value": problem`).
pub(crate) fn init() -> Result<Arc<BootConfig>, String> {
    let config = BootConfig::init().map_err(|e| e.to_string())?;
    hosts::install(validated(hosts::from_env())?);
    Ok(config)
}

/// `hosts`, or why the deployment's hosts cannot be used.
fn validated(hosts: HostsConfig) -> Result<HostsConfig, String> {
    hosts.validate().map_err(|e| e.to_string())?;
    Ok(hosts)
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    fn hosts(pairs: &[(&str, &str)]) -> HostsConfig {
        let map: HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        HostsConfig::parse(&|name| map.get(name).cloned())
    }

    // The two hosts assertions `oxy_app_core::config`'s tests made while the
    // hosts were a `BootConfig` field (domain S2-c moved them here).

    #[test]
    fn an_empty_environment_has_no_api_url_and_validates() {
        let h = validated(hosts(&[])).expect("an empty environment boots");
        assert_eq!(h.api_url, None);
    }

    #[test]
    fn a_full_environment_derives_the_admin_base() {
        let h = validated(hosts(&[(
            "OXY_API_URL",
            "https://app-dev.oxygen-hq.com/api",
        )]))
        .expect("a well-formed URL boots");
        assert_eq!(
            h.admin_base_url().as_deref(),
            Some("https://app-dev.oxygen-hq.com")
        );
    }

    #[test]
    fn a_malformed_api_url_refuses_the_boot_naming_the_variable() {
        let err = validated(hosts(&[("OXY_API_URL", "not a url")])).unwrap_err();
        assert!(err.starts_with("OXY_API_URL=\"not a url\": "), "{err}");
    }
}
