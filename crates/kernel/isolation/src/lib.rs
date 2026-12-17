//! The isolation port: run a program somewhere it cannot reach Oxy.
//!
//! A caller asks for an **isolated environment** for a [`Profile`], with
//! [`Resources`], a [`Network`] intent, a time to live and an [`Owner`]; runs
//! commands in it over a byte stream ([`IsolatedEnv::exec`]); and releases it.
//! Nothing here names the technology behind it. Today that is a Kubernetes
//! Agent Sandbox claim on AWS Nitro Sandboxes (a Firecracker microVM per pod,
//! `oxy-isolation-kube`) or a child process for dev and tests
//! (`oxy-isolation-local`). A hosted provider or another isolation runtime is a
//! third crate that implements the same two traits and passes the same
//! contract suite (`oxy-isolation-contract`); no caller changes.
//!
//! **Not a custom-app sandbox.** In the product, "sandbox" means a
//! `dev-<handle>` environment branch of a custom app. This port is about
//! compute, so it says *isolated environment* and never *sandbox*.
//!
//! # The callers it is shaped for
//!
//! Design: `internal-docs/isolation-port.md`. Only the first is
//! built.
//!
//! | Caller | Profile | Network | Lifetime | Calls per environment |
//! | --- | --- | --- | --- | --- |
//! | The isolation probe (`isolation_probe` task) | `probe` | none | minutes | a few |
//! | Airway runs | `airway` | public only | minutes to hours | one long exec |
//! | Decision runs | `decision` | none | minutes | one long exec |
//! | Oxy Functions | `function` | none | long-lived, per org | many |
//! | Agents' code tools (ask mode, schedules) | `agent_code` | none or an allow-list | seconds | a few |
//!
//! # The rules every backend keeps
//!
//! The contract suite checks each of them.
//!
//! 1. **Refuse rather than weaken.** A backend that cannot give what a request
//!    asks for (the isolation [`Level`], the network intent at
//!    [`Level::MicroVm`], the resources, the TTL, the profile) answers
//!    [`IsolationError::Unsupported`]. It never grants less and says nothing.
//!    What was granted is on [`IsolatedEnv::grant`], and
//!    [`Grant::satisfies`] is how a caller (and the suite) checks it.
//! 2. **Network is enforced at [`Level::MicroVm`], advisory at
//!    [`Level::Process`].** A process backend cannot hold a network rule, so it
//!    reports `network_enforced: false`; a caller that needs the rule asks for
//!    [`Level::MicroVm`] and gets it or a refusal.
//! 3. **Never reused.** An environment belongs to one acquire (and the same
//!    owner's re-attaches to it). Files, processes
//!    and memory do not carry over to another acquire, of the same owner or any
//!    other.
//! 4. **Released, always.** [`IsolatedEnv::release`] ends it and every process
//!    in it. Dropping one unreleased releases it best effort (unless it is
//!    re-attachable), and the idle timeout and TTL are backstops the backend
//!    enforces on its own side, so a worker that dies mid-run leaks nothing
//!    past them.
//! 5. **Bytes on the hot path, files off it.** A command gets stdin, stdout,
//!    stderr, an exit status and a [`Kill`]. Disk writes inside a microVM are
//!    slow (about 3 MB/s measured on oxy-ci), so inputs go in over stdin into
//!    the environment's memory-backed scratch, and programs that talk to their
//!    parent (the Airway runner, the function worker) speak frames over stdin
//!    and stdout. [`IsolatedEnv::put_file`], [`IsolatedEnv::get_file`] and
//!    [`IsolatedEnv::list`] are for result sets in and exports out, capped
//!    ([`MAX_FILE_BYTES`]) and confined to scratch; what a program hands back
//!    goes under [`Grant::output_dir`].
//! 6. **No secrets in argv or env, no ambient credentials.** Argv and env can
//!    be read by anything else in the environment and may be logged by the
//!    backend; a secret goes over stdin. Nothing in the environment carries a
//!    cloud or cluster identity of Oxy's.
//! 7. **One owner, and re-attach only by it.** An environment's id can be
//!    stored and handed to [`Isolation::attach`] from another process, where
//!    the backend has [`Capabilities::reattach`]; only the [`Owner`] it was
//!    acquired for gets it back, and anyone else gets
//!    [`IsolationError::Gone`], as if it did not exist.
//! 8. **Refusals are typed, and there is no fallback.** Every error names
//!    what to do: [`IsolationError::NotConfigured`], a retryable
//!    [`IsolationError::Capacity`], or a [`Refused`] kind. Nothing here runs
//!    the work in the caller's process instead.
//!
//! Every port `oxy-server` installs is wrapped in [`Metered`], which reports
//! each acquire, refusal, exec and release to a [`UsageSink`].

mod capability;
mod error;
pub mod files;
mod grant;
pub mod io;
mod process;
mod request;
mod unconfigured;
mod usage;

use std::time::Duration;

use async_trait::async_trait;

pub use capability::{Capabilities, CodeRun, Language};
pub use error::{IsolationError, Refusal, Refused};
pub use files::{FileEntry, MAX_FILE_BYTES, OUTPUT_DIR};
pub use grant::{BackendInfo, Grant};
pub use process::{Command, ExitStatus, IsolatedProcess, Kill};
pub use request::{
    AcquireRequest, Level, MAX_TTL, Network, Owner, PlatformEndpoint, Profile, Resources,
};
pub use unconfigured::UnconfiguredIsolation;
pub use usage::{Metered, UsageEvent, UsageSink};
/// Re-exported so a caller can build an [`Owner`] without naming `uuid`.
pub use uuid::Uuid;

/// The port. One per process, built by `oxy-server` and handed to whatever
/// runs isolated work as a required `Arc<dyn Isolation>`: a process with no
/// backend gets [`UnconfiguredIsolation`], which refuses every acquire.
#[async_trait]
pub trait Isolation: Send + Sync {
    /// Which backend this is and the strongest [`Level`] it can give, for logs,
    /// timings and the contract suite. Never used to decide access.
    fn backend(&self) -> BackendInfo;

    /// A fresh environment for `request`, ready for [`IsolatedEnv::exec`], or
    /// why not. A backend that draws from a warm pool may wait for one up to a
    /// bound of its own and then answers [`IsolationError::Capacity`], which is
    /// retryable.
    async fn acquire(
        &self,
        request: AcquireRequest,
    ) -> Result<Box<dyn IsolatedEnv>, IsolationError>;

    /// The environment `id` names ([`IsolatedEnv::id`], stored by a caller),
    /// from a process that may not be the one that acquired it, if it is
    /// still alive and `owner` is who it was acquired for. Anyone else, and
    /// an environment that has ended, gets [`IsolationError::Gone`]. A backend
    /// without [`Capabilities::reattach`] refuses.
    async fn attach(
        &self,
        id: &str,
        owner: &Owner,
    ) -> Result<Box<dyn IsolatedEnv>, IsolationError> {
        let _ = (id, owner);
        Err(IsolationError::refused(
            Refused::Capability,
            format!("the {} backend cannot re-attach", self.backend().name),
        ))
    }
}

/// One acquired environment.
#[async_trait]
pub trait IsolatedEnv: Send + Sync {
    /// The backend's id for it (a claim name, a provider's session id): what
    /// a caller stores to [`Isolation::attach`] later, and what logs name.
    /// Never parsed outside the backend.
    fn id(&self) -> &str;

    /// What was actually granted.
    fn grant(&self) -> &Grant;

    /// Start `command`. The returned process's streams must be drained by the
    /// caller while it runs: a backend may apply back-pressure. A running
    /// command is use: the idle timeout does not end an environment under one.
    async fn exec(&self, command: Command) -> Result<IsolatedProcess, IsolationError>;

    /// Write `bytes` to `path` inside scratch, creating its directories.
    /// Refused past [`MAX_FILE_BYTES`] or outside scratch. The default runs
    /// `sh` over [`IsolatedEnv::exec`]; a backend with a native file API
    /// overrides it.
    async fn put_file(&self, path: &str, bytes: &[u8]) -> Result<(), IsolationError> {
        files::put_file_over_exec(self, path, bytes).await
    }

    /// The file at `path` inside scratch, refused with [`Refused::Limit`] if
    /// it is larger than `max_bytes` (itself capped at [`MAX_FILE_BYTES`]).
    async fn get_file(&self, path: &str, max_bytes: u64) -> Result<Vec<u8>, IsolationError> {
        files::get_file_over_exec(self, path, max_bytes).await
    }

    /// The entries of the directory `dir` inside scratch, sorted by name.
    async fn list(&self, dir: &str) -> Result<Vec<FileEntry>, IsolationError> {
        files::list_over_exec(self, dir).await
    }

    /// Run `code` in a `language` interpreter that keeps its state between
    /// calls in this environment (variables, imports, loaded frames). Where
    /// the backend has [`Capabilities::run_code`]; refused otherwise.
    async fn run_code(
        &self,
        language: Language,
        code: &str,
        timeout: Duration,
    ) -> Result<CodeRun, IsolationError> {
        let _ = (code, timeout);
        Err(IsolationError::refused(
            Refused::Capability,
            format!("this environment cannot run {language} code"),
        ))
    }

    /// End the environment and everything running in it. Idempotent on the
    /// backend's side: a release of one the TTL or idle timeout already ended
    /// is `Ok`. Dropping a handle without releasing ends the environment best
    /// effort, unless it was acquired re-attachable
    /// ([`Capabilities::reattach`]): then only release, the idle timeout or
    /// the TTL end it.
    async fn release(self: Box<Self>) -> Result<(), IsolationError>;
}

#[cfg(test)]
mod io_tests;
#[cfg(test)]
mod request_tests;
