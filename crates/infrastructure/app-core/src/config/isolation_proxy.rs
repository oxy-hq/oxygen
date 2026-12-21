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
//!
//! One shape is not kept: a `OXY_ISOLATION_PROXY_PORT` that begins with a URL
//! scheme (`tcp://172.20.168.10:8089`) is read as unset. Kubernetes injects
//! `<SERVICE>_PORT=tcp://<ip>:<port>` into every pod for each Service in its
//! namespace, so a Service named `oxy-isolation-proxy` hands every pod of that
//! namespace this very variable name, and a serve pod would see a port with no
//! host and refuse to boot. The setting is a bare port number, so that shape is
//! never ours; [`IsolationProxyConfig::ignored_port_scheme`] carries the scheme
//! so the boot can say it was ignored. A Service in front of the workers is
//! still better named so it does not collide.

/// The model proxy settings of this process, as written.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IsolationProxyConfig {
    pub port: Option<String>,
    pub host: Option<String>,
    pub upstream: Option<String>,
    /// `OXY_ISOLATION_PROXY_MAX_IN_FLIGHT`: how many requests the proxy works
    /// on at once, all runs together. Unset is the proxy's default.
    pub max_in_flight: Option<String>,
    /// The scheme (`tcp`) of a `OXY_ISOLATION_PROXY_PORT` that was ignored
    /// because it is a Kubernetes Service variable, not a port. `None` when
    /// the port was not ignored. Kept only so the boot can log it.
    pub ignored_port_scheme: Option<String>,
}

/// The scheme of `value` when it is a Kubernetes service-link address
/// (`tcp://172.20.168.10:8089`: letters, then `://`), else `None`.
pub fn service_link_scheme(value: &str) -> Option<&str> {
    let (scheme, _) = value.split_once("://")?;
    (!scheme.is_empty() && scheme.chars().all(|c| c.is_ascii_alphabetic())).then_some(scheme)
}

impl IsolationProxyConfig {
    /// The settings from `var`, a lookup over variable names.
    pub fn parse(var: &dyn Fn(&str) -> Option<String>) -> Self {
        let set = |name: &str| {
            var(name)
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
        };
        let mut port = set("OXY_ISOLATION_PROXY_PORT");
        let ignored_port_scheme = port
            .as_deref()
            .and_then(service_link_scheme)
            .map(str::to_string);
        if ignored_port_scheme.is_some() {
            port = None;
        }
        Self {
            port,
            host: set("OXY_ISOLATION_PROXY_HOST"),
            upstream: set("OXY_ISOLATION_PROXY_UPSTREAM"),
            max_in_flight: set("OXY_ISOLATION_PROXY_MAX_IN_FLIGHT"),
            ignored_port_scheme,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{IsolationProxyConfig, service_link_scheme};

    fn parse_port(port: &str) -> IsolationProxyConfig {
        let port = port.to_string();
        IsolationProxyConfig::parse(&move |k: &str| {
            (k == "OXY_ISOLATION_PROXY_PORT").then(|| port.clone())
        })
    }

    #[test]
    fn a_kubernetes_service_link_is_not_the_port() {
        for link in [
            "tcp://172.20.168.10:8089",
            "udp://10.0.0.1:53",
            "sctp://10.0.0.1:9",
            " tcp://172.20.168.10:8089 ",
        ] {
            let c = parse_port(link);
            assert_eq!(c.port, None, "{link}");
            assert!(c.ignored_port_scheme.is_some(), "{link}");
        }
        assert_eq!(
            parse_port("tcp://172.20.168.10:8089")
                .ignored_port_scheme
                .as_deref(),
            Some("tcp")
        );
    }

    #[test]
    fn a_real_or_bad_port_is_kept_as_written() {
        for (written, kept) in [
            (" 8089 ", "8089"),
            ("abc", "abc"),
            ("0", "0"),
            ("http", "http"),
        ] {
            let c = parse_port(written);
            assert_eq!(c.port.as_deref(), Some(kept), "{written}");
            assert_eq!(c.ignored_port_scheme, None, "{written}");
        }
    }

    #[test]
    fn only_letters_then_a_scheme_separator_is_a_service_link() {
        assert_eq!(service_link_scheme("tcp://1.2.3.4:5"), Some("tcp"));
        assert_eq!(service_link_scheme("8089"), None);
        assert_eq!(service_link_scheme("://x"), None);
        assert_eq!(service_link_scheme("tcp:/x"), None);
        assert_eq!(service_link_scheme("1tcp://x"), None);
        assert_eq!(service_link_scheme("tcp"), None);
    }

    #[test]
    fn any_scheme_url_is_unset_and_any_digits_are_kept() {
        // The crate has no `proptest`, and a dependency is not worth this:
        // a sweep over generated scheme and digit shapes states the property.
        for scheme in ["a", "tcp", "UDP", "sctp", "Abcdefgh"] {
            for rest in ["", "x", "10.0.0.1:80", "//", "a b", "8089"] {
                let c = parse_port(&format!("{scheme}://{rest}"));
                assert_eq!(c.port, None, "{scheme}://{rest}");
            }
        }
        for digits in ["0", "1", "8089", "65535", "99999999999", "007"] {
            assert_eq!(parse_port(digits).port.as_deref(), Some(digits));
        }
    }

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
