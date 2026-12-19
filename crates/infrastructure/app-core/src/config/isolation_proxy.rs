//! Where the model proxy listens and what a guest is told to call
//! (`crates/server/src/isolation_agent`, `internal-docs/isolation-port.md`,
//! "The model proxy").
//!
//! - `OXY_ISOLATION_PROXY_PORT`: the local TCP port this process listens on
//!   for `POST /v1/messages`, for isolated environments only. Unset: no proxy,
//!   and an isolated agent task is refused. A guest is also sent to this port
//!   on the host below, so a Service in front of the workers must expose the
//!   same number.
//! - `OXY_ISOLATION_PROXY_HOST`: the address a guest **calls**, which is not
//!   where this process listens: the one stable address (the ClusterIP of a
//!   Service that balances across every worker pod) in front of all the
//!   workers' proxies. A run's token lives in Postgres, so whichever worker
//!   the Service picks accepts it. Not the pod IP. Required with the port.
//! - `OXY_ISOLATION_PROXY_UPSTREAM`: the model provider's base URL. Unset:
//!   `https://api.anthropic.com`.
//!
//! Kept as written: `oxy-server` parses them and refuses a bad port.

/// The model proxy settings of this process, as written.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IsolationProxyConfig {
    pub port: Option<String>,
    pub host: Option<String>,
    pub upstream: Option<String>,
    /// `OXY_ISOLATION_PROXY_MAX_IN_FLIGHT`: how many requests the proxy works
    /// on at once, all runs together. Unset is the proxy's default.
    pub max_in_flight: Option<String>,
}

impl IsolationProxyConfig {
    /// The settings from `var`, a lookup over variable names.
    pub fn parse(var: &dyn Fn(&str) -> Option<String>) -> Self {
        let set = |name: &str| {
            var(name)
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
        };
        Self {
            port: set("OXY_ISOLATION_PROXY_PORT"),
            host: set("OXY_ISOLATION_PROXY_HOST"),
            upstream: set("OXY_ISOLATION_PROXY_UPSTREAM"),
            max_in_flight: set("OXY_ISOLATION_PROXY_MAX_IN_FLIGHT"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::IsolationProxyConfig;

    #[test]
    fn blank_is_unset_and_values_are_trimmed() {
        let env = |k: &str| match k {
            "OXY_ISOLATION_PROXY_PORT" => Some(" 8089 ".to_string()),
            "OXY_ISOLATION_PROXY_HOST" => Some("  ".to_string()),
            _ => None,
        };
        let c = IsolationProxyConfig::parse(&env);
        assert_eq!(c.port.as_deref(), Some("8089"));
        assert_eq!(c.host, None);
        assert_eq!(c.upstream, None);
    }
}
