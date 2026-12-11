//! [`WarmPoolIsolateEngine`]: the one production [`IsolateEngine`]
//! (custom-apps functions split F3b, K4). It runs every function on this
//! process's warm pool and settles the result as every door records it.
//! `oxy-server` builds it once, beside the host factory, into the run hosts
//! every door hands a run; the functions surface asks it and names no part of
//! the runtime.

use std::sync::Arc;

use uuid::Uuid;

use oxy_custom_apps_runtime::function_ctx::{FnResponse, RunOutcome, RuntimeError};
use oxy_custom_apps_runtime::function_host::FunctionHost;
use oxy_custom_apps_runtime::isolate_engine::{IsolateEngine, IsolateInvocation};

use super::super::run_outcome;

/// Runs functions on the process-wide warm pool.
pub struct WarmPoolIsolateEngine;

impl WarmPoolIsolateEngine {
    /// The engine, as the port.
    pub fn port() -> Arc<dyn IsolateEngine> {
        Arc::new(Self)
    }
}

#[async_trait::async_trait]
impl IsolateEngine for WarmPoolIsolateEngine {
    async fn run(&self, invocation: IsolateInvocation) -> Result<FnResponse, RuntimeError> {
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
        super::run(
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
        )
        .await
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

#[cfg(test)]
#[path = "warm_pool_engine_tests.rs"]
mod tests;
