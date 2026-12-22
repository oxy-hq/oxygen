//! One export call on a blocking thread, under a time limit.
//!
//! The decision engine's watchdog shape (`spawn_watchdog` in `oxy-api-decision`), with only a
//! deadline arm: a world call has no cancel and no loaders. The watchdog is a task of its own,
//! so a caller that stops waiting (its run cancelled) still has the module stopped at the
//! limit, and the blocking thread is freed rather than held by a `while (true) {}`.

use std::sync::Arc;
use std::time::Duration;

use oxy_airdynamic::ports::PortError;
use oxy_surface_core::decision_seam::{DecisionCallError, DecisionModuleSession};

/// An export's answer: the header and buffer, or what the module did wrong.
pub(super) type Answer = Result<(String, Vec<u8>), DecisionCallError>;

/// Call `export` on `session` on a blocking thread, terminating the module once `limit`
/// passes. The session is dropped on that thread. A thread that fails to finish (a panic) is
/// the host's fault: `Unavailable`.
pub(super) async fn call_within(
    mut session: Box<dyn DecisionModuleSession>,
    export: &'static str,
    (header, data): (String, Vec<u8>),
    limit: Duration,
) -> Result<Answer, PortError> {
    let watchdog = spawn_watchdog(limit, session.terminator());
    let joined = tokio::task::spawn_blocking(move || {
        let answer = session.call(export, header, data);
        drop(session);
        answer
    })
    .await;
    watchdog.abort();
    joined.map_err(|e| PortError::Unavailable(format!("{export}: the module's thread failed: {e}")))
}

/// Terminate the module at `limit`; aborted when the call returns first.
fn spawn_watchdog(
    limit: Duration,
    terminate: Arc<dyn Fn() + Send + Sync>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        tokio::time::sleep(limit).await;
        terminate();
    })
}
