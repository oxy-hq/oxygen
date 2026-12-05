//! The boot configuration this process refuses to start without:
//! `oxy_surface_core::config::BootConfig`, and the hosts it answers on
//! (`oxy_host_dispatch::hosts::HostsConfig`).
//!
//! The hosts were a field of `BootConfig`, validated by `BootConfig::init` and
//! installed into the host dispatch's store there, until domain S2-c moved that
//! here so `oxy-surface-core` names no host crate. Every server command that called
//! `BootConfig::init` calls [`init`] instead (`serve`, `worker`, `decision-run`),
//! so the hosts are still validated at boot and installed before anything reads
//! them. A malformed `OXY_API_URL` still refuses the boot, naming the variable,
//! in the same `VAR="value": problem` words.

use std::sync::Arc;

use oxy_authn::token::service::ServiceToken;
use oxy_host_dispatch::hosts::{self, HostsConfig};
use oxy_surface_core::config::{BootConfig, ConfigError};

/// Parse the environment once, refuse a value the process cannot use, keep the
/// configuration, and install the hosts for the host dispatch. The error is the
/// message `BootConfig::init` gave (`VAR="value": problem`).
pub(crate) fn init() -> Result<Arc<BootConfig>, String> {
    let config = BootConfig::init().map_err(|e| e.to_string())?;
    service_tokens(&config).map_err(|e| e.to_string())?;
    hosts::install(validated(hosts::from_env())?);
    Ok(config)
}

/// The services `OXY_SERVICE_TOKENS` configures, or why it cannot be used. The
/// value is never echoed: the error names the variable and the problem. Parsed
/// here since q1 P1 so `oxy-surface-core` names no token parser; `init` runs it so a
/// malformed value still refuses the boot.
pub(crate) fn service_tokens(config: &BootConfig) -> Result<Vec<ServiceToken>, ConfigError> {
    let raw = config.service_tokens.as_deref().unwrap_or_default();
    oxy_authn::token::service::parse(raw).map_err(|problem| ConfigError {
        var: "OXY_SERVICE_TOKENS",
        value: "(not shown)".to_string(),
        problem,
    })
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

    // `BootConfig::validate`'s service-token assertions, moved with the parse.

    #[test]
    fn a_malformed_service_token_list_refuses_the_boot() {
        let parse = |raw: &str| {
            let map = HashMap::from([("OXY_SERVICE_TOKENS".to_string(), raw.to_string())]);
            service_tokens(&BootConfig::parse(&|name| map.get(name).cloned()))
        };
        let hash = "a".repeat(64);
        let good = format!(r#"[{{"name":"ferret","role":"global_admin","sha256":"{hash}"}}]"#);
        assert_eq!(parse(&good).unwrap().len(), 1);

        for bad in [
            "not json".to_string(),
            good.replace("global_admin", "global_owner"),
            good.replace(&hash, &"A".repeat(64)),
        ] {
            let err = parse(&bad).err().unwrap_or_else(|| panic!("{bad}"));
            assert_eq!(err.var, "OXY_SERVICE_TOKENS");
            assert!(!err.to_string().contains(&hash), "{err}");
        }
    }

    // The two hosts assertions `oxy_surface_core::config`'s tests made while the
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
