//! [`IsolateEngine`]: the port a function run reaches the V8 runtime through
//! (custom-apps functions split F3b, K4). The functions surface asks it to run
//! a bundled function and to settle the result into the [`RunOutcome`] every
//! door records; the runtime answers. `oxy-server` wires its one production
//! implementation into every door's run hosts, so the surface names no part of
//! the runtime.
//!
//! Not the engine seam *inside* the runtime (`runtime::engine::JsEngine`, the
//! `deno_core` boundary): this port is the whole runtime as a run sees it.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::sync::oneshot;
use uuid::Uuid;

use crate::call_trace::InvocationMeters;
use crate::function_ctx::{FnRequest, FnResponse, InvocationCtx, RunOutcome, RuntimeError};
use crate::function_host::FunctionHost;
use crate::log_line::LogLine;

/// Everything one isolate run is handed: the bundled function, who and what
/// it runs for, the host its `ctx.*` calls bridge to, and the shared handles
/// the caller reads back once it returns.
pub struct IsolateInvocation {
    /// The bundled ESM artifact (`export default async (req, ctx) => Response`).
    pub artifact_js: String,
    pub org_id: Uuid,
    pub ctx: InvocationCtx,
    pub request: FnRequest,
    /// Where every `ctx.*` call is bridged to.
    pub host: Arc<dyn FunctionHost>,
    /// Resolving terminates the isolate (a client gone, a dashboard cancel).
    pub cancel: oneshot::Receiver<()>,
    /// Enforced by the engine, not by the caller wrapping the future.
    pub timeout: Duration,
    /// The isolate appends `console.*` / `ctx.log` here; the caller drains it.
    pub logs: Arc<Mutex<Vec<LogLine>>>,
    /// Subrequest count, setup time and the call trace, read back after the
    /// run. Shared because the isolate thread can outlive the run.
    pub meters: InvocationMeters,
    /// The span the isolate thread runs under. It has no `tracing` parent, so
    /// a thread that outlives a cancel or a timeout pins no caller span open.
    pub isolate_span: tracing::Span,
}

/// Runs a function's isolate and settles what it returned.
#[async_trait::async_trait]
pub trait IsolateEngine: Send + Sync {
    /// Run `export default async (req, ctx) => Response` to completion,
    /// bridging `ctx.*` calls to the invocation's host.
    async fn run(&self, invocation: IsolateInvocation) -> Result<FnResponse, RuntimeError>;

    /// The outcome of `result`, after `host` has seen the end of the
    /// invocation: status, error, body, function status, the host call that
    /// failed, the error kind and the read set.
    fn settle(
        &self,
        result: Result<FnResponse, RuntimeError>,
        host: &dyn FunctionHost,
        org_id: Uuid,
    ) -> RunOutcome;
}
