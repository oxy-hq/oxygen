//! The engines that run a function in a sandbox child process
//! (`internal-docs/custom-app-function-sandbox.md`), beside the in-process
//! [`WarmPoolIsolateEngine`]:
//!
//! - [`SandboxIsolateEngine`] runs every function in a child, and
//!   falls back to the warm pool when no child can be had, unless the sandbox
//!   fails closed.
//! - [`RoutingIsolateEngine`], the one `oxy-server` wires, picks per run: the
//!   sandbox for an org the `fn_sandbox` flag serves `on`, the warm pool for
//!   every other. With the flag off everywhere (its default) it is the warm
//!   pool, and starts no child.
//!
//! Children exist on Linux only, where the OS sandbox does; elsewhere both
//! engines run in-process.

use std::sync::Arc;

use uuid::Uuid;

use oxy_custom_apps_runtime::function_ctx::{FnResponse, RunOutcome, RuntimeError};
use oxy_custom_apps_runtime::function_host::FunctionHost;
use oxy_custom_apps_runtime::isolate_engine::{IsolateEngine, IsolateInvocation};
use oxy_shared::feature_flags::{FN_SANDBOX, FeatureFlags, FlagScope};

use super::super::run_outcome;
use super::WarmPoolIsolateEngine;

/// Runs every function in a sandbox child process.
pub struct SandboxIsolateEngine;

impl SandboxIsolateEngine {
    /// The engine, as the port.
    pub fn port() -> Arc<dyn IsolateEngine> {
        Arc::new(Self)
    }
}

#[async_trait::async_trait]
impl IsolateEngine for SandboxIsolateEngine {
    async fn run(&self, invocation: IsolateInvocation) -> Result<FnResponse, RuntimeError> {
        run_sandboxed(invocation).await
    }

    fn settle(
        &self,
        result: Result<FnResponse, RuntimeError>,
        host: &dyn FunctionHost,
        org_id: Uuid,
    ) -> RunOutcome {
        run_outcome::settle(result, host, org_id)
    }
}

/// Runs a function in a sandbox child when the `fn_sandbox` flag is on for
/// its org, and in this process otherwise.
pub struct RoutingIsolateEngine {
    flags: &'static dyn FeatureFlags,
}

impl RoutingIsolateEngine {
    /// The engine over `flags`, as the port.
    pub fn port(flags: &'static dyn FeatureFlags) -> Arc<dyn IsolateEngine> {
        Arc::new(Self { flags })
    }

    /// Whether `org`'s runs go to a sandbox child.
    fn sandboxed(&self, org: Uuid) -> bool {
        cfg!(target_os = "linux") && self.flags.enabled(FN_SANDBOX, FlagScope::Org(org))
    }
}

#[async_trait::async_trait]
impl IsolateEngine for RoutingIsolateEngine {
    async fn run(&self, invocation: IsolateInvocation) -> Result<FnResponse, RuntimeError> {
        match self.sandboxed(invocation.org_id) {
            true => run_sandboxed(invocation).await,
            false => WarmPoolIsolateEngine.run(invocation).await,
        }
    }

    fn settle(
        &self,
        result: Result<FnResponse, RuntimeError>,
        host: &dyn FunctionHost,
        org_id: Uuid,
    ) -> RunOutcome {
        run_outcome::settle(result, host, org_id)
    }
}

/// `invocation` on a sandbox child, through the same admission and broker as
/// an in-process run. Only Linux has the OS sandbox, so only Linux starts
/// children.
#[cfg(target_os = "linux")]
async fn run_sandboxed(invocation: IsolateInvocation) -> Result<FnResponse, RuntimeError> {
    let IsolateInvocation {
        artifact_js,
        org_id,
        ctx,
        request,
        host,
        cancel,
        timeout,
        logs,
        meters,
        isolate_span,
    } = invocation;
    super::run_in(
        super::launch::Launch::Sandbox(
            super::sandbox::Sandboxes::global(),
            super::warm_pool::global(),
        ),
        artifact_js,
        org_id,
        ctx,
        request,
        host,
        cancel,
        super::cpu_time::TimeLimits::for_function(timeout),
        logs,
        meters,
        isolate_span,
    )
    .await
}

/// No children off Linux: in this process.
#[cfg(not(target_os = "linux"))]
async fn run_sandboxed(invocation: IsolateInvocation) -> Result<FnResponse, RuntimeError> {
    WarmPoolIsolateEngine.run(invocation).await
}

#[cfg(test)]
#[path = "sandbox_engine_tests.rs"]
mod tests;
