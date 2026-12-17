//! What the backend is told: which code interpreter serves each profile, and
//! that interpreter's network mode. The backend trusts this the way the
//! Kubernetes one trusts its pools.
//!
//! A code interpreter's network mode (`SANDBOX`, `PUBLIC`, `VPC`) is not one of
//! the port's network intents, and neither mode enforces one exactly (measured
//! 2026-12-17, `internal-docs/isolation-port.md`, "Amazon Bedrock AgentCore"):
//!
//! - `SANDBOX` reaches S3 and the guest's metadata service, though it has no
//!   public IP egress and no public DNS. It is not [`Network::None`].
//! - `PUBLIC` reaches the public internet and the metadata service. It is not
//!   [`Network::PublicOnly`], whose rule names "no metadata service".
//!
//! So no profile is granted any network intent: every acquire is refused with
//! [`oxy_isolation::Refused::Network`], and the backend fails closed. A profile
//! still names its interpreter's mode, so a refusal says what it would reach.

use std::collections::HashMap;
use std::time::Duration;

use oxy_isolation::{Network, Resources};

/// Environment variable holding the profile list (shared with the other backends).
pub const PROFILES_VAR: &str = "OXY_ISOLATION_PROFILES";

/// A code interpreter's network mode, as it was created.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// `SANDBOX`: no public egress, but S3 and the metadata service.
    Sandbox,
    /// `PUBLIC`: the public internet and the metadata service.
    Public,
}

impl Mode {
    /// The profile word for each mode.
    pub const WORDS: [(&'static str, Mode); 2] =
        [("sandbox", Mode::Sandbox), ("public", Mode::Public)];

    /// The port's network intent this mode enforces exactly: none of them, as
    /// measured, so nothing is granted. A mode that one day does (a `VPC`
    /// interpreter proven to have no route out) maps here, with its proof.
    pub fn enforces(self) -> Option<Network> {
        match self {
            Mode::Sandbox | Mode::Public => None,
        }
    }

    /// What a guest in this mode still reaches that no intent allows.
    pub fn residual(self) -> &'static str {
        match self {
            Mode::Sandbox => "S3 and the metadata service",
            Mode::Public => "the metadata service",
        }
    }
}

/// The longest command run as one `executeCommand` request (the service ends a
/// request after 15 minutes, not adjustable). A command with a longer timeout
/// runs as an asynchronous task (`startCommandExecution`, polled with
/// `getTask`; up to 8 hours).
pub const SYNC_LIMIT: Duration = Duration::from_secs(14 * 60);

/// Why a configuration was refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ConfigError {
    #[error("{0} is not set")]
    Missing(&'static str),
    #[error("invalid isolation profile {entry:?}: {reason}")]
    Profile { entry: String, reason: String },
}

/// One profile: the interpreter that serves it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentCoreProfile {
    /// `codeInterpreterIdentifier`: the id of a custom interpreter, or
    /// `aws.codeinterpreter.v1`.
    pub interpreter: String,
    /// Its network mode.
    pub mode: Mode,
    /// The network intent it enforces, which is what a request may be
    /// granted: [`Mode::enforces`], so none for every profile parsed today.
    pub network: Option<Network>,
    /// What every session has, which no request can change: 2 vCPU, 8 GiB, a
    /// 10 GB disk, and a 4 GiB tmpfs at `/tmp` used as scratch.
    pub resources: Resources,
}

impl AgentCoreProfile {
    fn new(interpreter: &str, mode: Mode) -> Self {
        Self {
            interpreter: interpreter.to_string(),
            mode,
            network: mode.enforces(),
            resources: Resources {
                cpu_millis: 2000,
                memory_mib: 8000,
                scratch_mib: 4000,
            },
        }
    }
}

/// The scratch directory every session has, a directory under the tmpfs at `/tmp`.
pub const SCRATCH_DIR: &str = "/tmp/scratch";

#[derive(Debug, Clone)]
pub struct AgentCoreConfig {
    pub region: Option<String>,
    pub profiles: HashMap<String, AgentCoreProfile>,
}

impl AgentCoreConfig {
    /// From the values of `OXY_ISOLATION_AGENTCORE_REGION` (optional: the
    /// default AWS chain otherwise) and `OXY_ISOLATION_PROFILES`.
    pub fn from_values(region: Option<&str>, profiles: Option<&str>) -> Result<Self, ConfigError> {
        let profiles = profiles
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or(ConfigError::Missing(PROFILES_VAR))?;
        Ok(Self {
            region: region
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(String::from),
            profiles: parse_profiles(profiles)?,
        })
    }
}

/// `name=interpreter:mode[,name=interpreter:mode...]`, where mode is
/// `sandbox` or `public` (see [`Mode`]).
pub fn parse_profiles(spec: &str) -> Result<HashMap<String, AgentCoreProfile>, ConfigError> {
    let mut out = HashMap::new();
    for entry in spec.split(',').map(str::trim).filter(|e| !e.is_empty()) {
        let bad = |reason: &str| ConfigError::Profile {
            entry: entry.to_string(),
            reason: reason.to_string(),
        };
        let (name, rest) = entry
            .split_once('=')
            .ok_or_else(|| bad("expected name=interpreter:mode"))?;
        if !is_profile_name(name) {
            return Err(bad("the profile name is 1-63 of a-z, 0-9, _ and -"));
        }
        let (interpreter, mode) = rest
            .split_once(':')
            .ok_or_else(|| bad("a network mode is required after the interpreter"))?;
        if !is_interpreter(interpreter) {
            return Err(bad("the interpreter is a code interpreter id (not an ARN)"));
        }
        let mode = Mode::WORDS
            .iter()
            .find(|(word, _)| *word == mode)
            .map(|(_, m)| *m)
            .ok_or_else(|| bad("the network mode is sandbox or public"))?;
        let profile = AgentCoreProfile::new(interpreter, mode);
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

fn is_profile_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 63
        && s.bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_' || c == b'-')
}

/// An interpreter id (`name-suffix`, or `aws.codeinterpreter.v1`). Not an ARN:
/// its colons are the profile entry's own separator.
fn is_interpreter(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 100
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_' || c == b'.')
}

#[cfg(test)]
#[path = "config_tests.rs"]
mod tests;
