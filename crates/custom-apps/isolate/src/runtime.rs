//! V8-isolate execution for Oxy Functions.
//!
//! See `internal-docs/customer-apps-functions.md` §4 and
//! §11. Given a bundled function artifact (esbuild ESM output) and a `ctx`
//! payload, run `export default async (req, ctx) => Response` to completion
//! and return the resulting status/body.
//!
//! ## Why a dedicated thread + channel broker
//!
//! `deno_core::JsRuntime` owns a V8 isolate and is `!Send` — it cannot be
//! held across `.await` in the `Send` axum handler future, nor moved between
//! tokio workers. So the isolate runs on its **own OS thread** with a
//! current-thread tokio runtime, and every `ctx.*` host call is bridged to
//! the async host side (DB connectors, outbound fetch) over an mpsc channel.
//! The handler future only ever holds channel endpoints + a join handle, all
//! of which are `Send`.
//!
//! ```text
//!   handler (Send)            isolate thread (!Send)
//!   ─────────────             ──────────────────────
//!   broker loop  <── HostCall ── op_ctx_query / op_ctx_fetch
//!        │  host.query(sql).await
//!        └────────── oneshot reply ─────────►  resolves the JS promise
//! ```
//!
//! `ctx.semantic.query` (airlayer), `ctx.airway.run` (Airway runner), and
//! `ctx.warehouse.{insert,exec,upsert}` (project-database allowlist, §11.3)
//! are all wired to real backends.
//!
//! `ctx.tx` adds multi-statement atomicity over that same allowlist: the
//! isolate holds only a handle id, the pinned connection lives in the host's
//! `tx::TxRegistry`, and the bootstrap wrapper owns the commit/rollback
//! bracket so an author cannot leave one open. `ctx.queryStream` (§11.5) fetches up to
//! `FUNCTION_STREAM_MAX_ROWS` rows in one host call and yields them to the
//! function as an async generator in client-side batches — a pragmatic MVP
//! pending a true warehouse-cursor implementation.
//!
//! ## Layout
//!
//! This module is the engine-neutral runtime: the bootstrap script, admission and the
//! broker loop ([`broker`]), the isolate thread ([`isolate_thread`]) and
//! its limits ([`isolate_limits`], and the CPU-time limit in [`cpu_time`]). The JS engine sits
//! behind [`engine::JsEngine`] (`deno_core` is its only implementation,
//! in `engine/deno`); what each `ctx.*` op does is in [`ops`], and the
//! broker's side of a host call in [`host_call`].

use std::sync::Arc;

use tokio::sync::oneshot;

mod broker;
mod call_label;
#[cfg(test)]
mod call_label_tests;
mod cpu_time;
mod decision_bridge;
mod engine;
mod host_call;
mod host_call_span;
mod host_call_task;
mod isolate_limits;
mod isolate_thread;
mod launch;
mod ops;
mod read_only;
/// Running each function in a sandboxed child process
/// (`internal-docs/custom-app-function-sandbox.md`), behind the `fn_sandbox`
/// flag ([`RoutingIsolateEngine`]).
#[cfg(unix)]
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
mod sandbox;
/// The engines that run a function in a sandbox child, or choose per org.
mod sandbox_engine;
/// `ctx.sleep(ms)`: a wait that never passes the run's deadline.
mod sleep;
#[cfg(test)]
mod snapshot_tests;
#[cfg(test)]
mod terminate_gap_tests;
#[cfg(test)]
mod test_calls;
#[cfg(test)]
mod tests;
mod warm_pool;
/// The one production `IsolateEngine` port, over [`run`] on the warm pool.
mod warm_pool_engine;
#[cfg(test)]
mod warm_pool_tests;

/// For the decision isolate (`crate::decision`), which runs on
/// `deno_core` directly rather than through the function warm pool.
pub(crate) use decision_bridge::{HostCallSender, serve_host_calls};
pub(crate) use engine::{DecisionCtx, init_v8, oxy_decision_ext, terminate_near_heap_limit};
pub(crate) use isolate_limits::{MIN_SESSION_HEAP_MB, TIMEOUT_GRACE, session_heap_limit_bytes};

#[cfg(test)]
use host_call::{dispatch_host_call, host_call_span, host_call_target};
use oxy_custom_apps_runtime::call_trace::InvocationMeters;
use oxy_custom_apps_runtime::log_line::LogLine;

use broker::run_in;
pub use isolate_limits::abandoned_isolates;
use isolate_thread::{IsolateRun, execute_on_engine, spawn_cold};
use oxy_custom_apps_runtime::function_ctx::{FnRequest, FnResponse, InvocationCtx, RuntimeError};
use oxy_custom_apps_runtime::function_host::FunctionHost;
pub use sandbox_engine::{RoutingIsolateEngine, SandboxIsolateEngine};
pub use warm_pool_engine::WarmPoolIsolateEngine;

/// The subcommand of `oxy` that runs [`function_sandbox_main`].
#[cfg(unix)]
pub use sandbox::process::SUBCOMMAND as FUNCTION_SANDBOX_SUBCOMMAND;
#[cfg(not(unix))]
pub const FUNCTION_SANDBOX_SUBCOMMAND: &str = "function-sandbox";

/// The entry of a sandbox child process, `oxy function-sandbox`: serves one
/// invocation over the socket its parent placed at fd 3, and returns the
/// process's exit status. `crates/server/src/main.rs` calls it before
/// anything else in `main`. Off Unix there are no children; it refuses.
pub fn function_sandbox_main() -> i32 {
    #[cfg(unix)]
    {
        sandbox::child_main::main_with(std::env::args().skip(2))
    }
    #[cfg(not(unix))]
    {
        64
    }
}

/// Bootstrap script: polyfills the minimal `Response` the function author's
/// code expects, and assembles `globalThis.__buildCtx` from the host ops.
///
/// Kept in its own file because the engine builds a startup snapshot from it
/// (`engine::IsolateConfig::bootstrap`): every isolate starts with these
/// definitions already in its global scope instead of parsing and running the
/// script again.
const BOOTSTRAP_JS: &str = include_str!("runtime/bootstrap.js");

/// Run `export default async (req, ctx) => Response` from a bundled ESM
/// artifact to completion, bridging `ctx.*` calls to `host`.
///
/// `cancel` resolving (the client disconnected, or the dashboard cancel
/// flag was observed) terminates the isolate promptly via
/// `terminate_execution`. So does using more than the process's CPU-time limit
/// ([`cpu_time`]), which ends the run with `CpuLimit`. `timeout` is enforced here (not by the caller
/// wrapping this future in `tokio::time::timeout`): on elapse the isolate is
/// terminated the same way as a cancel, and we wait up to `TIMEOUT_GRACE`
/// for the isolate thread to actually exit before returning — so in the common
/// case the OS thread + V8 isolate never outlive this call. If the isolate is
/// wedged in a not-yet-returned host call (which `terminate_execution` cannot
/// interrupt), we return `Timeout` after the grace period and let that thread
/// unwind on its own once the (individually bounded) host op completes.
///
/// A run reaches this through the `IsolateEngine` port
/// ([`WarmPoolIsolateEngine`]); the tests here call it directly.
#[allow(clippy::too_many_arguments)]
async fn run(
    artifact_js: String,
    org_id: uuid::Uuid,
    ctx: InvocationCtx,
    req: FnRequest,
    host: std::sync::Arc<dyn FunctionHost>,
    cancel: oneshot::Receiver<()>,
    timeout: std::time::Duration,
    logs: Arc<std::sync::Mutex<Vec<LogLine>>>,
    meters: InvocationMeters,
    isolate_span: tracing::Span,
) -> Result<FnResponse, RuntimeError> {
    run_in(
        launch::Launch::Pool(warm_pool::global()),
        artifact_js,
        org_id,
        ctx,
        req,
        host,
        cancel,
        cpu_time::TimeLimits::for_function(timeout),
        logs,
        meters,
        isolate_span,
    )
    .await
}
