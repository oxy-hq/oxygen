//! How a function's host is built: the [`FunctionHostFactory`] port the
//! functions surface and the decision code ask, and the function host
//! answers (custom-apps functions split F3, K3). The surface names no host:
//! it hands the factory what the run's capabilities are derived from and who
//! the run is, and gets an [`Arc<dyn FunctionHost>`] back.
//!
//! **Two steps, to keep the run's concurrency.** [`FunctionHostFactory::begin`]
//! resolves the project context (the workspace row, the caller's workspace
//! role, the context built from it) while the surface resolves the viewer's
//! facts beside it; [`HostDraft::finish`] then builds the host from those
//! facts. A one-step `open` would run the two in sequence.

use std::sync::Arc;
use std::time::Instant;

use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::app_calls::{AppCalls, ChainPlace};
use crate::env_policy::EnvPolicy;
use crate::function_ctx::{CtxIdentityKind, CtxReach, EventCause, InvocationIdentity, RunOutcome};
use crate::function_host::FunctionHost;

/// The person a run is for: what a call from it carries into the callee,
/// which runs as them (their credential's ceiling included) and is asked
/// whether they may open the target app (`Action::AppCall`).
#[derive(Clone, Debug)]
pub struct Person {
    pub caller: oxy_authz::Caller,
    pub user_id: Uuid,
    pub email: Option<String>,
    pub name: Option<String>,
    pub picture: Option<String>,
    /// Stood up at a send's delivery from the login session the send was made
    /// on (`app_function_executor::sender`). That session's end is not known
    /// (only that it was no later than 30 days from the send), so this person's
    /// own sends carry no invoker and run as the system
    /// (`host::apps_send::send_invoker`): a chain of sends never carries a
    /// login session past the hop it was checked at. A token is re-admitted at
    /// every hop and needs no such stop.
    pub relayed_session: bool,
}

/// What a run's host is derived from, known before the run starts: the app,
/// the build and the function, from which the host reads the capabilities the
/// function's manifest entry grants, and who invokes it.
pub struct HostSpec {
    pub db: sea_orm::DatabaseConnection,
    pub app: entity::apps::Model,
    /// The build the run executes; what it declares for every function of
    /// the app (`calls`, `oltpChanges`, the notification and event catalogues).
    pub build: entity::app_builds::Model,
    /// The function's own entry in the build's manifest, as its function row
    /// holds it. `None`, or one that does not parse, declares nothing.
    pub function_manifest: Option<serde_json::Value>,
    /// For an install, the OLTP writer named after its catalog app; `None`
    /// for any other app.
    pub install_store: Option<String>,
    /// Whether a person or the platform triggered the run: only a person's
    /// run resolves a workspace role.
    pub identity_kind: CtxIdentityKind,
    /// The location a [`CtxIdentityKind::Device`] run's device is placed at,
    /// from the device row the gate read: what its `ctx.org.places()` and
    /// `ctx.org.assignments()` are narrowed to. `None` for every other run,
    /// and for a device placed nowhere (whose `ctx.org` reads are refused).
    pub device_location: Option<Uuid>,
    /// Who invoked, with the credential the request arrived with.
    pub caller: oxy_authz::Caller,
    /// The run's actor: the invoking user, or the org owner a system run is
    /// under.
    pub user_id: Uuid,
}

/// Where a run sits in a chain of calls and what it may spend, as the host
/// keeps it for `ctx.apps.*` and `ctx.events.publish`.
pub struct HostChain {
    /// The callee's place, when a call started this run.
    pub place: Option<ChainPlace>,
    /// When the run's budget runs out.
    pub deadline: Instant,
    /// The run's own token: the surface cancels it when the run ends, which
    /// ends every call the run is still waiting on.
    pub cancel: CancellationToken,
    /// Runs this run's calls.
    pub calls: Arc<dyn AppCalls>,
}

/// What the run learned once it started, which the host is built with.
pub struct HostRun {
    /// `ctx.user.reach`: `ctx.semantic.query({ scope: "reach" })` pins to it.
    pub reach: CtxReach,
    pub identity: InvocationIdentity,
    /// What each host op may do in the run's environment.
    pub policy: EnvPolicy,
    /// The values of the keys `ctx.env` read through a fallback: a provider
    /// sandbox `ctx.fetch` carrying one is held.
    pub fallback_secrets: Vec<String>,
    /// The keys `ctx.env` took from production through the shared fallback:
    /// `ctx.secrets.set` refuses them.
    pub read_through_fallback: Vec<String>,
    /// The keys `ctx.env` read from a workspace secret shared with the app.
    pub shared_secrets: Vec<String>,
    /// The event whose delivery started the run, which a publish from it
    /// chains from.
    pub event: Option<EventCause>,
    pub chain: HostChain,
    /// The person the run is for: its calls run as them.
    pub person: Option<Person>,
}

/// The host a run executes against, and what the surface reads from the
/// capabilities it was built with.
pub struct OpenedHost {
    pub host: Arc<dyn FunctionHost>,
    /// `ctx.airhouse_schema`: the app's own Airhouse schema, when the
    /// function may write it.
    pub airhouse_schema: Option<String>,
}

/// A host whose project context is resolved: [`FunctionHostFactory::begin`]'s
/// answer, finished once the run's facts are in.
pub trait HostDraft: Send {
    fn finish(self: Box<Self>, run: HostRun) -> OpenedHost;
}

/// What a decision module's loaders read through: the workspace, as the org
/// owner, read-only.
pub struct DecisionLoaderSpec {
    pub org_id: Uuid,
    pub project_id: Uuid,
    /// The decision's own namespace, standing in for an app's id.
    pub namespace: Uuid,
    pub decision: String,
}

/// Builds function hosts. One production implementation, built once by the
/// composition root with the process's query executor, host ports and
/// preagg cache.
#[async_trait::async_trait]
pub trait FunctionHostFactory: Send + Sync {
    /// Resolve the run's project context. `Err` is the run's outcome: the
    /// workspace is gone, or its context could not be built.
    async fn begin(&self, spec: HostSpec) -> Result<Box<dyn HostDraft>, RunOutcome>;

    /// The host a decision module's loaders read through. `Err` is why it
    /// could not be built, as text.
    async fn decision_loader(
        &self,
        spec: DecisionLoaderSpec,
    ) -> Result<Arc<dyn FunctionHost>, String>;
}
