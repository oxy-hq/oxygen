//! What a caller asks for: [`AcquireRequest`] and its parts.

use std::fmt;
use std::time::Duration;

use uuid::Uuid;

use crate::capability::Capabilities;
use crate::error::{IsolationError, Refused};

/// The longest time to live any request may ask for. Six hours is the task
/// lease's own bound: the slowest Airway run seen on dev took 1 h 41 min, and
/// nothing outlives the task that acquired it.
pub const MAX_TTL: Duration = Duration::from_secs(6 * 60 * 60);

/// A named kind of workload. The backend maps it to what it runs: an image and
/// a warm pool, a hosted template, a local command line. The well-known names
/// are constants; a backend that has no mapping for one refuses it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Profile(String);

impl Profile {
    /// The isolation probe: a shell and coreutils, no network.
    pub const PROBE: &'static str = "probe";
    /// One Airway run (`agentic_airway::runner::isolated`, behind `airway_sandbox`).
    pub const AIRWAY: &'static str = "airway";
    /// One decision run (not built).
    pub const DECISION: &'static str = "decision";
    /// An org's function worker (not built).
    pub const FUNCTION: &'static str = "function";
    /// An agent's code tool, in ask mode or from a schedule (not built).
    pub const AGENT_CODE: &'static str = "agent_code";

    pub fn new(name: impl Into<String>) -> Self {
        Self(name.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for Profile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// CPU, memory and scratch space. A backend grants at least this or refuses.
/// `scratch_mib` is the writable space for the environment's programs, which a
/// microVM backend keeps in memory (guest disk writes are slow), so it counts
/// against memory there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Resources {
    pub cpu_millis: u32,
    pub memory_mib: u32,
    pub scratch_mib: u32,
}

impl Resources {
    /// Whether every field of `self` is at least `other`'s.
    pub fn covers(&self, other: &Resources) -> bool {
        self.cpu_millis >= other.cpu_millis
            && self.memory_mib >= other.memory_mib
            && self.scratch_mib >= other.scratch_mib
    }
}

/// Where the environment may connect to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Network {
    /// Nowhere. A microVM backend boots it with no network device.
    None,
    /// Public internet addresses only: no private, link-local, loopback or
    /// cluster address, and no cloud metadata service.
    PublicOnly,
    /// The public internet as in [`Network::PublicOnly`], plus exactly these
    /// endpoints of Oxy's and nothing else private. What an Airway run needs:
    /// its source on the internet and the workspace's Airhouse. A grant of
    /// `PublicOnly` does not honour it, nor the reverse.
    PublicAnd(Vec<PlatformEndpoint>),
    /// Only these hosts (exact DNS names, lower case), on any port.
    AllowList(Vec<String>),
    /// Only these endpoints of Oxy's own, which the backend knows how to
    /// reach (an address, or the exec stream as the carrier). How an agent
    /// in an environment gets a model without a key entering it.
    Platform(Vec<PlatformEndpoint>),
}

/// An endpoint of Oxy's that an environment may be let reach.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PlatformEndpoint {
    /// The worker's Anthropic-compatible model proxy: a run-scoped token in,
    /// the workspace's own key and spend record behind it
    /// (`internal-docs/isolation-port.md`, "The model proxy").
    ModelProxy,
    /// The platform's Airhouse wire endpoint (Postgres protocol): the one
    /// address and port the workspace's warehouse is served on. Reaching it is
    /// not reaching any other private address.
    Airhouse,
}

impl Network {
    /// Whether a grant of `self` honours a request for `asked` exactly. A
    /// stricter grant is not accepted: an Airway run that asked for the public
    /// internet cannot work with none, and a silent "none" would read as the
    /// source's fault.
    pub fn honours(&self, asked: &Network) -> bool {
        match (self, asked) {
            (Network::AllowList(granted), Network::AllowList(wanted)) => {
                let mut g = granted.clone();
                let mut w = wanted.clone();
                g.sort();
                w.sort();
                g == w
            }
            (Network::Platform(granted), Network::Platform(wanted))
            | (Network::PublicAnd(granted), Network::PublicAnd(wanted)) => {
                let mut g = granted.clone();
                let mut w = wanted.clone();
                g.sort();
                g.dedup();
                w.sort();
                w.dedup();
                g == w
            }
            (a, b) => a == b,
        }
    }
}

/// Who the environment works for: the tenant. Backends label it with this,
/// for audit and quota, and [`crate::Isolation::attach`] hands an environment
/// only to the owner it was acquired for. It never decides access otherwise
/// (the caller already did), and an environment never serves two owners.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Owner {
    /// An org-wide environment (an org's function worker).
    Org(Uuid),
    /// One workspace's work (an Airway run, a decision run, an agent's call).
    Workspace { org: Uuid, workspace: Uuid },
    /// Oxy's own work, for no tenant (a platform probe).
    Platform,
}

/// How strong the boundary is. Ordered: `MicroVm` is stronger than `Process`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    /// A child process on the caller's own kernel. Dev and tests only: the
    /// network intent is advisory and resources are not enforced.
    Process,
    /// A kernel of its own (a microVM, or a hosted sandbox that is one). The
    /// network intent and resources are enforced.
    MicroVm,
}

/// One acquire.
#[derive(Debug, Clone, PartialEq)]
pub struct AcquireRequest {
    pub profile: Profile,
    pub resources: Resources,
    pub network: Network,
    /// How long the environment may live, from acquire: its maximum
    /// lifetime. The backend ends it after this even if nobody releases it,
    /// on its own side (a server-side reaper), so a dead worker leaks nothing.
    pub ttl: Duration,
    /// End it sooner, once no command has run for this long: what lets a chat
    /// thread keep one between turns without holding it for the whole TTL.
    /// Kept on the backend's side like the TTL. `None`: only the TTL.
    pub idle_timeout: Option<Duration>,
    pub owner: Owner,
    /// The weakest boundary the caller accepts.
    pub min_level: Level,
    /// What it is for, for logs and labels: a task kind and id, say. Short and
    /// free of secrets.
    pub purpose: String,
    /// The optional capabilities the work needs; a backend without one
    /// refuses with [`Refused::Capability`].
    pub needs: Capabilities,
}

impl AcquireRequest {
    /// Whether the request is well formed, whatever the backend: a backend
    /// calls this first and returns its refusal ([`Refused::Request`]).
    pub fn validate(&self) -> Result<(), IsolationError> {
        self.check()
            .map_err(|why| IsolationError::refused(Refused::Request, why))
    }

    fn check(&self) -> Result<(), String> {
        self.check_profile()?;
        self.check_times()?;
        let r = &self.resources;
        if r.cpu_millis == 0 || r.memory_mib == 0 {
            return Err("cpu and memory must be above zero".to_string());
        }
        check_network(&self.network)?;
        if self.purpose.len() > 120 {
            return Err("purpose is at most 120 bytes".to_string());
        }
        Ok(())
    }

    fn check_profile(&self) -> Result<(), String> {
        let name = self.profile.as_str();
        if name.is_empty() || !is_label(name) {
            return Err(format!("profile {name:?} is not a lower-case name"));
        }
        Ok(())
    }

    /// The TTL in (0, [`MAX_TTL`]], and an idle timeout, if any, in (0, ttl].
    fn check_times(&self) -> Result<(), String> {
        if self.ttl.is_zero() || self.ttl > MAX_TTL {
            return Err(format!("ttl {:?} is outside (0, {:?}]", self.ttl, MAX_TTL));
        }
        match self.idle_timeout {
            Some(idle) if idle.is_zero() || idle > self.ttl => Err(format!(
                "idle timeout {idle:?} is outside (0, ttl {:?}]",
                self.ttl
            )),
            _ => Ok(()),
        }
    }
}

/// A platform network or an allow-list names at least one endpoint, and an
/// allow-list only lower-case DNS names.
fn check_network(network: &Network) -> Result<(), String> {
    match network {
        Network::Platform(endpoints) if endpoints.is_empty() => {
            Err("a platform network names at least one endpoint".to_string())
        }
        Network::PublicAnd(endpoints) if endpoints.is_empty() => {
            Err("public-and names at least one endpoint; use PublicOnly for none".to_string())
        }
        Network::AllowList(hosts) if hosts.is_empty() => {
            Err("an allow-list names at least one host".to_string())
        }
        Network::AllowList(hosts) => match hosts.iter().find(|h| !is_host(h)) {
            Some(bad) => Err(format!("{bad:?} is not a lower-case DNS name")),
            None => Ok(()),
        },
        _ => Ok(()),
    }
}

/// `[a-z0-9_-]+`, the shape of a profile name.
fn is_label(s: &str) -> bool {
    s.bytes()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
}

/// A lower-case DNS name with at least one dot and no wildcard, port or path.
fn is_host(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 253
        && s.contains('.')
        && s.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        })
}
