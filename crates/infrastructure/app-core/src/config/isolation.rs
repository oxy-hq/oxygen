//! Which isolation port `oxy-server` installs, as the deployment set it
//! (`crates/server/src/isolation_port.rs`, `internal-docs/isolation-port.md`).
//!
//! - `OXY_ISOLATION_BACKEND`: `none` (unset), `kubernetes`, `agentcore` or `local`.
//! - `OXY_ISOLATION_ALLOW_LOCAL`: `1` lets `local` boot, which isolates nothing.
//! - `OXY_ISOLATION_NAMESPACE` and `OXY_ISOLATION_PROFILES`: where the
//!   Kubernetes backend claims sandboxes, and which warm pool serves each
//!   profile (`name=pool[,name=pool...]`).
//! - `OXY_ISOLATION_AGENTCORE_REGION`: the AWS region of the `agentcore`
//!   backend's code interpreters (the default AWS chain when unset); its
//!   profiles are `OXY_ISOLATION_PROFILES` as `name=interpreter:network`.
//!
//! Kept as written: `oxy-server` parses them and refuses the boot on a value it
//! cannot use, naming the variable.

/// The isolation settings of this process, as written.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IsolationConfig {
    pub backend: Option<String>,
    pub allow_local: bool,
    pub namespace: Option<String>,
    pub profiles: Option<String>,
    pub agentcore_region: Option<String>,
    /// `OXY_ISOLATION_PER_ORG_CAP`, as written: the Kubernetes backend's
    /// per-org limit on live environments.
    pub per_org_cap: Option<String>,
}

impl IsolationConfig {
    /// The settings from `var`, a lookup over variable names.
    pub fn parse(var: &dyn Fn(&str) -> Option<String>) -> Self {
        let set = |name: &str| var(name).filter(|v| !v.trim().is_empty());
        Self {
            backend: set("OXY_ISOLATION_BACKEND"),
            allow_local: var("OXY_ISOLATION_ALLOW_LOCAL").as_deref() == Some("1"),
            namespace: set("OXY_ISOLATION_NAMESPACE"),
            profiles: set("OXY_ISOLATION_PROFILES"),
            agentcore_region: set("OXY_ISOLATION_AGENTCORE_REGION"),
            per_org_cap: set("OXY_ISOLATION_PER_ORG_CAP"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::IsolationConfig;

    #[test]
    fn blank_is_unset_and_only_1_allows_local() {
        let env = |pairs: &'static [(&'static str, &'static str)]| {
            move |k: &str| {
                pairs
                    .iter()
                    .find(|(n, _)| *n == k)
                    .map(|(_, v)| v.to_string())
            }
        };
        assert_eq!(
            IsolationConfig::parse(&env(&[])),
            IsolationConfig::default()
        );
        let c = IsolationConfig::parse(&env(&[
            ("OXY_ISOLATION_BACKEND", " "),
            ("OXY_ISOLATION_ALLOW_LOCAL", "true"),
            ("OXY_ISOLATION_NAMESPACE", "ns"),
            ("OXY_ISOLATION_AGENTCORE_REGION", " us-west-2"),
        ]));
        assert_eq!(c.backend, None);
        assert!(!c.allow_local);
        assert_eq!(c.namespace.as_deref(), Some("ns"));
        assert_eq!(c.agentcore_region.as_deref(), Some(" us-west-2"));
        assert!(IsolationConfig::parse(&env(&[("OXY_ISOLATION_ALLOW_LOCAL", "1")])).allow_local);
    }
}
