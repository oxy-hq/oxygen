//! [`UnconfiguredIsolation`]: the port on a process with no backend.

use async_trait::async_trait;

use crate::capability::Capabilities;
use crate::error::IsolationError;
use crate::grant::BackendInfo;
use crate::request::{AcquireRequest, Level};
use crate::{IsolatedEnv, Isolation};

/// Refuses every acquire with [`IsolationError::NotConfigured`]. What
/// `oxy-server` wires when no backend is configured, so the port is never an
/// `Option` and a caller never falls back to running the work in process.
#[derive(Debug, Default, Clone, Copy)]
pub struct UnconfiguredIsolation;

#[async_trait]
impl Isolation for UnconfiguredIsolation {
    fn backend(&self) -> BackendInfo {
        BackendInfo {
            name: "unconfigured",
            level: Level::Process,
            capabilities: Capabilities::NONE,
        }
    }

    async fn acquire(
        &self,
        _request: AcquireRequest,
    ) -> Result<Box<dyn IsolatedEnv>, IsolationError> {
        Err(IsolationError::NotConfigured)
    }
}
