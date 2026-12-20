//! The production [`WorldModuleRunner`] until module worlds run (plan 5): it refuses every
//! call. No module build exists yet (S3), so nothing reaches it; if one ever does, it fails
//! closed rather than run a world without its module.

use oxy_airdynamic::batch::EventBatch;
use oxy_airdynamic::ports::PortError;
use oxy_airdynamic::ports::module::{ModuleCall, ObservedRows, WorldModuleRunner};
use oxy_airdynamic::ports::semantic::StageRows;
use oxy_airdynamic::rows::ProducerRows;

/// Refuses every module export (see the module doc).
#[derive(Debug, Clone, Copy, Default)]
pub struct HostModuleRunner;

fn refused() -> PortError {
    PortError::Refused(
        "module worlds run from plan 5: publish a build with `oxyc airdynamic publish`".into(),
    )
}

#[async_trait::async_trait]
impl WorldModuleRunner for HostModuleRunner {
    async fn derive(&self, _: &ModuleCall<'_>, _: StageRows) -> Result<StageRows, PortError> {
        Err(refused())
    }

    async fn observe(
        &self,
        _: &ModuleCall<'_>,
        _: &StageRows,
        _: Option<&StageRows>,
    ) -> Result<ObservedRows, PortError> {
        Err(refused())
    }

    async fn events(&self, _: &ModuleCall<'_>, _: &StageRows) -> Result<EventBatch, PortError> {
        Err(refused())
    }

    async fn ingest(
        &self,
        _: &ModuleCall<'_>,
        _: &str,
        _: &StageRows,
    ) -> Result<ProducerRows, PortError> {
        Err(refused())
    }
}
