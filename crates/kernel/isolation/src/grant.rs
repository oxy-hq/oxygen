//! What a backend says it gave: [`Grant`], and [`BackendInfo`].

use std::time::Duration;

use crate::capability::Capabilities;
use crate::request::{AcquireRequest, Level, Network, Resources};

/// Which backend a port is, for logs and timings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BackendInfo {
    /// A short stable name: `kubernetes`, `local`, `unconfigured`.
    pub name: &'static str,
    /// The strongest level it can grant.
    pub level: Level,
    /// The optional powers it has.
    pub capabilities: Capabilities,
}

/// What one environment actually has.
#[derive(Debug, Clone, PartialEq)]
pub struct Grant {
    pub level: Level,
    pub network: Network,
    /// Whether something outside the environment's own programs holds the
    /// network rule. Always `true` at [`Level::MicroVm`].
    pub network_enforced: bool,
    pub resources: Resources,
    /// Whether the resources are hard limits. Always `true` at
    /// [`Level::MicroVm`].
    pub resources_enforced: bool,
    /// When the backend ends it on its own, counted from acquire.
    pub ttl: Duration,
    /// When the backend ends it after no command has run, if it was asked to.
    pub idle_timeout: Option<Duration>,
    /// The optional powers this environment has: at least what was asked.
    pub capabilities: Capabilities,
    /// The absolute path of the writable scratch directory, when the request
    /// asked for scratch. Kept in memory on a microVM backend. Everything else
    /// in the environment may be read-only.
    pub scratch_dir: Option<String>,
}

impl Grant {
    /// Whether this grant honours `request`, and if not, why. The contract
    /// suite asserts it on every acquire; a caller may assert it too.
    pub fn satisfies(&self, request: &AcquireRequest) -> Result<(), String> {
        if self.level < request.min_level {
            return Err(format!(
                "granted {:?}, asked for at least {:?}",
                self.level, request.min_level
            ));
        }
        if self.level == Level::MicroVm && !(self.network_enforced && self.resources_enforced) {
            return Err("a microVM grant must enforce its network and resources".to_string());
        }
        if !self.network.honours(&request.network) {
            return Err(format!(
                "granted network {:?}, asked for {:?}",
                self.network, request.network
            ));
        }
        if !self.resources.covers(&request.resources) {
            return Err(format!(
                "granted {:?}, asked for {:?}",
                self.resources, request.resources
            ));
        }
        // The TTL is a safety backstop, so never later than asked; and not so
        // much earlier that the work cannot finish. A backend counts in whole
        // seconds, hence the one second of slack.
        if self.ttl > request.ttl || self.ttl + Duration::from_secs(1) < request.ttl {
            return Err(format!(
                "granted a ttl of {:?}, asked for {:?}",
                self.ttl, request.ttl
            ));
        }
        if self.idle_timeout != request.idle_timeout {
            return Err(format!(
                "granted an idle timeout of {:?}, asked for {:?}",
                self.idle_timeout, request.idle_timeout
            ));
        }
        if let Err(missing) = self.capabilities.covers(&request.needs) {
            return Err(format!("asked for {missing} and the grant lacks it"));
        }
        if request.resources.scratch_mib > 0 && self.scratch_dir.is_none() {
            return Err("asked for scratch space and got no scratch directory".to_string());
        }
        Ok(())
    }
}
