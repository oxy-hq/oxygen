//! The data plane as this backend uses it: five calls, behind a trait so the
//! rest of the crate is tested without AWS. [`crate::sdk::SdkPlane`] is the one
//! production implementation.

use std::future::Future;
use std::time::Duration;

use async_trait::async_trait;

/// A failure of one call, in the terms the backend acts on.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PlaneError {
    /// The session (or interpreter) does not exist, or has ended.
    #[error("not found: {0}")]
    NotFound(String),
    /// The service is throttling or out of room: retryable capacity.
    #[error("throttled: {0}")]
    Throttled(String),
    /// Anything else: the call failed, or the answer was malformed.
    #[error("{0}")]
    Other(String),
}

/// What `GetCodeInterpreterSession` says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionInfo {
    pub name: String,
    pub created_at_unix: i64,
    pub timeout_secs: i64,
    pub ready: bool,
}

/// What a tool call answered, from its structured content.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ToolOutput {
    pub stdout: String,
    pub stderr: String,
    pub exit_code: Option<i32>,
    /// The service's own `isError`: the tool itself failed (a bad path, an
    /// over-size payload), as opposed to the command exiting non-zero.
    pub is_error: bool,
    /// The first text block, for error messages.
    pub message: String,
}

#[async_trait]
pub trait Plane: Send + Sync {
    /// `StartCodeInterpreterSession`: the session id.
    async fn start(
        &self,
        interpreter: &str,
        name: &str,
        timeout_secs: i32,
    ) -> Result<String, PlaneError>;

    /// `StopCodeInterpreterSession`. A session already gone is `NotFound`.
    async fn stop(&self, interpreter: &str, session: &str) -> Result<(), PlaneError>;

    /// `GetCodeInterpreterSession`.
    async fn describe(&self, interpreter: &str, session: &str) -> Result<SessionInfo, PlaneError>;

    /// `InvokeCodeInterpreter` with the `executeCommand` tool.
    async fn command(
        &self,
        interpreter: &str,
        session: &str,
        command: &str,
    ) -> Result<ToolOutput, PlaneError>;

    /// A command that may outlast one request (the service ends a synchronous
    /// one after 15 minutes): `startCommandExecution`, then `getTask` until it
    /// ends (up to 8 hours).
    async fn command_task(
        &self,
        interpreter: &str,
        session: &str,
        command: &str,
    ) -> Result<ToolOutput, PlaneError>;

    /// `InvokeCodeInterpreter` with the `executeCode` tool (Python, state kept).
    async fn code(
        &self,
        interpreter: &str,
        session: &str,
        code: &str,
    ) -> Result<ToolOutput, PlaneError>;

    /// `InvokeCodeInterpreter` with the `writeFiles` tool: `text` to `path`,
    /// relative to the session's working directory.
    async fn write_text(
        &self,
        interpreter: &str,
        session: &str,
        path: &str,
        text: &str,
    ) -> Result<(), PlaneError>;
}

/// Where a task stands after one `getTask`.
pub enum Polled {
    Running,
    Finished(ToolOutput),
}

/// Consecutive failed polls tolerated before a task is given up on.
const POLL_FAILURES: u32 = 10;

/// The wait before poll number `n` (from 0): 2 s, growing to 15 s, so a task of
/// hours stays well under the account's request rate.
pub fn poll_delay(n: u32) -> Duration {
    Duration::from_secs((2 + u64::from(n) * 2).min(15))
}

/// Ask `get` until the task finishes. A throttled or failed poll is retried,
/// and only [`POLL_FAILURES`] in a row, or a task that is gone, end the wait:
/// the command may have run for hours and the poll is not the command.
pub async fn poll_until_done<F, Fut>(mut get: F) -> Result<ToolOutput, PlaneError>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<Polled, PlaneError>>,
{
    let (mut polls, mut failures) = (0u32, 0u32);
    loop {
        tokio::time::sleep(poll_delay(polls)).await;
        polls += 1;
        match get().await {
            Ok(Polled::Finished(out)) => return Ok(out),
            Ok(Polled::Running) => failures = 0,
            Err(e @ PlaneError::NotFound(_)) => return Err(e),
            Err(e) => {
                failures += 1;
                if failures >= POLL_FAILURES {
                    return Err(e);
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "plane_tests.rs"]
mod tests;
