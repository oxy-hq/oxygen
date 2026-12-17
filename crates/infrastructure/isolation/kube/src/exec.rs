//! Running a command over the API server's exec endpoint.

use std::sync::Arc;
use std::time::Duration;

use futures::FutureExt;
use k8s_openapi::api::core::v1::Pod;
use k8s_openapi::apimachinery::pkg::apis::meta::v1::Status;
use kube::api::{Api, AttachParams};
use oxy_isolation::{Command, ExitStatus, IsolatedProcess, IsolationError, Kill, Refused};
use tokio::sync::watch;

use crate::idle::ExecGuard;
use crate::kill::KillSwitch;

/// The variable that names one exec inside the pod, so a kill can find the
/// command and everything it started. Not `OXY_*`: the contract refuses those
/// inside the environment.
pub const EXEC_MARKER: &str = "ISOLATION_EXEC_ID";
/// How long past the command's timeout the in-pod `timeout` waits: the client
/// deadline fires first, kills by marker and reports `TimedOut`; this one is
/// the backstop that kills the process if the client is gone.
const IN_POD_GRACE_SECS: u64 = 5;
/// How long after a finished kill exec the exit waits for the status.
const KILL_SETTLE: Duration = Duration::from_secs(5);
/// Pipe buffer per stream between the websocket task and the caller.
const PIPE_BUF: usize = 64 * 1024;

/// Where a command runs.
#[derive(Clone)]
pub struct Target {
    pub pods: Api<Pod>,
    pub pod: String,
    pub container: String,
}

/// The rest of what one exec needs.
pub struct Run {
    pub argv: Vec<String>,
    pub timeout: Duration,
    pub exec_id: String,
    /// Turns `true` when the environment is released.
    pub released: watch::Receiver<bool>,
    /// Held until the command ends: the idle clock counts it as use.
    pub guard: Option<ExecGuard>,
}

/// `timeout -s KILL <secs> env ISOLATION_EXEC_ID=<id> [K=V...] argv...`, or
/// why the command cannot be run this way.
pub fn wrap_argv(command: &Command, exec_id: &str) -> Result<Vec<String>, IsolationError> {
    command.validate()?;
    let refuse = |why: String| IsolationError::refused(Refused::Request, why);
    let program = &command.argv[0];
    if program.starts_with('-') {
        return Err(refuse(format!("{program:?} looks like an option")));
    }
    if program.contains('=') {
        return Err(refuse("argv[0] cannot contain '='".to_string()));
    }
    if command.env.iter().any(|(k, _)| k == EXEC_MARKER) {
        return Err(refuse(format!("{EXEC_MARKER} is reserved")));
    }
    let secs = command.timeout.as_secs()
        + u64::from(command.timeout.subsec_nanos() > 0)
        + IN_POD_GRACE_SECS;
    let mut argv = vec![
        "timeout".to_string(),
        "-s".into(),
        "KILL".into(),
        secs.to_string(),
        "env".into(),
        format!("{EXEC_MARKER}={exec_id}"),
    ];
    argv.extend(command.env.iter().map(|(k, v)| format!("{k}={v}")));
    argv.extend(command.argv.iter().cloned());
    Ok(argv)
}

/// The exec stream's final `Status` as an exit status.
pub fn map_status(status: &Status) -> Result<ExitStatus, IsolationError> {
    if status.status.as_deref() == Some("Success") {
        return Ok(ExitStatus::Exited(0));
    }
    if status.reason.as_deref() == Some("NonZeroExitCode") {
        let code = status
            .details
            .as_ref()
            .and_then(|d| d.causes.as_ref())
            .and_then(|cs| cs.iter().find(|c| c.reason.as_deref() == Some("ExitCode")))
            .and_then(|c| c.message.as_deref())
            .and_then(|m| m.trim().parse::<i32>().ok());
        return code.map(ExitStatus::Exited).ok_or_else(|| {
            IsolationError::Backend("a non-zero exit with no exit code".to_string())
        });
    }
    Err(IsolationError::Backend(format!(
        "exec failed: {}",
        status.message.as_deref().unwrap_or("no message")
    )))
}

/// The exit once the stream's status (or its end) is known. After a kill the
/// command ended by it, unless it had exited cleanly first.
pub fn resolve_exit(status: Option<&Status>, killed: bool) -> Result<ExitStatus, IsolationError> {
    let killed_exit = ExitStatus::Killed { signal: Some(9) };
    match status {
        Some(s) => match map_status(s) {
            Ok(ExitStatus::Exited(0)) => Ok(ExitStatus::Exited(0)),
            _ if killed => Ok(killed_exit),
            other => other,
        },
        None if killed => Ok(killed_exit),
        None => Err(IsolationError::Gone(
            "the exec stream ended with no exit status".to_string(),
        )),
    }
}

/// Start `run.argv` (from [`wrap_argv`]) in `target`.
pub async fn start_argv(target: &Target, run: Run) -> Result<IsolatedProcess, kube::Error> {
    let params = AttachParams::default()
        .container(&target.container)
        .stdin(true)
        .stdout(true)
        .stderr(true)
        .tty(false)
        .max_stdin_buf_size(PIPE_BUF)
        .max_stdout_buf_size(PIPE_BUF)
        .max_stderr_buf_size(PIPE_BUF);
    let mut attached = target
        .pods
        .exec(&target.pod, run.argv.clone(), &params)
        .await?;
    let missing = || kube::Error::Service("exec returned no stream".to_string().into());
    let stdin = attached.stdin().ok_or_else(missing)?;
    let stdout = attached.stdout().ok_or_else(missing)?;
    let stderr = attached.stderr().ok_or_else(missing)?;
    let status = attached.take_status().ok_or_else(missing)?;
    let switch = KillSwitch::new(target.clone(), run.exec_id);
    let kill = {
        let switch = Arc::clone(&switch);
        Kill::new(move || switch.request())
    };
    let exit = finish(
        Held {
            _attached: attached,
            _guard: run.guard,
        },
        status,
        run.timeout,
        run.released,
        switch,
    )
    .boxed();
    Ok(IsolatedProcess {
        stdin: Box::pin(stdin),
        stdout: Box::pin(stdout),
        stderr: Box::pin(stderr),
        exit,
        kill,
    })
}

/// Resolve the exit: the status, a kill, the client deadline, or the release.
/// The attached process is owned here, because dropping it closes the
/// websocket, and that must wait until the status is in. (Stdout and stderr
/// are separate halves the caller holds; they end when the socket does.)
/// What one exec holds until its status is in: the websocket (dropping it
/// closes the socket) and its place in the idle clock.
/// Held for their `Drop` only, so never read.
struct Held {
    _attached: kube::api::AttachedProcess,
    _guard: Option<ExecGuard>,
}

async fn finish(
    held: Held,
    status: impl std::future::Future<Output = Option<Status>>,
    timeout: Duration,
    mut released: watch::Receiver<bool>,
    switch: Arc<KillSwitch>,
) -> Result<ExitStatus, IsolationError> {
    tokio::pin!(status);
    let outcome = tokio::select! {
        biased;
        _ = async { let _ = released.wait_for(|r| *r).await; } => Ok(ExitStatus::Killed { signal: None }),
        s = &mut status => {
            let killed = switch.requested();
            if killed {
                switch.wait_done().await;
            }
            resolve_exit(s.as_ref(), killed)
        }
        _ = switch.wait_done() => {
            // The kill exec is done: the status should follow at once. If the
            // stream hangs, the kill still stands.
            let _ = tokio::time::timeout(KILL_SETTLE, &mut status).await;
            Ok(ExitStatus::Killed { signal: Some(9) })
        }
        _ = tokio::time::sleep(timeout) => {
            switch.request();
            switch.wait_done().await;
            Ok(ExitStatus::TimedOut)
        }
    };
    switch.mark_ended();
    drop(held);
    outcome
}

#[cfg(test)]
#[path = "exec_tests.rs"]
mod tests;
