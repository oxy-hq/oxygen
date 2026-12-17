//! The engine composition every Airway run goes through, wherever it runs:
//! in the worker's process ([`crate::worker`]) or in `oxy airway-runner`
//! ([`crate::runner`]). The two differ only in where the engine's four inputs
//! come from: the spec, a state store, the destination's credential provider
//! and an event handler. In process they are the worker's own; in the runner
//! the last three are frames to the worker.

use std::collections::HashMap;
use std::sync::Arc;

use airway::Pipeline;
use airway::airstack::{AirappEventHandler, EventBus};
use airway::connector::SourceContract;
use airway::state::StateStore;
use tokio_util::sync::CancellationToken;

use crate::boxed::{BoxedDestination, BoxedSourceConnector};
use crate::config::AirwayPipelineSpec;
use crate::destination_factory::build_destination;
use crate::error::AirwayError;
use crate::source_factory::build_source_connector;

/// What a run needs beyond its spec and its event handler.
pub(crate) struct EngineInputs {
    /// What the source may read with the process's credentials and which
    /// hosts it may reach ([`crate::SourceAccess`]).
    pub(crate) access: crate::SourceAccess,
    pub(crate) tokens: Option<crate::QuickBooksTokens>,
    pub(crate) credential_provider: Option<Arc<dyn crate::CredentialProvider>>,
    pub(crate) admission: crate::AirwayAdmission,
    pub(crate) state_store: Arc<dyn StateStore>,
    pub(crate) cancel: CancellationToken,
}

/// The run's source connector, admitted against what the run may read with the
/// server's own credentials (its workspace's upload zone and the operator's
/// prefixes, `crate::ambient_read`) and the hosts it may make the server dial
/// (the public internet and the operator's allowed hosts, `crate::egress`),
/// never what the pipeline merely names. Called after the executor resolved
/// every `*_var` into the config, so the value admitted is the value used;
/// every run, backfill, retry, automation step and preview sample passes here,
/// in process or in the runner.
async fn run_source(
    source: &crate::SourceConfig,
    tokens: Option<crate::QuickBooksTokens>,
    environment: airway::connector::Environment,
    access: &crate::SourceAccess,
) -> Result<Box<dyn airway::connector::SourceConnector>, AirwayError> {
    build_source_connector(source, tokens, environment, access).await
}

/// Build the airway [`Pipeline`] from `spec` and drive it to completion.
///
/// `events` builds the run's event handler from the source's **declared**
/// contract map, read while the concrete connector is still in hand.
///
/// The deployment tier (`crate::deployment_config`) must be installed before
/// this is called: `HttpConfig::default` and `RetryConfig::default` read the
/// installed global, and every source builds its client inside its
/// constructor.
pub(crate) async fn run_engine<H, F>(
    spec: AirwayPipelineSpec,
    inputs: EngineInputs,
    events: F,
) -> Result<airway::destination::LoadInfo, AirwayError>
where
    H: AirappEventHandler + 'static,
    F: FnOnce(HashMap<String, SourceContract>) -> H,
{
    let EngineInputs {
        access,
        tokens,
        credential_provider,
        admission,
        state_store,
        cancel,
    } = inputs;

    // ── Build pluggable parts ──────────────────────────────────────────────
    let connector = run_source(&spec.source, tokens, admission.environment, &access).await?;
    // Read the **declared** contract map here, while the concrete connector is
    // still in hand, so the run's `pipeline_plan` can tell the operator how
    // each resource behaves. `contracts()`, not `contract_for()`: the latter
    // substitutes `SourceContract::default()` (= opaque) for anything
    // undeclared, which would report a gap as a checked vendor fact. Purely
    // observational — nothing here feeds admission, extraction, or writes.
    let declared_contracts = connector.contracts();
    let destination = build_destination(spec.destination.as_inline()?, credential_provider)?;

    // Admission runs **before** the source exists: `try_from_connector_with`
    // checks the contract policy and the environment and refuses rather than
    // handing back a usable handle to a source the deployment declined.
    // `from_connector` — the previous call — is `-> Self` and therefore has no
    // channel to refuse at all, which is why both policies were dark on oxy's
    // path regardless of what was configured.
    let mut source = airway::Source::try_from_connector_with(
        BoxedSourceConnector(connector),
        admission.contract_policy,
        admission.environment,
    )?;
    if !spec.resources.is_empty() {
        let names: Vec<&str> = spec.resources.iter().map(String::as_str).collect();
        source = source.with_resources(&names);
    }

    // ── Event bridge ──────────────────────────────────────────────────────
    let mut bus = EventBus::new();
    bus.subscribe(events(declared_contracts));
    let bus = Arc::new(bus);

    // ── Compose pipeline ──────────────────────────────────────────────────
    //
    // `spec.concurrency` is threaded via `with_extract_workers`: airway
    // extracts resources sequentially when it's 1 and via
    // `buffer_unordered` otherwise (see `airway::Pipeline::extract_source`).
    let mut pipeline = Pipeline::new(spec.name.clone(), BoxedDestination(destination))
        .with_state_store(state_store)
        .with_event_bus(bus)
        .with_cancellation_token(cancel)
        .with_extract_workers(spec.concurrency)
        .with_streaming(spec.streaming);
    if let Some(cap) = spec.channel_capacity {
        pipeline = pipeline.with_channel_capacity(cap);
    }

    // Returned rather than discarded: the worker's `drive` stamps `load_id`
    // onto the run extension and carries it out as task metadata. `?` keeps
    // the engine-error → crate-error conversion.
    let info = pipeline.run_source(source).await?;
    Ok(info)
}
