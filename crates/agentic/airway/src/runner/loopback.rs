//! The runner on a task of this process, over an in-memory pipe: every frame
//! of the protocol crosses a real byte stream, and only the task stands in for
//! the runner's process (as the function sandbox's `loopback.rs` does for its
//! child). A runner that panics drops its end of the pipe, as a crashed
//! process closes its stdout.

use std::sync::Arc;

use agentic_core::hub_task::spawn_with_hub;
use tokio::io::DuplexStream;

use super::child;
use super::engine::RunnerEngine;
use super::parent::{self, ParentPorts, RunnerOutcome};
use super::wire::Start;

/// Bytes either direction of the pipe buffers: small, so a test crosses the
/// back-pressure a real pipe applies.
const PIPE: usize = 4 * 1024;

/// Run `start` on a loopback runner driving `engine`, served by `ports`.
pub(super) async fn run(
    start: Start,
    ports: ParentPorts,
    engine: Arc<dyn RunnerEngine>,
) -> RunnerOutcome {
    let (parent_end, runner_end) = tokio::io::duplex(PIPE);
    let (runner_read, runner_write) = tokio::io::split(runner_end);
    let runner =
        spawn_with_hub(
            async move { child::serve(runner_read, runner_write, engine.as_ref()).await },
        );
    let (parent_read, parent_write) = tokio::io::split(parent_end);
    let outcome = parent::serve(parent_read, parent_write, start, ports).await;
    let _ = runner.await;
    outcome
}

/// Run the parent against a runner `script`ed by the test: it gets the
/// runner's ends of the pipe and does with them what a misbehaving runner
/// would.
pub(super) async fn run_scripted<F, Fut>(
    start: Start,
    ports: ParentPorts,
    script: F,
) -> RunnerOutcome
where
    F: FnOnce(tokio::io::ReadHalf<DuplexStream>, tokio::io::WriteHalf<DuplexStream>) -> Fut
        + Send
        + 'static,
    Fut: std::future::Future<Output = ()> + Send + 'static,
{
    let (parent_end, runner_end) = tokio::io::duplex(PIPE);
    let (runner_read, runner_write) = tokio::io::split(runner_end);
    let runner = spawn_with_hub(script(runner_read, runner_write));
    let (parent_read, parent_write) = tokio::io::split(parent_end);
    let outcome = parent::serve(parent_read, parent_write, start, ports).await;
    let _ = runner.await;
    outcome
}
