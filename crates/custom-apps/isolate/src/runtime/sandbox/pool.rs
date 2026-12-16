//! Sandbox children ready to run (stage 4 of
//! `internal-docs/custom-app-function-sandbox.md`): each has been started,
//! has applied its OS sandbox, said `Hello`, and is building its isolate, so
//! a sandboxed run pays for neither `exec` nor the isolate.
//!
//! Lazy: nothing starts until the first sandboxed run asks, so a process with
//! the `fn_sandbox` flag off for every org starts no child. After that a
//! refill task keeps `OXY_FUNCTION_WARM_SANDBOXES` children ready. A run that
//! finds none ready starts one itself.
//!
//! A child that cannot be had is a [`Refusal`]: by default the run falls back
//! to an isolate in this process and the fallback is counted
//! (`oxy.custom_app.sandbox.fallbacks`). With `OXY_FUNCTION_SANDBOX_FAIL_CLOSED`
//! set the run fails instead (shed when the cause is capacity), which is
//! stage 5; it is off by default and stays off until the fallback rate says
//! it can be turned on.

use std::collections::VecDeque;
use std::os::fd::OwnedFd;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use sentry::SentryFutureExt;
use tokio::sync::Notify;

use super::process::{self, ChildCommand, ChildLimits, Process};
use super::wire::{self, Direction, Frame, Hello, PROTOCOL_VERSION};
use oxy_custom_apps_runtime::function_ctx::RuntimeError;

/// How long a new child has to say `Hello`: `exec` of the server binary, the
/// snapshot read and the OS sandbox.
const HELLO_WITHIN: Duration = Duration::from_secs(10);

/// The refill task's pause after a failed start, doubled up to [`MAX_BACKOFF`]
/// while starts keep failing, so a node that cannot start children is not
/// asked to in a loop.
const FIRST_BACKOFF: Duration = Duration::from_millis(500);
const MAX_BACKOFF: Duration = Duration::from_secs(30);

/// A child that said `Hello`, and the parent's end of its socket.
pub(in crate::runtime) struct Child {
    pub(super) process: Process,
    pub(super) stream: std::os::unix::net::UnixStream,
    pub(super) hello: Hello,
}

/// Why a child could not be had, and what the run does about it.
#[derive(Debug)]
pub(in crate::runtime) struct Refusal {
    /// The `oxy.result` / `oxy.reason` label: a closed set.
    reason: &'static str,
    detail: String,
    /// The cause is the node's capacity (`EAGAIN`, `ENOMEM`, `EMFILE`,
    /// `ENFILE`): failing closed sheds the run rather than failing it.
    capacity: bool,
    fail_closed: bool,
}

impl Refusal {
    /// `Ok` when the run should go on in this process (counted as a
    /// fallback); the run's error when the sandbox fails closed.
    pub(in crate::runtime) fn fallback(self) -> Result<(), RuntimeError> {
        if self.fail_closed {
            tracing::warn!(
                target: "oxy.custom_app.sandbox",
                reason = self.reason,
                detail = %self.detail,
                "no sandbox child for a function; failing it closed"
            );
            return Err(match self.capacity {
                true => RuntimeError::Overloaded,
                false => RuntimeError::Internal(format!(
                    "the function's sandbox could not start: {}",
                    self.detail
                )),
            });
        }
        oxy_telemetry::metrics::record::sandbox_fallback(self.reason);
        tracing::warn!(
            target: "oxy.custom_app.sandbox",
            reason = self.reason,
            detail = %self.detail,
            "no sandbox child for a function; running it in-process"
        );
        Ok(())
    }

    /// The label the refusal is counted under.
    #[cfg(test)]
    pub(super) fn reason(&self) -> &'static str {
        self.reason
    }
}

/// Whether an error starting a child is the node running short.
fn is_capacity(error: &std::io::Error) -> bool {
    matches!(
        error.raw_os_error(),
        Some(libc::EAGAIN | libc::ENOMEM | libc::EMFILE | libc::ENFILE)
    )
}

/// How children are started, and the ones ready to run.
pub(in crate::runtime) struct Sandboxes {
    command: Result<ChildCommand, String>,
    limits: ChildLimits,
    warm: usize,
    fail_closed: bool,
    ready: Mutex<VecDeque<Child>>,
    /// Wakes the refill task when a child was taken. Shared, so the task
    /// can wait on it without keeping the pool alive.
    taken: Arc<Notify>,
    refilling: AtomicBool,
}

impl Sandboxes {
    pub(in crate::runtime) fn new(
        command: Result<ChildCommand, String>,
        limits: ChildLimits,
        warm: usize,
        fail_closed: bool,
    ) -> Arc<Self> {
        Arc::new(Self {
            command,
            limits,
            warm,
            fail_closed,
            ready: Mutex::new(VecDeque::new()),
            taken: Arc::new(Notify::new()),
            refilling: AtomicBool::new(false),
        })
    }

    /// The process's children: `oxy function-sandbox`, this process's limits,
    /// sized and failing as the boot config says.
    pub(in crate::runtime) fn global() -> &'static Arc<Sandboxes> {
        static SANDBOXES: OnceLock<Arc<Sandboxes>> = OnceLock::new();
        SANDBOXES.get_or_init(|| {
            let config = &oxy_surface_core::config::BootConfig::current().function_sandbox;
            Sandboxes::new(
                ChildCommand::this_binary().map_err(|e| e.to_string()),
                ChildLimits::of_this_process(),
                config.warm_children,
                config.fail_closed,
            )
        })
    }

    /// A child for one run: a ready one, or one started now. Starts the
    /// refill task the first time.
    pub(in crate::runtime) async fn take(self: &Arc<Self>) -> Result<Child, Refusal> {
        self.start_refilling();
        let ready = self.pop_live();
        self.taken.notify_one();
        match ready {
            Some(child) => Ok(child),
            None => self.spawn_one().await,
        }
    }

    /// The oldest ready child still running; a child that died while it
    /// waited is dropped (its reaper already has it).
    fn pop_live(&self) -> Option<Child> {
        let mut ready = self.ready.lock().ok()?;
        while let Some(child) = ready.pop_front() {
            if !child.process.has_exited() {
                return Some(child);
            }
        }
        None
    }

    fn ready_count(&self) -> usize {
        self.ready.lock().map_or(0, |ready| ready.len())
    }

    fn start_refilling(self: &Arc<Self>) {
        if self.warm == 0 || self.refilling.swap(true, Ordering::AcqRel) {
            return;
        }
        let this = Arc::downgrade(self);
        tokio::spawn(refill(this).bind_hub(sentry::Hub::current()));
    }

    /// Start a child and read its `Hello`. Counted by result.
    async fn spawn_one(&self) -> Result<Child, Refusal> {
        let started = self.start_child().await;
        let label = match &started {
            Ok(_) => "ok",
            Err(refusal) => refusal.reason,
        };
        oxy_telemetry::metrics::record::sandbox_spawn(label);
        started
    }

    async fn start_child(&self) -> Result<Child, Refusal> {
        let refuse = |reason: &'static str, detail: String, capacity: bool| Refusal {
            reason,
            detail,
            capacity,
            fail_closed: self.fail_closed,
        };
        let command = self
            .command
            .clone()
            .map_err(|e| refuse("no_command", e, false))?;
        let (parent_end, child_end) = std::os::unix::net::UnixStream::pair()
            .map_err(|e| refuse("spawn_failed", e.to_string(), is_capacity(&e)))?;
        let process = process::spawn(
            command,
            self.limits,
            OwnedFd::from(child_end),
            process::snapshot_fd(),
        )
        .await
        .map_err(|e| refuse("spawn_failed", e.to_string(), is_capacity(&e)))?;
        match read_hello(parent_end).await {
            Ok((stream, hello)) => {
                oxy_telemetry::metrics::record::sandbox_child(
                    hello.sandbox.seccomp,
                    landlock_label(hello.sandbox.landlock_abi),
                );
                Ok(Child {
                    process,
                    stream,
                    hello,
                })
            }
            Err((reason, detail)) => {
                use super::super::launch::ChildEnd;
                process.kill();
                Err(refuse(reason, detail, false))
            }
        }
    }
}

/// The `oxy.landlock` label: the ABI the child ruled itself with, or `none`.
fn landlock_label(abi: Option<u32>) -> &'static str {
    match abi {
        None => "none",
        Some(1) => "1",
        Some(2) => "2",
        Some(3) => "3",
        Some(4) => "4",
        Some(5) => "5",
        Some(_) => "6+",
    }
}

/// Read a new child's first frame, which must be a `Hello` of this protocol
/// from a child that applied its OS sandbox. Hostile like every frame.
async fn read_hello(
    stream: std::os::unix::net::UnixStream,
) -> Result<(std::os::unix::net::UnixStream, Hello), (&'static str, String)> {
    let io = |e: std::io::Error| ("spawn_failed", e.to_string());
    stream.set_nonblocking(true).map_err(io)?;
    let mut stream = tokio::net::UnixStream::from_std(stream).map_err(io)?;
    let first = tokio::time::timeout(
        HELLO_WITHIN,
        wire::read_frame(&mut stream, Direction::ToParent),
    )
    .await;
    let hello = match first {
        Err(_) => return Err(("no_hello", "the child said nothing in time".into())),
        Ok(Ok(None)) => return Err(("no_hello", "the child exited before its Hello".into())),
        Ok(Err(error)) => return Err(("protocol", error.to_string())),
        Ok(Ok(Some((Frame::Hello(hello), _)))) => hello,
        Ok(Ok(Some(_))) => {
            return Err(("protocol", "the child's first frame was not Hello".into()));
        }
    };
    if hello.protocol != PROTOCOL_VERSION {
        return Err(("protocol", format!("protocol {}", hello.protocol)));
    }
    if !sandbox_is_sufficient(&hello) {
        return Err(("unsandboxed", "the child reports no seccomp filter".into()));
    }
    Ok((stream.into_std().map_err(io)?, hello))
}

/// Whether the child's report is enough to run tenant code in it: on Linux,
/// its seccomp filter (the one required control). Elsewhere no child is
/// sandboxed, and the routing engine never asks for one.
fn sandbox_is_sufficient(hello: &Hello) -> bool {
    !cfg!(target_os = "linux") || hello.sandbox.seccomp
}

/// Keep `warm` children ready while the pool is in use: start one each time
/// one is taken, backing off while starts fail. Ends when the pool is gone.
async fn refill(sandboxes: std::sync::Weak<Sandboxes>) {
    let mut backoff = FIRST_BACKOFF;
    loop {
        let Some(this) = sandboxes.upgrade() else {
            return;
        };
        if this.ready_count() >= this.warm {
            let taken = Arc::clone(&this.taken);
            drop(this);
            taken.notified().await;
            continue;
        }
        match this.spawn_one().await {
            Ok(child) => {
                backoff = FIRST_BACKOFF;
                if let Ok(mut ready) = this.ready.lock() {
                    ready.push_back(child);
                }
            }
            Err(refusal) => {
                tracing::warn!(
                    target: "oxy.custom_app.sandbox",
                    reason = refusal.reason,
                    detail = %refusal.detail,
                    retry_ms = backoff.as_millis() as u64,
                    "could not start a warm sandbox child"
                );
                drop(this);
                tokio::time::sleep(backoff).await;
                backoff = (backoff * 2).min(MAX_BACKOFF);
            }
        }
    }
}

#[cfg(test)]
#[path = "pool_tests.rs"]
mod tests;
