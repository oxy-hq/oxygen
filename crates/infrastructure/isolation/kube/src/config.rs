//! What the backend is told about the cluster: the namespace, and for each
//! isolation profile the warm pool serving it and what that pool's template
//! gives. The backend trusts this: it grants exactly what the profile says, so
//! a config must only name pools whose SandboxTemplate really has the network
//! device removed, the limits set, and a microVM runtime class.

use std::collections::HashMap;
use std::time::Duration;

use oxy_isolation::{Network, PlatformEndpoint, Resources};

/// Environment variable naming the namespace the claims live in.
pub const NAMESPACE_VAR: &str = "OXY_ISOLATION_NAMESPACE";
/// Environment variable holding the profile list (see [`parse_profiles`]).
pub const PROFILES_VAR: &str = "OXY_ISOLATION_PROFILES";
/// Environment variable holding the per-org cap (see [`KubeConfig::per_org_cap`]).
pub const PER_ORG_CAP_VAR: &str = "OXY_ISOLATION_PER_ORG_CAP";

/// Why a configuration was refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ConfigError {
    #[error("{0} is not set")]
    Missing(&'static str),
    #[error("invalid isolation profile {entry:?}: {reason}")]
    Profile { entry: String, reason: String },
    #[error("{PER_ORG_CAP_VAR}={0:?} is not a whole number of at least 1")]
    PerOrgCap(String),
}

/// One profile: the pool that serves it and what its template gives.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KubeProfile {
    /// The SandboxWarmPool a claim draws from (`spec.warmPoolRef.name`).
    pub warm_pool: String,
    pub network: Network,
    pub resources: Resources,
    /// Where the template mounts its memory-backed scratch, if it does.
    pub scratch_dir: Option<String>,
}

impl KubeProfile {
    /// The template the infrastructure ships: no network, 1 CPU, 1 GiB, a
    /// 256 MiB memory scratch at `/scratch`.
    pub fn default_for(pool: &str) -> Self {
        Self::with(pool, 1000, 1024, 256, Network::None)
    }

    fn with(
        pool: &str,
        cpu_millis: u32,
        memory_mib: u32,
        scratch_mib: u32,
        network: Network,
    ) -> Self {
        Self {
            warm_pool: pool.to_string(),
            network,
            resources: Resources {
                cpu_millis,
                memory_mib,
                scratch_mib,
            },
            scratch_dir: (scratch_mib > 0).then(|| "/scratch".to_string()),
        }
    }
}

#[derive(Debug, Clone)]
pub struct KubeConfig {
    pub namespace: String,
    pub profiles: HashMap<String, KubeProfile>,
    /// How long an acquire waits for a pod before it answers `Capacity`.
    pub claim_wait: Duration,
    /// The container exec runs in.
    pub container: String,
    /// At most this many live claims per org (`crate::org_cap`); `None`, no
    /// cap. Platform claims are never counted.
    pub per_org_cap: Option<u32>,
}

impl KubeConfig {
    pub fn new(namespace: impl Into<String>, profiles: HashMap<String, KubeProfile>) -> Self {
        Self {
            namespace: namespace.into(),
            profiles,
            claim_wait: Duration::from_secs(90),
            container: "runner".to_string(),
            per_org_cap: None,
        }
    }

    /// From the values of `OXY_ISOLATION_NAMESPACE` and
    /// `OXY_ISOLATION_PROFILES`, which `oxy-server` reads through its boot
    /// config (`oxy_surface_core::config::IsolationConfig`).
    pub fn from_values(
        namespace: Option<&str>,
        profiles: Option<&str>,
    ) -> Result<Self, ConfigError> {
        let namespace = namespace
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or(ConfigError::Missing(NAMESPACE_VAR))?;
        let profiles = profiles
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or(ConfigError::Missing(PROFILES_VAR))?;
        Ok(Self::new(namespace, parse_profiles(profiles)?))
    }

    /// With the per-org cap `value` (`OXY_ISOLATION_PER_ORG_CAP`) states:
    /// unset or blank, no cap; otherwise a whole number of at least 1.
    pub fn with_per_org_cap(mut self, value: Option<&str>) -> Result<Self, ConfigError> {
        self.per_org_cap = match value.map(str::trim).filter(|v| !v.is_empty()) {
            None => None,
            Some(v) => match v.parse::<u32>() {
                Ok(cap) if cap >= 1 => Some(cap),
                _ => return Err(ConfigError::PerOrgCap(v.to_string())),
            },
        };
        Ok(self)
    }
}

/// `name=pool[,name=pool...]`, each entry optionally
/// `name=pool:cpu_millis:memory_mib:scratch_mib:network`, where `network` is what
/// the pool's template really enforces: `none` (no network device),
/// `public` (a guest firewall that leaves only public addresses),
/// `public+airhouse` (that, plus exactly one `ip:port`: the platform's Airhouse
/// wire endpoint), or `model-proxy` (a guest firewall that leaves exactly one
/// `ip:port`: the model proxy's Service). The backend trusts it, so never name a
/// pool whose template lacks the matching firewall as any of the last three.
pub fn parse_profiles(spec: &str) -> Result<HashMap<String, KubeProfile>, ConfigError> {
    let mut out = HashMap::new();
    for entry in spec.split(',').map(str::trim).filter(|e| !e.is_empty()) {
        let bad = |reason: &str| ConfigError::Profile {
            entry: entry.to_string(),
            reason: reason.to_string(),
        };
        let (name, rest) = entry
            .split_once('=')
            .ok_or_else(|| bad("expected name=pool"))?;
        if !is_profile_name(name) {
            return Err(bad(
                "the profile name is 1-63 of a-z, 0-9, _ and -, starting with a letter or digit",
            ));
        }
        let profile = parse_pool(rest).map_err(|r| bad(&r))?;
        if out.insert(name.to_string(), profile).is_some() {
            return Err(bad("the profile is listed twice"));
        }
    }
    if out.is_empty() {
        return Err(ConfigError::Profile {
            entry: spec.to_string(),
            reason: "no profiles".to_string(),
        });
    }
    Ok(out)
}

fn parse_pool(rest: &str) -> Result<KubeProfile, String> {
    let parts: Vec<&str> = rest.split(':').collect();
    let pool = parts[0];
    if pool.is_empty()
        || pool.len() > 253
        || !pool
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'.')
    {
        return Err(format!("{pool:?} is not a pool name"));
    }
    match parts.len() {
        1 => Ok(KubeProfile::default_for(pool)),
        5 => {
            let num = |s: &str, what: &str| {
                s.parse::<u32>()
                    .map_err(|_| format!("{what} {s:?} is not a number"))
            };
            let network = match parts[4] {
                "none" => Network::None,
                "public" => Network::PublicOnly,
                "public+airhouse" => Network::PublicAnd(vec![PlatformEndpoint::Airhouse]),
                "model-proxy" => Network::Platform(vec![PlatformEndpoint::ModelProxy]),
                other => {
                    return Err(format!(
                        "network {other:?} is none, public, public+airhouse or model-proxy"
                    ));
                }
            };
            Ok(KubeProfile::with(
                pool,
                num(parts[1], "cpu_millis")?,
                num(parts[2], "memory_mib")?,
                num(parts[3], "scratch_mib")?,
                network,
            ))
        }
        _ => Err("expected pool or pool:cpu_millis:memory_mib:scratch_mib:network".to_string()),
    }
}

/// A profile name is also a label value, so it must be a valid one.
fn is_profile_name(s: &str) -> bool {
    let b = s.as_bytes();
    !b.is_empty()
        && b.len() <= 63
        && b[0].is_ascii_alphanumeric()
        && b[b.len() - 1].is_ascii_alphanumeric()
        && b.iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'_' || *c == b'-')
}

#[cfg(test)]
#[path = "config_tests.rs"]
mod tests;
