//! The isolation port's Amazon Bedrock AgentCore Code Interpreter backend
//! (a trial, 2026-12-17): one Code Interpreter **session** per environment,
//! commands over `InvokeCodeInterpreter`'s `executeCommand`.
//!
//! What the service is (documented, then measured: `internal-docs/isolation-port.md`,
//! "Amazon Bedrock AgentCore"): each session is a dedicated microVM (guest
//! kernel `6.1.x-amzn2023.aarch64.microvm`, 2 vCPU, 8 GiB, 10 GB disk), started
//! in about a second, on a timeout of 1 s to 8 h that the service enforces.
//!
//! What it cannot do, so this backend refuses or reports honestly:
//!
//! - **No live stdin.** A command takes its whole input before it starts (it
//!   starts when its stdin is closed or dropped) and returns its output when
//!   it ends: `stream_stdin: false`. Frame callers
//!   (Airway, decision runs, functions) stay on Kubernetes.
//! - **No idle timeout.** A session ends on its timeout only: an idle timeout
//!   is refused with [`oxy_isolation::Refused::Ttl`].
//! - **No network intent at all.** Its network modes are `SANDBOX`, `PUBLIC`
//!   and `VPC`. `SANDBOX` still reaches S3 and the metadata service, `PUBLIC`
//!   the metadata service (see [`config`]), so neither is `None` or
//!   `PublicOnly`, and neither has an allow-list or the model proxy. Every
//!   acquire is refused with [`oxy_isolation::Refused::Network`]: a trial
//!   backend that fails closed.
//! - **A request lasts 15 minutes at most**, so a command with a longer timeout
//!   runs as an asynchronous task and is polled (up to the session's own timeout).
//!
//! Nothing here creates a code interpreter or an IAM role: that is
//! infrastructure. The process's AWS identity needs
//! `bedrock-agentcore:StartCodeInterpreterSession`, `InvokeCodeInterpreter`,
//! `StopCodeInterpreterSession` and `GetCodeInterpreterSession` on the
//! interpreters it serves.

mod config;
mod env;
mod plane;
mod run;
mod script;
mod sdk;
mod stdin;

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use oxy_isolation::{
    AcquireRequest, BackendInfo, Capabilities, Grant, IsolatedEnv, Isolation, IsolationError,
    Level, Network, Owner, Refused,
};
use tokio::sync::watch;
use tokio::time::Instant;

use crate::env::AgentCoreEnv;
use crate::plane::{Plane, PlaneError};
use crate::run::Session;

pub use config::{AgentCoreConfig, AgentCoreProfile, ConfigError, Mode, parse_profiles};
pub use plane::{SessionInfo, ToolOutput};
pub use sdk::SdkPlane;

/// What this backend has beyond the core.
pub const CAPABILITIES: Capabilities = Capabilities {
    stream_stdin: false,
    reattach: true,
    run_code: true,
};

/// The longest session timeout the service takes, in seconds (8 hours).
const MAX_SESSION_SECS: u64 = 8 * 60 * 60;

pub struct AgentCoreIsolation {
    config: AgentCoreConfig,
    plane: Arc<dyn Plane>,
}

impl AgentCoreIsolation {
    /// Over the real service; the client is built on the first call.
    pub fn new(config: AgentCoreConfig) -> Self {
        let plane = Arc::new(SdkPlane::new(config.region.clone()));
        Self { config, plane }
    }

    /// Over any [`Plane`] (tests).
    pub fn with_plane(config: AgentCoreConfig, plane: Arc<dyn Plane>) -> Self {
        Self { config, plane }
    }

    fn session(&self, interpreter: &str, id: &str, remaining: Duration) -> Arc<Session> {
        Arc::new(Session {
            plane: Arc::clone(&self.plane),
            interpreter: interpreter.to_string(),
            id: id.to_string(),
            released: watch::channel(false).0,
            expires: Instant::now() + remaining,
        })
    }
}

/// The environment id: where the session is, and which it is. Only this
/// backend reads it back.
fn env_id(interpreter: &str, session: &str) -> String {
    format!("{interpreter}/{session}")
}

fn split_env_id(id: &str) -> Option<(&str, &str)> {
    id.split_once('/')
        .filter(|(i, s)| !i.is_empty() && !s.is_empty())
}

/// The session's name, which carries its owner (up to 100 bytes, returned by
/// `GetCodeInterpreterSession`): what re-attach checks.
pub(crate) fn owner_name(owner: &Owner) -> String {
    match owner {
        Owner::Platform => "oxy platform".to_string(),
        Owner::Org(org) => format!("oxy org {org}"),
        Owner::Workspace { org, workspace } => format!("oxy ws {org} {workspace}"),
    }
}

/// Refuse everything this backend cannot give, before any call. Returns the
/// profile that serves the request and the session timeout in seconds.
pub(crate) fn check_request<'a>(
    config: &'a AgentCoreConfig,
    request: &AcquireRequest,
) -> Result<(&'a AgentCoreProfile, Network, u64), IsolationError> {
    request.validate()?;
    if let Err(missing) = CAPABILITIES.covers(&request.needs) {
        return Err(IsolationError::refused(
            Refused::Capability,
            format!("the agentcore backend has no {missing}"),
        ));
    }
    let name = request.profile.as_str();
    let profile = config.profiles.get(name).ok_or_else(|| {
        IsolationError::refused(
            Refused::Profile,
            format!("no profile {name:?} is configured"),
        )
    })?;
    let network = match &profile.network {
        Some(n) if n.honours(&request.network) => n.clone(),
        Some(n) => {
            return Err(IsolationError::refused(
                Refused::Network,
                format!(
                    "profile {name:?} gives network {n:?}, asked for {:?}",
                    request.network
                ),
            ));
        }
        None => {
            return Err(IsolationError::refused(
                Refused::Network,
                format!(
                    "profile {name:?} is a {:?} code interpreter, which still reaches {}: \
                     it enforces no network intent, so {:?} is refused",
                    profile.mode,
                    profile.mode.residual(),
                    request.network
                ),
            ));
        }
    };
    if !profile.resources.covers(&request.resources) {
        return Err(IsolationError::refused(
            Refused::Resources,
            format!(
                "a session has {:?}, asked for {:?}",
                profile.resources, request.resources
            ),
        ));
    }
    if request.idle_timeout.is_some() {
        return Err(IsolationError::refused(
            Refused::Ttl,
            "a code interpreter session ends on its timeout only: it has no idle timeout",
        ));
    }
    let secs = request.ttl.as_secs();
    if secs == 0 || secs > MAX_SESSION_SECS || request.ttl.subsec_nanos() != 0 {
        return Err(IsolationError::refused(
            Refused::Ttl,
            format!(
                "a session timeout is a whole number of seconds from 1 to {MAX_SESSION_SECS}, asked for {:?}",
                request.ttl
            ),
        ));
    }
    Ok((profile, network, secs))
}

fn grant_for(profile: &AgentCoreProfile, network: Network, ttl: Duration) -> Grant {
    Grant {
        level: Level::MicroVm,
        network,
        network_enforced: true,
        resources: profile.resources,
        resources_enforced: true,
        ttl,
        idle_timeout: None,
        capabilities: CAPABILITIES,
        scratch_dir: Some(config::SCRATCH_DIR.to_string()),
    }
}

#[async_trait]
impl Isolation for AgentCoreIsolation {
    fn backend(&self) -> BackendInfo {
        BackendInfo {
            name: "agentcore",
            level: Level::MicroVm,
            capabilities: CAPABILITIES,
        }
    }

    async fn acquire(
        &self,
        request: AcquireRequest,
    ) -> Result<Box<dyn IsolatedEnv>, IsolationError> {
        let (profile, network, secs) = check_request(&self.config, &request)?;
        let session_id = self
            .plane
            .start(
                &profile.interpreter,
                &owner_name(&request.owner),
                secs as i32,
            )
            .await
            .map_err(|e| match e {
                PlaneError::Throttled(m) => IsolationError::Capacity(m),
                PlaneError::NotFound(m) | PlaneError::Other(m) => IsolationError::Backend(m),
            })?;
        let ttl = Duration::from_secs(secs);
        Ok(Box::new(AgentCoreEnv {
            id: env_id(&profile.interpreter, &session_id),
            grant: grant_for(profile, network, ttl),
            session: self.session(&profile.interpreter, &session_id, ttl),
            reattachable: request.needs.reattach,
            stopped: false,
        }))
    }

    async fn attach(
        &self,
        id: &str,
        owner: &Owner,
    ) -> Result<Box<dyn IsolatedEnv>, IsolationError> {
        let gone = || IsolationError::Gone("no such isolated environment".to_string());
        let (interpreter, session_id) = split_env_id(id).ok_or_else(gone)?;
        let mut profiles: Vec<_> = self.config.profiles.iter().collect();
        profiles.sort_by_key(|(name, _)| name.as_str());
        let profile = profiles
            .into_iter()
            .map(|(_, p)| p)
            .find(|p| p.interpreter == interpreter)
            .ok_or_else(gone)?;
        // A session started before every intent was refused is not handed
        // back with a network its interpreter does not enforce.
        let network = profile.network.clone().ok_or_else(|| {
            IsolationError::refused(
                Refused::Network,
                format!(
                    "a {:?} code interpreter still reaches {}: it enforces no network intent",
                    profile.mode,
                    profile.mode.residual()
                ),
            )
        })?;
        let info = match self.plane.describe(interpreter, session_id).await {
            Ok(info) => info,
            Err(PlaneError::NotFound(_)) => return Err(gone()),
            Err(e) => return Err(run::plane_error(e)),
        };
        let now = chrono::Utc::now().timestamp();
        let remaining = info.created_at_unix + info.timeout_secs - now;
        if !info.ready || info.name != owner_name(owner) || remaining <= 0 {
            return Err(gone());
        }
        let ttl = Duration::from_secs(info.timeout_secs.max(0) as u64);
        Ok(Box::new(AgentCoreEnv {
            id: id.to_string(),
            grant: grant_for(profile, network, ttl),
            session: self.session(
                interpreter,
                session_id,
                Duration::from_secs(remaining as u64),
            ),
            reattachable: true,
            stopped: false,
        }))
    }
}

#[cfg(test)]
mod lib_tests;
