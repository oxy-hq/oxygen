//! [`Hosts`]: what the functions surface holds of the function host. It
//! builds a run's host through the `FunctionHostFactory` port and names no
//! host type (custom-apps functions split F3, K3).

use std::sync::Arc;

use oxy_custom_apps_runtime::env_policy::EnvBranchHomes;
use oxy_custom_apps_runtime::function_host_factory::FunctionHostFactory;

/// What every door hands a run: the factory its host is built through, and
/// the sandbox branch homes its policy is decided against (`run_policy`),
/// a callee's included. Each is `oxy-server`'s one adapter.
#[derive(Clone)]
pub struct Hosts {
    pub factory: Arc<dyn FunctionHostFactory>,
    pub env_homes: Arc<dyn EnvBranchHomes>,
}
