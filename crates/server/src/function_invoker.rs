//! `oxy-api-custom-apps`' [`FunctionInvoker`] port (custom-apps split B5): the
//! serve route authenticates a `/fn/<name>` call and places it on this pod, and
//! the function host runs it from there. The port is the serve route's, the
//! entry (`custom_apps_functions::invoke_admitted`) the host's; this adapter is
//! the one place that names both, so neither names the other.

use std::sync::Arc;

use async_trait::async_trait;
use axum::response::Response;
use oxy_api_custom_apps::custom_apps_functions::{RouteInvocation, invoke_admitted};
use oxy_api_custom_apps::serve::function_request::{FunctionCall, FunctionInvoker};
use oxy_custom_apps::usage_airhouse::UsageSink;
use oxy_custom_apps_data::ports::AppEventsHost;
use oxy_custom_apps_runtime::env_policy::EnvBranchHomes;
use oxy_surface_core::function_seam::FunctionQueryExecutor;

/// Runs a placed call on the function host, over the data plane a function's
/// `ctx.query` reads through, the usage sink `ctx.platform.facts` reads, and
/// app events as the host reaches them (custom-apps split C5-prep).
pub struct HostFunctionInvoker {
    query_exec: Arc<dyn FunctionQueryExecutor>,
    usage_sink: Arc<dyn UsageSink>,
    app_events: Arc<dyn AppEventsHost>,
    env_homes: Arc<dyn EnvBranchHomes>,
}

impl HostFunctionInvoker {
    /// `env_homes` is where a sandbox's own OLTP branch is read from
    /// (`custom_apps_env_branch_homes()`).
    pub fn new(
        query_exec: Arc<dyn FunctionQueryExecutor>,
        usage_sink: Arc<dyn UsageSink>,
        app_events: Arc<dyn AppEventsHost>,
        env_homes: Arc<dyn EnvBranchHomes>,
    ) -> Self {
        Self {
            query_exec,
            usage_sink,
            app_events,
            env_homes,
        }
    }
}

#[async_trait]
impl FunctionInvoker for HostFunctionInvoker {
    async fn invoke(&self, call: FunctionCall<'_>) -> Result<Response, Response> {
        let FunctionCall {
            db,
            outcome,
            environment,
            method,
            uri,
            headers,
            body,
            function_name,
            preagg,
        } = call;
        invoke_admitted(RouteInvocation {
            db,
            outcome,
            environment,
            method,
            uri,
            headers,
            body,
            function_name,
            query_exec: self.query_exec.clone(),
            usage_sink: self.usage_sink.clone(),
            app_events: self.app_events.clone(),
            preagg,
            env_homes: self.env_homes.clone(),
        })
        .await
    }
}
