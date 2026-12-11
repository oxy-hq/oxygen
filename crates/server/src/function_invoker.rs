//! `oxy-api-custom-apps`' [`FunctionInvoker`] port (custom-apps split B5): the
//! serve route authenticates a `/fn/<name>` call and places it on this pod, and
//! the function host runs it from there. The port is the serve route's, the
//! entry (`custom_apps_functions::invoke_admitted`) the host's; this adapter is
//! the one place that names both, so neither names the other.

use async_trait::async_trait;
use axum::response::Response;
use oxy_api_custom_apps_functions::custom_apps_functions::run_hosts::Hosts;
use oxy_api_custom_apps_functions::custom_apps_functions::{RouteInvocation, invoke_admitted};
use oxy_api_custom_apps_serve::function_request::{FunctionCall, FunctionInvoker};

/// Runs a placed call on the function host, building its host through the
/// host factory (over the data plane a function's `ctx.query` reads through,
/// the ports every host carries and the Layer-1 preagg cache).
pub struct HostFunctionInvoker {
    hosts: Hosts,
}

impl HostFunctionInvoker {
    /// `hosts` is `custom_apps_function_hosts(..)`.
    pub fn new(hosts: Hosts) -> Self {
        Self { hosts }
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
            hosts: self.hosts.clone(),
        })
        .await
    }
}
