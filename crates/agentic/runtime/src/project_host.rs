//! [`ProjectHost`], one of the four pieces of `agentic_pipeline::platform::ProjectContext`.
//!
//! `ProjectContext` names types from four crates, so no single crate below the
//! facade can hold it. Since depth E6 it is made of four pieces, each in the
//! crate that owns its types: `ProjectConnectors` in `agentic-connector`,
//! `ModelResolver` in `agentic-llm`, `MetricWorkspace` in `agentic-semantic`
//! and `ProjectHost` in `agentic-runtime`. A host implements the four pieces
//! (and `WorkspaceContext`'s three) and gets `ProjectContext` from the
//! facade's forwarding blanket impl, so it never depends on the facade. A test
//! fake implements `ProjectContext` directly instead, and then must not
//! implement the pieces.
//!
//! **Nine methods have no default here (audit B16, 2026-12-05):**
//! `resolve_agent`, `resolve_context_documents`, `workspace_id`, `requester`,
//! `preview_scope`, `is_workspace_preview`, `staging_app_id`,
//! `sandbox_environment` and (G3, 2026-12-15) `llm_call_gate`. Each default failed open: a host that forgot one
//! read production's files, stamped runs under the nil workspace, resumed a
//! member's run as the driver, or ran a preview's writes for real. Every
//! production host comes through this piece, so the compiler makes it state
//! them. `ProjectContext` keeps its defaults for the test fakes, and
//! `oxy-guards`' `project_context_impls` fails the build if a non-test type
//! implements `ProjectContext` directly. The defaults left here are the ones
//! that fail closed (a missing capability, a feature off).

use std::sync::Arc;

use agentic_core::llm::LlmCallGate;
use async_trait::async_trait;

use crate::airway_request::ResolvedPipelineDestination;
use crate::compile_dispatch::CompileDispatcher;
use crate::monitor_scan::MonitorScanPort;
use crate::preview_scope::PreviewScope;
use crate::react::ResultArchive;
use crate::requester::Requester;
use crate::workspace_host::WorkspaceReadError;

/// The rest of what a run asks of its project: identity and timezone, agent
/// and context reads, secrets, compile dispatch, the preview it may be, the
/// react flags and seams, and the revision rebuild.
#[async_trait]
pub trait ProjectHost: Send + Sync {
    /// Resolve a `config.yml` database name into an airway pipeline
    /// destination (kind + credentialed connection string). Handles
    /// secret substitution and per-subject `airhouse_managed` minting.
    /// Returns `None` when the database is unknown or its type has no
    /// airway destination mapping. Default `None` so adapters without
    /// airway support compile unchanged.
    /// `dataset_name` names which dataset is being landed. Most destinations
    /// ignore it — the connection alone identifies where writes go — but
    /// `postgres_managed` needs it to pick the pipeline's own writer role, so
    /// two pipelines landing into one org's database cannot use each other's
    /// credential.
    async fn resolve_pipeline_destination(
        &self,
        _db_name: &str,
        _dataset_name: &str,
    ) -> Option<ResolvedPipelineDestination> {
        None
    }

    /// The analytics agent `agent_ref` names, as YAML, from wherever the host
    /// serves the workspace. Same three-way shape as
    /// [`Self::resolve_context_documents`]:
    ///
    /// - `Ok(None)` — this host does not answer (`ProjectContext`'s default
    ///   for test fakes, a host with no compile boundary). The pipeline then
    ///   reads the working copy under the context root.
    /// - `Ok(Some(yaml))` — the definition.
    /// - `Err` — `Missing` when the host looked and has no such agent (the
    ///   caller's `404`), `Unavailable` when it could not look (retry, `503`),
    ///   `Invalid` when what it found is unusable. A host that answers is never
    ///   second-guessed by the disk.
    ///
    /// `agent_ref` is whatever the caller passed: a workspace-relative path
    /// (`agents/foo.agentic.yml`), the path without its extension, or a bare
    /// compile key. The host resolves it against what its compiler keyed.
    ///
    /// No default (B16): `Ok(None)` sends the read to the disk, which on a
    /// preview-shaped host is production's working copy under the preview's
    /// name, and on an IDE node unpromoted edits.
    async fn resolve_agent(&self, agent_ref: &str) -> Result<Option<String>, WorkspaceReadError>;

    /// The `.md` documents an analytics agent's `context:` patterns reach,
    /// read from wherever the host serves the workspace: the compiled revision
    /// the agent's own definition came from, or the working copy on a node
    /// that is reading one.
    ///
    /// - `Ok(None)` — this host does not answer (`ProjectContext`'s default
    ///   for test fakes, a host with no compile boundary). The solver then
    ///   globs the context root for them, as it did before this port existed.
    /// - `Ok(Some(documents))` — the answer, in the agent's pattern order. An
    ///   empty list is an answer too: this agent reads no documents.
    /// - `Err` — the host could not find out. `Unavailable` means come back;
    ///   it is what "not compiled yet" must arrive as. The run is not started
    ///   on an error: an agent quietly missing its documents answers anyway,
    ///   and nothing downstream can tell.
    ///
    /// `patterns` are the agent's `context:` entries verbatim. Which of them
    /// name markdown, and what they match, is the host's to decide in one
    /// place for the compiler and the reader alike.
    ///
    /// No default (B16): `Ok(None)` globs the disk, with the same hazard as
    /// [`Self::resolve_agent`].
    async fn resolve_context_documents(
        &self,
        patterns: &[String],
    ) -> Result<Option<Vec<String>>, WorkspaceReadError>;

    async fn resolve_secret(&self, var_name: &str) -> Option<String>;

    /// Persist (create or overwrite) a secret value under `var_name`.
    ///
    /// Used to write back a rotated OAuth refresh token (QuickBooks) so the
    /// next run starts from the freshest token. Defaults to an error so
    /// adapters and test fakes that don't support writes compile unchanged
    /// — the airway sink logs the failure rather than failing the run.
    async fn persist_secret(&self, _var_name: &str, _value: &str) -> Result<(), String> {
        Err("secret persistence is not supported by this context".into())
    }

    /// Workspace identifier stamped onto every run this context starts
    /// (`agentic_runs.workspace_id`). HTTP handlers + the scheduler tick
    /// pass this into `start_*_run` so out-of-process drivers (recovery
    /// loop, latency worker) can look the cached `PlatformContext` back
    /// up by id when they pick up a queued row.
    ///
    /// No default (B16): no answer is safe. The nil UUID is a real id (the
    /// local single workspace, `CLI_WORKSPACE_ID`), so a cloud host that
    /// left it to a default would stamp runs, backfill ranges and automation
    /// runs into the wrong workspace, and recovery would look them up there.
    fn workspace_id(&self) -> uuid::Uuid;

    /// Who this context acts for, when a request built it: the authenticated
    /// user and the workspace role the request resolved. `None` for a context
    /// nothing requested — a driver tick, the CLI, a test fake.
    ///
    /// Recorded on a run its request starts ([`Requester::KEY`]), so a driver
    /// in another process can rebuild the same identity rather than run the
    /// root on its own subject-less context.
    ///
    /// No default (B16): a request-built host that answered `None` would have
    /// its member's run resumed after a restart on the driver's own,
    /// org-owner-shaped identity.
    fn requester(&self) -> Option<Requester>;

    /// IANA timezone the host project resolves relative dates in, sourced
    /// from `config.yml` `timezone:`. Threaded into the solvers' "Today is …"
    /// date hint so "today"/"yesterday" match the operating timezone instead
    /// of UTC. Default `None` (UTC) so test fakes and non-Oxy adapters compile
    /// unchanged.
    fn timezone(&self) -> Option<chrono_tz::Tz> {
        None
    }

    /// Return a [`MonitorScanPort`] implementation if this context supports
    /// anomaly scanning. Default `None` so existing adapters compile unchanged.
    fn as_monitor_scan_port(&self) -> Option<&dyn MonitorScanPort> {
        None
    }

    /// Return a [`CompileDispatcher`] implementation if this context can
    /// drive `TaskSpec::Compile`. Default `None` so test fakes / adapters
    /// without the compile boundary compile unchanged.
    fn compile_dispatcher(&self) -> Option<Arc<dyn CompileDispatcher>> {
        None
    }

    /// The workspace preview this platform drives, if it is one. `None` means
    /// "not a staff dry run". With `Some`, the executor holds work the preview
    /// platform cannot see into (an `airway` step) instead of running it. See
    /// `agentic_pipeline::platform::preview`.
    ///
    /// No default (B16): a dry-run host that forgot it would run Airway
    /// against production.
    fn preview_scope(&self) -> Option<PreviewScope>;

    /// Whether this platform serves a workspace preview of any kind: a staff
    /// dry run (it has a [`Self::preview_scope`]) or a request pinned to a
    /// preview, which reads a branch and writes nothing. `false` means "not a
    /// preview". With `true` the pipeline builds no automation runner and runs
    /// no Airway step, whatever else the platform answers. See
    /// `agentic_pipeline::platform::preview`.
    ///
    /// No default (B16): the old one derived it from [`Self::preview_scope`],
    /// which a request held for a preview pin, a staging ask or a sandbox ask
    /// does not have. Such a host would get an automation runner, run Airway,
    /// write react memory, and leave its run unstamped, in the production run
    /// feed and firing notifications.
    fn is_workspace_preview(&self) -> bool;

    /// The custom app whose staging environment this platform holds writes
    /// for — a workspace preview that is a custom app's staging ask. `None`
    /// everywhere else. It only names the app in the run's stamp
    /// (`agentic_pipeline::platform::preview_stamp`); [`Self::is_workspace_preview`] decides.
    ///
    /// No default (B16): it fails closed (an unnamed app makes cancel answer
    /// 404), but it is the pair of [`Self::sandbox_environment`], and a host
    /// should state both.
    fn staging_app_id(&self) -> Option<uuid::Uuid>;

    /// The name of the sandbox (`dev-<handle>`) whose ask this platform holds
    /// writes for, when [`Self::staging_app_id`] names an app and the ask is
    /// not staging's. `None` for staging's own ask and everywhere else. It
    /// only scopes the run's stamp (`agentic_pipeline::platform::preview_stamp`) so a sandbox's run is
    /// never taken for staging's.
    ///
    /// No default (B16): a sandbox host that answered `None` would stamp its
    /// runs as staging's, so staging's ask could cancel them and the sandbox's
    /// own could not.
    fn sandbox_environment(&self) -> Option<String>;

    /// The call gate every model call of a run on this host passes
    /// (`agentic_core::llm::LlmCallGate`), asked as `LlmCallSource::AgentRun`
    /// for this host's workspace: an operator's kill switch for the org
    /// (`pause_llm_calls`) refuses the run's next call.
    ///
    /// No default (B16): an ungated client is the open answer, so a host
    /// that forgot it would keep spending a stopped org's model budget.
    fn llm_call_gate(&self) -> Arc<dyn LlmCallGate>;

    /// Whether the per-org `react_runtime` flag is on for this workspace's
    /// org. With it on, a served chat runs on the react runtime, whatever the
    /// agent's `runtime:` key says, and so does a staff dry run's agent step
    /// (the preview platform reads the previewed org's flag). `false`, the
    /// default and the answer of any host that cannot tell, keeps it on the
    /// FSM.
    async fn react_runtime_enabled(&self) -> bool {
        false
    }

    /// Whether the per-org `react_memory` flag is on for this workspace's
    /// org. With it on, a served react run reads and writes the requesting
    /// user's notes. `false`, the default and the answer of any host that
    /// cannot tell (a preview included), runs with no memory.
    async fn react_memory_enabled(&self) -> bool {
        false
    }

    /// Where a served react run stores its query results, so a table can page
    /// them later (`internal-docs/agent-engine-runtime.md`, "Results, tables
    /// and charts"). `None`, the default, stores nothing.
    fn result_archive(&self) -> Option<Arc<dyn ResultArchive>> {
        None
    }

    /// The engine a react run decides with in place of the agent's model.
    /// `None`, the default and every production host's answer, builds the
    /// agent's own `LlmEngine`. A test host returns a scripted engine here,
    /// since no model is reachable from a test; asked once per build, so a
    /// resumed run gets a fresh one.
    ///
    /// A test seam only: a production host must not override it. An engine
    /// returned here replaces the agent's model, key and thinking settings,
    /// so the run no longer answers on what the agent configured.
    #[doc(hidden)]
    fn react_engine(&self) -> Option<Box<dyn agentic_core::react::Engine>> {
        None
    }

    /// A context rebuilt at the workspace's CURRENT promoted revision, when
    /// that differs from the one this context is pinned to. `None` =
    /// unchanged, not pinned, or this host cannot rebuild.
    ///
    /// For a long-lived holder of a context — a driver that built one executor
    /// for a whole run — whose read just missed a ref the promoted revision
    /// may now serve. Without it a `NotInRevision` deferral re-asks the same
    /// pinned revision on every re-claim and can never succeed within the
    /// drive. A context returned here is pinned to the current revision, so
    /// asking it again answers `None`: a caller retries at most once.
    ///
    /// The facade answers `ProjectContext::at_current_promoted_revision` with
    /// this, as an `Arc<dyn PlatformContext>`: the piece returns the host's own
    /// type, so the host never names the facade's handle (depth E6). `Self:
    /// Sized` keeps the method out of the vtable; nothing calls it through
    /// `dyn ProjectHost`.
    async fn rebuilt_at_current_revision(&self) -> Option<Arc<Self>>
    where
        Self: Sized,
    {
        None
    }
}
