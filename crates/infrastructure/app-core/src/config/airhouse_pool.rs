//! What `oxy-app`'s Airhouse connection pool reads about its deployment.
//!
//! The type, its default and the ceiling value are the kernel's
//! (`oxy_shared::airhouse_pool`, depth E10), re-exported here for `BootConfig`;
//! the parse from the environment stays here, in the central config module.

pub use oxy_shared::airhouse_pool::{AirhousePoolConfig, DEFAULT_MAX_LIVE_CONNS};

/// Parse [`AirhousePoolConfig`] from `var`, a lookup over variable names.
pub fn parse(var: &dyn Fn(&str) -> Option<String>) -> AirhousePoolConfig {
    AirhousePoolConfig {
        max_live_conns: var("OXY_AIRHOUSE_POOL_MAX_LIVE_CONNS")
            .and_then(|v| v.trim().parse::<usize>().ok())
            // `0` would make every connect wait for a permit that can
            // never exist, so it falls back to the default like any other
            // unusable value rather than wedging the process.
            .filter(|n| *n > 0)
            .unwrap_or(DEFAULT_MAX_LIVE_CONNS),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::{AirhousePoolConfig, DEFAULT_MAX_LIVE_CONNS};

    fn parse(pairs: &[(&str, &str)]) -> AirhousePoolConfig {
        let map: HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        super::parse(&|name| map.get(name).cloned())
    }

    #[test]
    fn an_unconfigured_deployment_gets_the_default() {
        assert_eq!(parse(&[]).max_live_conns, DEFAULT_MAX_LIVE_CONNS);
    }

    #[test]
    fn a_configured_ceiling_is_taken_as_given() {
        assert_eq!(
            parse(&[("OXY_AIRHOUSE_POOL_MAX_LIVE_CONNS", "64")]).max_live_conns,
            64
        );
        // Whitespace from a YAML value should not cost the deployment its setting.
        assert_eq!(
            parse(&[("OXY_AIRHOUSE_POOL_MAX_LIVE_CONNS", " 8 ")]).max_live_conns,
            8
        );
    }

    #[test]
    fn a_zero_ceiling_falls_back_instead_of_wedging_the_process() {
        // A ceiling of nothing would make every connect wait for a permit that
        // cannot exist. Taking it literally would stop the process talking to
        // Airhouse at all, which no deployment can have meant.
        assert_eq!(
            parse(&[("OXY_AIRHOUSE_POOL_MAX_LIVE_CONNS", "0")]).max_live_conns,
            DEFAULT_MAX_LIVE_CONNS
        );
    }

    #[test]
    fn an_unusable_value_falls_back_rather_than_refusing_the_boot() {
        for bad in ["", "lots", "-4", "3.5"] {
            assert_eq!(
                parse(&[("OXY_AIRHOUSE_POOL_MAX_LIVE_CONNS", bad)]).max_live_conns,
                DEFAULT_MAX_LIVE_CONNS,
                "{bad:?} should fall back"
            );
        }
    }
}
