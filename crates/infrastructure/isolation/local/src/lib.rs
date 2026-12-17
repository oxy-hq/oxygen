//! The isolation port's local backend: a child process per command, in a fresh
//! scratch directory per environment.
//!
//! **For dev and tests only.** It gives [`Level::Process`]: the commands run on
//! the caller's own kernel, as the caller's own user. The network intent is
//! advisory (`network_enforced: false`) and resources are not enforced
//! (`resources_enforced: false`); nothing here keeps a program from reading
//! the host's files or reaching the network. A caller that needs a boundary
//! asks for [`Level::MicroVm`] and this backend refuses it. `oxy-server` wires
//! it only when explicitly allowed (`OXY_ISOLATION_ALLOW_LOCAL`).
//!
//! What it does keep, from the port's rules: a request it cannot honour is
//! refused, never weakened; an environment is never reused (every acquire gets
//! a new scratch directory); release, the TTL and a drop each kill every
//! process group the environment started and the scratch is deleted; bytes in,
//! bytes out over pipes; nothing from the server's environment reaches a
//! command (`env_clear`, then a fixed `PATH`, `HOME` and `TMPDIR` in scratch).

//!
//! **Re-attach works within one process only.** The backend keeps a registry
//! of the live environments acquired with `needs.reattach`, in memory, so
//! [`Isolation::attach`] finds them from the same [`LocalIsolation`] and from
//! no other process. That is enough for dev and tests; a deployment that
//! re-attaches across pods needs the Kubernetes backend.
//!
//! Kill, the idle timeout and the TTL all work as the port says: a `Kill`
//! SIGKILLs the command's process group while it is live, and a command's
//! processes end with it (when its leader exits, whatever it left in the
//! background is killed), and one task per
//! environment ends it at the TTL or once it has been idle (no command
//! running, started or ended) for its idle timeout. File operations and
//! `run_code` are the kernel's defaults over `exec` (there is no Python
//! interpreter session here, so `run_code` is refused).

mod env;

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use oxy_isolation::{
    AcquireRequest, BackendInfo, Capabilities, Grant, IsolatedEnv, Isolation, IsolationError,
    Level, Network, Owner, Profile, Refused, Resources,
};

use env::Registry;

pub use env::LocalEnv;

/// What the backend serves.
#[derive(Debug, Clone, Default)]
pub struct LocalConfig {
    pub profiles: HashMap<String, LocalProfile>,
}

/// One profile: the most a request for it may ask for.
#[derive(Debug, Clone, Copy)]
pub struct LocalProfile {
    pub resources: Resources,
}

impl LocalConfig {
    /// `probe` and `agent_code`, 2 CPUs, 2 GiB and 512 MiB of scratch each.
    pub fn with_defaults() -> Self {
        let profile = LocalProfile {
            resources: Resources {
                cpu_millis: 2000,
                memory_mib: 2048,
                scratch_mib: 512,
            },
        };
        Self {
            profiles: [Profile::PROBE, Profile::AGENT_CODE]
                .into_iter()
                .map(|name| (name.to_string(), profile))
                .collect(),
        }
    }
}

/// The local backend.
pub struct LocalIsolation {
    config: LocalConfig,
    counter: AtomicU64,
    /// Live environments acquired with `needs.reattach`, by id. An
    /// environment removes itself when it ends.
    registry: Arc<Registry>,
}

impl std::fmt::Debug for LocalIsolation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LocalIsolation")
            .field("config", &self.config)
            .finish_non_exhaustive()
    }
}

/// What this backend can do: live stdin and re-attach (in process); no
/// interpreter sessions.
const CAPABILITIES: Capabilities = Capabilities {
    stream_stdin: true,
    reattach: true,
    run_code: false,
};

impl LocalIsolation {
    pub fn new(config: LocalConfig) -> Self {
        Self {
            config,
            counter: AtomicU64::new(0),
            registry: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    /// Why `request` cannot be served here, if it cannot.
    fn refusal(&self, request: &AcquireRequest) -> Result<(), IsolationError> {
        request.validate()?;
        if request.min_level > Level::Process {
            return Err(IsolationError::refused(
                Refused::Level,
                format!(
                    "the local backend gives {:?} at most, asked for at least {:?}",
                    Level::Process,
                    request.min_level
                ),
            ));
        }
        if matches!(
            request.network,
            Network::Platform(_) | Network::PublicAnd(_)
        ) {
            return Err(IsolationError::refused(
                Refused::Network,
                "the local backend reaches no platform endpoint: it has no firewall to name one",
            ));
        }
        let Some(profile) = self.config.profiles.get(request.profile.as_str()) else {
            return Err(IsolationError::refused(
                Refused::Profile,
                format!("no local profile named {:?}", request.profile.as_str()),
            ));
        };
        if !profile.resources.covers(&request.resources) {
            return Err(IsolationError::refused(
                Refused::Resources,
                format!(
                    "profile {:?} has {:?}, asked for {:?}",
                    request.profile.as_str(),
                    profile.resources,
                    request.resources
                ),
            ));
        }
        CAPABILITIES.covers(&request.needs).map_err(|missing| {
            IsolationError::refused(
                Refused::Capability,
                format!("the local backend has no {missing}"),
            )
        })
    }

    /// `acquire`, with the concrete handle.
    async fn acquire_env(&self, request: AcquireRequest) -> Result<LocalEnv, IsolationError> {
        self.refusal(&request)?;
        let scratch = tempfile::Builder::new()
            .prefix("oxy-isolation-")
            .tempdir()
            .map_err(|e| IsolationError::Backend(format!("cannot create scratch: {e}")))?;
        // Canonical, so the path a program sees is the one the grant states
        // (on macOS the temp dir is under a symlink).
        let scratch_dir = scratch
            .path()
            .canonicalize()
            .map_err(|e| IsolationError::Backend(format!("cannot resolve scratch: {e}")))?
            .to_string_lossy()
            .into_owned();
        let grant = Grant {
            level: Level::Process,
            network: request.network.clone(),
            network_enforced: false,
            resources: request.resources,
            resources_enforced: false,
            ttl: request.ttl,
            idle_timeout: request.idle_timeout,
            capabilities: Capabilities {
                reattach: request.needs.reattach,
                ..CAPABILITIES
            },
            scratch_dir: Some(scratch_dir),
        };
        let n = self.counter.fetch_add(1, Ordering::Relaxed);
        let id = format!("local-{n}-{}", std::process::id());
        tracing::debug!(%id, purpose = %request.purpose, "local isolated environment acquired");
        let owner = request.needs.reattach.then_some(request.owner);
        Ok(LocalEnv::start(id, grant, scratch, &self.registry, owner))
    }
}

#[async_trait]
impl Isolation for LocalIsolation {
    fn backend(&self) -> BackendInfo {
        BackendInfo {
            name: "local",
            level: Level::Process,
            capabilities: CAPABILITIES,
        }
    }

    async fn acquire(
        &self,
        request: AcquireRequest,
    ) -> Result<Box<dyn IsolatedEnv>, IsolationError> {
        Ok(Box::new(self.acquire_env(request).await?))
    }

    async fn attach(
        &self,
        id: &str,
        owner: &Owner,
    ) -> Result<Box<dyn IsolatedEnv>, IsolationError> {
        // One answer for an unknown id, another owner's, and an ended one.
        let gone = || IsolationError::Gone(format!("no live local environment {id}"));
        let registry = self.registry.lock().unwrap_or_else(|p| p.into_inner());
        let entry = registry.get(id).ok_or_else(gone)?;
        if entry.owner != *owner || entry.shared.has_ended() {
            return Err(gone());
        }
        Ok(Box::new(LocalEnv::attached(
            id.to_string(),
            entry.grant.clone(),
            Arc::clone(&entry.shared),
        )))
    }
}

#[cfg(test)]
mod tests;
