//! What the runner drives: the airway engine through the composition the
//! worker uses (`crate::compose`), with the worker's inputs replaced by
//! frames. A trait so the loopback tests can stand a scripted engine in for
//! the real one and still cross every frame.

use std::sync::Arc;

use airway::state::StateStore;
use async_trait::async_trait;
use tokio_util::sync::CancellationToken;

use super::calls::EventSink;
use super::wire::RunSettings;
use crate::ambient_read::AmbientReadScope;
use crate::config::AirwayPipelineSpec;
use crate::egress::{EgressScope, SystemResolver};
use crate::error::AirwayError;

/// One run, as the runner hands it to the engine.
pub(crate) struct RunnerRun {
    pub(crate) spec: AirwayPipelineSpec,
    pub(crate) settings: RunSettings,
    /// The parent's state store, over `Call` frames.
    pub(crate) state_store: Arc<dyn StateStore>,
    /// The parent's credential provider, over `Call` frames, when it has one
    /// (`RunSettings::dsn_provider`).
    pub(crate) credential_provider: Option<Arc<dyn crate::CredentialProvider>>,
    pub(crate) events: EventSink,
    /// Set by a `Cancel` frame, or when the parent's side ends.
    pub(crate) cancel: CancellationToken,
}

#[async_trait]
pub(crate) trait RunnerEngine: Send + Sync {
    async fn run(&self, run: RunnerRun) -> Result<airway::destination::LoadInfo, AirwayError>;
}

/// The real engine.
pub(crate) struct AirwayEngine {
    /// Install the deployment tier for this process first. Only the runner's
    /// own process does: it is one-shot per process, and a test binary that
    /// installed it would hold every later test to it.
    install_tier: bool,
}

impl AirwayEngine {
    /// The engine of an `oxy airway-runner` process.
    pub(crate) fn for_process() -> Self {
        Self { install_tier: true }
    }

    /// The engine without the process-wide install, for tests that run it in
    /// a shared process.
    #[cfg(test)]
    pub(crate) fn without_install() -> Self {
        Self {
            install_tier: false,
        }
    }
}

/// Install what the in-process path installs at boot (`oxy-server`'s
/// `boot_config`, then `deployment_config::install_once`), from the settings
/// the parent sent: the operator's prefixes and allowed hosts, then the
/// deployment tier with the engine's egress policy public-only over that same
/// list. So the engine refuses at connect time what admission refuses up
/// front, as in process.
fn install_tier(settings: &RunSettings) -> Result<(), AirwayError> {
    crate::ambient_read::install_extra_prefixes(&settings.ambient_read_prefixes)
        .map_err(AirwayError::Other)?;
    crate::egress::install_allowed_hosts(&settings.egress_allow_hosts)
        .map_err(AirwayError::Other)?;
    crate::deployment_config::install_values(&settings.deployment)
}

/// What the run's source may read and reach: the settings' zone, prefixes and
/// allowed hosts, never the process's environment (the runner has none).
fn source_access(settings: &RunSettings) -> Result<crate::SourceAccess, AirwayError> {
    let reads = AmbientReadScope::from_parts(
        settings.upload_zone_root.as_deref(),
        &settings.ambient_read_prefixes,
    )
    .map_err(AirwayError::Other)?;
    let egress = EgressScope::from_parts(&settings.egress_allow_hosts, Arc::new(SystemResolver))
        .map_err(AirwayError::Other)?;
    Ok(crate::SourceAccess { reads, egress })
}

#[async_trait]
impl RunnerEngine for AirwayEngine {
    async fn run(&self, run: RunnerRun) -> Result<airway::destination::LoadInfo, AirwayError> {
        let RunnerRun {
            spec,
            settings,
            state_store,
            credential_provider,
            events,
            cancel,
        } = run;
        let admission = crate::AirwayAdmission::from_strings(
            settings.contract_policy.as_deref(),
            settings.environment.as_deref(),
        )?;
        let access = source_access(&settings)?;
        if self.install_tier {
            install_tier(&settings)?;
        }
        let inputs = crate::compose::EngineInputs {
            access,
            // QuickBooks is refused before a run gets here (`super::child`):
            // its token custody has no call yet.
            tokens: None,
            credential_provider,
            admission,
            state_store,
            cancel,
        };
        crate::compose::run_engine(spec, inputs, |declared| events.handler(declared)).await
    }
}
