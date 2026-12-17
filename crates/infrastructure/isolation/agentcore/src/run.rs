//! Running one command to its end: stage stdin, send the runner script, wait
//! for its answer, and end it by marker if the caller kills it or its timeout
//! runs out.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use oxy_isolation::{Command, ExitStatus, IsolationError};
use tokio::sync::{oneshot, watch};
use tokio::time::Instant;

use crate::config::SYNC_LIMIT;
use crate::plane::{Plane, PlaneError, ToolOutput};
use crate::script::{self, STAGE_DIR};

/// How often, and how many times, a kill is repeated until the command's call
/// returns: the first can run before the command has started in the guest.
const KILL_GAP: Duration = Duration::from_secs(1);
const KILL_ROUNDS: u32 = 8;

/// What one session is, shared by its handle and every command running in it.
pub struct Session {
    pub plane: Arc<dyn Plane>,
    pub interpreter: String,
    pub id: String,
    /// Turns `true` on release: every running command ends `Killed`.
    pub released: watch::Sender<bool>,
    /// When the service ends the session on its own.
    pub expires: Instant,
}

/// What a finished command left.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finished {
    pub status: ExitStatus,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

/// How the wait for the command's call ended.
enum Wait {
    Done(Result<ToolOutput, PlaneError>),
    Killed,
    TimedOut,
    Ended,
}

type Call<'a> = Pin<Box<dyn Future<Output = Result<ToolOutput, PlaneError>> + Send + 'a>>;

impl Session {
    /// Run `command` with `stdin` as its whole input. `kill` turns `true` when
    /// the caller cancels it.
    pub async fn execute(
        &self,
        command: &Command,
        stdin: &[u8],
        mut kill: watch::Receiver<bool>,
    ) -> Result<Finished, IsolationError> {
        let exec_id = uuid::Uuid::new_v4().to_string();
        let staged = !stdin.is_empty();
        let text = script::run_script(command, &exec_id, staged)?;
        if staged {
            self.stage(&exec_id, stdin).await?;
        }
        let call: Call<'_> = if command.timeout > SYNC_LIMIT {
            Box::pin(self.plane.command_task(&self.interpreter, &self.id, &text))
        } else {
            Box::pin(self.plane.command(&self.interpreter, &self.id, &text))
        };
        let waited = self.wait(call, command.timeout, &mut kill, &exec_id).await;
        if matches!(waited, Wait::Done(Err(_))) {
            // The call failed, not the command: end whatever it started.
            let killer = script::kill_script(&exec_id);
            let _ = self
                .plane
                .command(&self.interpreter, &self.id, &killer)
                .await;
        }
        self.finish(waited)
    }

    /// The command's whole input, from the caller's stdin: it is not started
    /// before the stdin is closed or dropped (no live stream). A kill, a
    /// release or the session's end while it waits ends the command unstarted.
    pub async fn input(
        &self,
        stdin: oneshot::Receiver<Vec<u8>>,
        kill: &mut watch::Receiver<bool>,
    ) -> Result<Vec<u8>, ExitStatus> {
        let mut released = self.released.subscribe();
        tokio::select! {
            biased;
            _ = released.wait_for(|r| *r) => Err(ExitStatus::Killed { signal: None }),
            _ = tokio::time::sleep_until(self.expires) => Err(ExitStatus::Killed { signal: None }),
            _ = kill.wait_for(|k| *k) => Err(ExitStatus::Killed { signal: Some(9) }),
            input = stdin => Ok(input.unwrap_or_default()),
        }
    }

    async fn stage(&self, exec_id: &str, stdin: &[u8]) -> Result<(), IsolationError> {
        let path = format!("{STAGE_DIR}/{exec_id}.b64");
        let text = STANDARD.encode(stdin);
        self.plane
            .write_text(&self.interpreter, &self.id, &path, &text)
            .await
            .map_err(plane_error)
    }

    /// Wait for the call, the caller's kill, the timeout, the release or the
    /// session's own end, whichever is first. A kill or a timeout is sent to
    /// the guest and waited out until the call returns.
    async fn wait<'a>(
        &'a self,
        mut call: Call<'a>,
        timeout: Duration,
        kill: &mut watch::Receiver<bool>,
        exec_id: &str,
    ) -> Wait {
        let mut released = self.released.subscribe();
        let first = tokio::select! {
            biased;
            _ = released.wait_for(|r| *r) => Wait::Ended,
            _ = tokio::time::sleep_until(self.expires) => Wait::Ended,
            r = &mut call => Wait::Done(r),
            _ = kill.wait_for(|k| *k) => Wait::Killed,
            _ = tokio::time::sleep(timeout) => Wait::TimedOut,
        };
        match first {
            Wait::Killed => {
                self.kill_until_done(&mut call, exec_id).await;
                Wait::Killed
            }
            Wait::TimedOut => {
                self.kill_until_done(&mut call, exec_id).await;
                Wait::TimedOut
            }
            other => other,
        }
    }

    /// Kill by marker, again each [`KILL_GAP`], until the call returns or the
    /// rounds run out. The guest's own `timeout` is the backstop after that.
    async fn kill_until_done(&self, call: &mut Call<'_>, exec_id: &str) -> bool {
        let killer = script::kill_script(exec_id);
        for _ in 0..KILL_ROUNDS {
            if let Err(e) = self
                .plane
                .command(&self.interpreter, &self.id, &killer)
                .await
            {
                tracing::warn!(session = %self.id, error = %e, "the kill command failed");
            }
            if tokio::time::timeout(KILL_GAP, &mut *call).await.is_ok() {
                return true;
            }
        }
        false
    }

    fn finish(&self, waited: Wait) -> Result<Finished, IsolationError> {
        let ended = |status| Finished {
            status,
            stdout: Vec::new(),
            stderr: Vec::new(),
        };
        match waited {
            Wait::Ended => Ok(ended(ExitStatus::Killed { signal: None })),
            Wait::Killed => Ok(ended(ExitStatus::Killed { signal: Some(9) })),
            Wait::TimedOut => Ok(ended(ExitStatus::TimedOut)),
            Wait::Done(Err(e)) => Err(plane_error(e)),
            Wait::Done(Ok(out)) => parse_output(out),
        }
    }
}

fn parse_output(out: ToolOutput) -> Result<Finished, IsolationError> {
    if out.is_error {
        return Err(IsolationError::Backend(format!(
            "the tool failed: {}",
            out.message
        )));
    }
    let text = format!("{}\n{}", out.stdout, out.stderr);
    let ran = script::parse(&text)?;
    Ok(Finished {
        status: ran.status,
        stdout: ran.stdout,
        stderr: ran.stderr,
    })
}

/// A plane failure as the port's error: a session that is gone is `Gone`.
pub fn plane_error(error: PlaneError) -> IsolationError {
    match error {
        PlaneError::NotFound(m) => IsolationError::Gone(m),
        PlaneError::Throttled(m) => IsolationError::Capacity(m),
        PlaneError::Other(m) => IsolationError::Backend(m),
    }
}
