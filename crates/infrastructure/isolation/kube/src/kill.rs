//! The kill switch of one exec. A dropped exec websocket does not stop the
//! process in the pod, so the pod is told: a second exec kills every process
//! whose environment holds this exec's marker (`ISOLATION_EXEC_ID=<uuid>`,
//! set through `env` by [`crate::exec::wrap_argv`]), the command and what it
//! started alike.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use tokio::sync::watch;

use crate::exec::{EXEC_MARKER, Target};

/// Twice, to catch a process forked between the scan and the kill. Busybox
/// only (`tr`, `grep`, `kill`, the shell); the marker is `$1`, never part of
/// the script, so it cannot be injected and the script's own environment does
/// not hold it.
pub const KILL_SCRIPT: &str = r#"for round in 1 2; do for p in /proc/[0-9]*; do tr '\0' '\n' < "$p/environ" 2>/dev/null | grep -qx "ISOLATION_EXEC_ID=$1" && kill -KILL "${p#/proc/}"; done; done"#;

/// The kill exec's own backstop, should it hang.
const KILL_EXEC_SECS: u64 = 30;
/// How long the client waits for the kill exec's status: the backstop plus slack.
const KILL_EXEC_WAIT: Duration = Duration::from_secs(KILL_EXEC_SECS + 10);

/// The argv of the kill exec for `exec_id`.
pub fn kill_argv(exec_id: &str) -> Vec<String> {
    debug_assert!(KILL_SCRIPT.contains(EXEC_MARKER));
    [
        "timeout",
        "-s",
        "KILL",
        &KILL_EXEC_SECS.to_string(),
        "sh",
        "-c",
        KILL_SCRIPT,
        "sh",
        exec_id,
    ]
    .map(String::from)
    .to_vec()
}

pub struct KillSwitch {
    target: Target,
    exec_id: String,
    requested: AtomicBool,
    ended: AtomicBool,
    done: watch::Sender<bool>,
}

impl KillSwitch {
    pub fn new(target: Target, exec_id: String) -> Arc<Self> {
        Arc::new(Self {
            target,
            exec_id,
            requested: AtomicBool::new(false),
            ended: AtomicBool::new(false),
            done: watch::channel(false).0,
        })
    }

    /// Start the kill, once. Does nothing after the command ended. Best effort:
    /// a failure is logged, and the in-pod `timeout` is the backstop.
    pub fn request(self: &Arc<Self>) {
        if self.ended.load(Ordering::SeqCst) || self.requested.swap(true, Ordering::SeqCst) {
            return;
        }
        let Ok(handle) = tokio::runtime::Handle::try_current() else {
            tracing::warn!(exec = %self.exec_id, "no runtime to kill a command on; its timeout will end it");
            self.done.send_replace(true);
            return;
        };
        let this = Arc::clone(self);
        handle.spawn(async move {
            this.run_kill().await;
            this.done.send_replace(true);
        });
    }

    pub fn requested(&self) -> bool {
        self.requested.load(Ordering::SeqCst)
    }

    /// The command has ended; a later `request` does nothing.
    pub fn mark_ended(&self) {
        self.ended.store(true, Ordering::SeqCst);
    }

    /// Resolves once a requested kill exec has finished (or failed).
    pub async fn wait_done(&self) {
        let mut rx = self.done.subscribe();
        let _ = rx.wait_for(|d| *d).await;
    }

    async fn run_kill(&self) {
        let params = kube::api::AttachParams::default()
            .container(&self.target.container)
            .stdin(false)
            .stdout(true)
            .stderr(true)
            .tty(false);
        let mut attached = match self
            .target
            .pods
            .exec(&self.target.pod, kill_argv(&self.exec_id), &params)
            .await
        {
            Ok(attached) => attached,
            Err(e) => {
                tracing::warn!(exec = %self.exec_id, error = %e, "could not start the kill exec; the command's timeout will end it");
                return;
            }
        };
        // The script's own exit code means nothing (its last test usually
        // fails), so only the stream's end is waited for.
        if let Some(status) = attached.take_status() {
            if tokio::time::timeout(KILL_EXEC_WAIT, status).await.is_err() {
                tracing::warn!(exec = %self.exec_id, "the kill exec did not finish in time");
            }
        }
    }
}

#[cfg(test)]
#[path = "kill_tests.rs"]
mod tests;
