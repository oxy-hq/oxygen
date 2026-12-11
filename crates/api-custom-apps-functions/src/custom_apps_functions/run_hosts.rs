//! [`Hosts`]: what the functions surface holds of the function host and the
//! runtime. It builds a run's host through the `FunctionHostFactory` port
//! (custom-apps functions split F3, K3) and runs it through the
//! `IsolateEngine` port (F3b, K4), and names no host or runtime type.

use std::sync::Arc;

use oxy_custom_apps_runtime::env_policy::EnvBranchHomes;
use oxy_custom_apps_runtime::function_host_factory::FunctionHostFactory;
use oxy_custom_apps_runtime::isolate_engine::IsolateEngine;

/// What every door hands a run: the factory its host is built through, the
/// engine its isolate runs and settles through, and the sandbox branch homes
/// its policy is decided against (`run_policy`), a callee's included. Each is
/// `oxy-server`'s one adapter.
#[derive(Clone)]
pub struct Hosts {
    pub factory: Arc<dyn FunctionHostFactory>,
    pub engine: Arc<dyn IsolateEngine>,
    pub env_homes: Arc<dyn EnvBranchHomes>,
}
