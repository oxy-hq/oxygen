//! The workspace host: the paths, compiled artifacts, integrations, secrets
//! and side-effect reviews a run asks of the workspace it runs in.
//!
//! One of the three pieces `agentic_automation::WorkspaceContext` is made of,
//! each in the crate that owns its types: [`WorkspaceHost`] here,
//! `agentic_connector::ConnectorProvider` and
//! `oxy_airlayer_compat::query::SemanticWorkspace`. A host (`oxy-workspace-runtime`)
//! implements the three pieces and gets `WorkspaceContext` from
//! automation's blanket impl, so it does not depend on the automation domain
//! (depth E7).

use std::path::{Path, PathBuf};

use crate::step_review::{HttpReview, SqlReview};

/// Why a workspace read failed, when the caller has to tell the two apart.
///
/// Three answers, because a read can fail three ways and they want three
/// statuses:
///
/// - `Missing` — not in the workspace. 404.
/// - `Invalid` — it IS here and does not parse. 422. A permanent condition;
///   calling it retryable tells a client to come back for a file that will
///   never load, and removes the only status that could say "your YAML is
///   broken".
/// - `Unavailable` — this node could not look. 503.
///
/// Reporting `Unavailable` as `Missing` tells a caller their automation does
/// not exist because a database blipped; reporting `Invalid` as `Unavailable`
/// tells them to retry a typo. The host must label by the SHAPE of the
/// failure, never by which call site produced it — the first version of this
/// inferred `Unavailable` from position and swept both other shapes into it.
///
/// A plain enum, not `oxy`'s `ArtifactError`: the agentic crates must not
/// depend on the platform (see `backend-architecture.md`).
///
/// `From<String>` / `From<&str>` land on `Missing`, so a host that cannot tell
/// the two apart keeps today's behaviour rather than over-claiming that a
/// failure is worth retrying.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkspaceReadError {
    Missing(String),
    Invalid(String),
    Unavailable(String),
}

impl WorkspaceReadError {
    /// Whether the caller should come back rather than conclude anything.
    pub fn is_unavailable(&self) -> bool {
        matches!(self, Self::Unavailable(_))
    }

    /// Whether the artifact is present and unusable — the caller's content
    /// problem, and not worth a retry.
    pub fn is_invalid(&self) -> bool {
        matches!(self, Self::Invalid(_))
    }
}

impl std::fmt::Display for WorkspaceReadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Missing(m) | Self::Invalid(m) | Self::Unavailable(m) => f.write_str(m),
        }
    }
}

impl std::error::Error for WorkspaceReadError {}

impl From<String> for WorkspaceReadError {
    fn from(message: String) -> Self {
        Self::Missing(message)
    }
}

impl From<&str> for WorkspaceReadError {
    fn from(message: &str) -> Self {
        Self::Missing(message.to_string())
    }
}

/// Resolved integration credentials ready for use.
///
/// The pipeline layer resolves secrets and passes plain values.
#[derive(Debug, Clone)]
pub enum IntegrationConfig {
    Omni {
        base_url: String,
        api_key: String,
    },
    Looker {
        base_url: String,
        client_id: String,
        client_secret: String,
    },
}

/// Where [`ContextRoot::absent`] points: an absolute path that is not there.
///
/// Absolute is the point. A relative root, the empty path included, is joined
/// onto every `context:` glob and agent ref and so resolves against the
/// process's current directory: whatever happens to be beside the server
/// binary, read as the workspace's context.
pub const ABSENT_CONTEXT_ROOT: &str = "/nonexistent/oxy-context-root-absent";

/// [`ContextRoot::fs`] was handed the empty path.
///
/// A refusal rather than a quiet default, because the empty path is not
/// "no directory": `Path::new("").join("**/*.sql")` is `**/*.sql`, a glob over
/// the process's current directory. A host with no root says so with
/// [`ContextRoot::absent`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error(
    "a context root cannot be the empty path: it would resolve `context:` globs \
     against the process's current directory"
)]
pub struct EmptyContextRoot;

/// The directory an agent's `context:` globs resolve against.
///
/// FS-backed hosts (the IDE working copy) return their workspace path with no
/// guard. A stateless host (the serve fleet, which has no working copy)
/// materialises the compiled context entities into a tempdir and returns a
/// guard that owns it. `path()` is valid only while the `ContextRoot` is alive,
/// so the caller MUST keep it in scope until context resolution (glob +
/// semantic-catalog load) has finished.
///
/// The path is never empty: [`Self::fs`] refuses it, and a host with no root
/// returns [`Self::absent`], which resolves nothing.
pub struct ContextRoot {
    path: PathBuf,
    // Opaque so this crate needn't depend on `tempfile`; the host boxes the
    // `TempDir` guard in here and it drops (cleaning up) with the `ContextRoot`.
    _guard: Option<Box<dyn std::any::Any + Send + Sync>>,
    /// The compiled revision this root was materialised from, or `None` for a
    /// working copy. See [`ContextRoot::revision`].
    revision: Option<uuid::Uuid>,
}

impl ContextRoot {
    /// Resolve context from an on-disk workspace path (IDE / shared-FS).
    ///
    /// Refuses the empty path ([`EmptyContextRoot`]): it would glob the
    /// process's current directory. A host with no path uses [`Self::absent`].
    pub fn fs(path: PathBuf) -> Result<Self, EmptyContextRoot> {
        if path.as_os_str().is_empty() {
            return Err(EmptyContextRoot);
        }
        Ok(Self {
            path,
            _guard: None,
            revision: None,
        })
    }

    /// No context on this node: [`ABSENT_CONTEXT_ROOT`], an absolute path
    /// that is not there, so every glob resolves nothing and every agent ref
    /// reads as not found — never a read relative to the current directory.
    pub fn absent() -> Self {
        Self {
            path: PathBuf::from(ABSENT_CONTEXT_ROOT),
            _guard: None,
            revision: None,
        }
    }

    /// Resolve context from a materialised tempdir; `guard` owns it for the
    /// `ContextRoot`'s lifetime (typically a `tempfile::TempDir`).
    ///
    /// `revision_id` is the revision the tempdir was materialised FROM, and it
    /// is required rather than optional because a caller that caches anything
    /// derived from this root must key it by that revision — see
    /// [`Self::revision`].
    pub fn materialised(
        path: PathBuf,
        guard: Box<dyn std::any::Any + Send + Sync>,
        revision_id: uuid::Uuid,
    ) -> Self {
        Self {
            path,
            _guard: Some(guard),
            revision: Some(revision_id),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Which layer source this root represents: `Some(revision)` for a
    /// materialised compiled revision, `None` for a working copy.
    ///
    /// This is the bit `oxy_airlayer_compat::query::SemanticWorkspace::semantic_engine_cache` deliberately
    /// does NOT hand out — its doc says the source "only the caller knows,
    /// because it depends on the path that caller scans". This accessor is how
    /// the caller knows: it scanned *this* root, so this root reports the
    /// source. Feed it to `EngineKey::for_source` / `LayerKey::for_source`.
    ///
    /// Getting it wrong is a staleness bug rather than a crash: caching an
    /// engine built from revision A under a working-copy key serves it for
    /// revision B, so a promote appears not to take effect.
    pub fn revision(&self) -> Option<uuid::Uuid> {
        self.revision
    }
}

/// What a run reads from, and asks of, the workspace it runs in, beyond its
/// connectors and its semantic layer.
///
/// Implemented by the host for its project context; test fakes implement
/// `agentic_automation::WorkspaceContext` directly instead.
#[async_trait::async_trait]
pub trait WorkspaceHost: Send + Sync {
    /// Root path of the workspace/project, when this process holds one.
    ///
    /// `None` on a stateless replica. The callers that resolve a ref against it
    /// and then OPEN the result — `sql_file`, `resolve_pipeline_ref`,
    /// the builder revert — genuinely cannot run there, and saying so beats
    /// resolving against a directory that is not present and failing with
    /// "No such file or directory" on a path the customer never wrote.
    ///
    /// It is NOT the semantic scan directory. [`Self::context_root`] is, and it
    /// serves the compiled boundary on a node with no files.
    fn workspace_path(&self) -> Option<&Path>;

    /// Directory an agent's `context:` globs resolve against. Defaults to the
    /// on-disk workspace path; the host adapter overrides it to materialise the
    /// compiled context from the boundary on a stateless replica that has no
    /// working copy. The returned guard must outlive context resolution.
    ///
    /// The default filters by `is_dir()` (`oxy-guards`'
    /// `workspace_path_needs_is_dir`): a declared working copy that is not on
    /// this node resolves like none at all, to [`ContextRoot::absent`], which
    /// resolves nothing. Never the empty path: that would glob the process's
    /// current directory. Both production hosts override this.
    async fn context_root(&self) -> ContextRoot {
        self.workspace_path()
            .filter(|p| p.is_dir())
            .and_then(|p| ContextRoot::fs(p.to_path_buf()).ok())
            .unwrap_or_else(ContextRoot::absent)
    }

    /// Directory a run that WRITES workspace files works in: the Builder's
    /// project root. Never a materialised revision on a node that holds the
    /// working copy, because that tempdir is a cache shared by every analytics
    /// run of the revision; an edit written there is lost to the user and read
    /// back as the revision's context. Defaults to [`Self::context_root`] for
    /// hosts whose context root already is the working copy (or a preview's
    /// held root); the host adapter overrides it where they differ.
    async fn working_root(&self) -> ContextRoot {
        self.context_root().await
    }

    async fn get_integration(&self, name: &str) -> Result<IntegrationConfig, String>;

    /// Fetch a project secret by name (Oxy Secrets, falling back to env var).
    ///
    /// Used by the `http_request` task to inject credentials into headers/body.
    /// Defaults to `None` so existing impls (test fakes) need no change; the real
    /// host adapter overrides it to forward to the `SecretsManager`. (Named
    /// distinctly from the pipeline `ProjectContext::resolve_secret` so a type
    /// implementing both traits has no ambiguous call.)
    async fn fetch_secret(&self, _name: &str) -> Option<String> {
        None
    }

    /// Store (upsert) a project secret — used by `http_request`'s
    /// `persist_to_secret` to write a rotated OAuth refresh token back to the
    /// secret store (mirrors the Airway Intuit source). Defaults to an error so
    /// only hosts with real secret storage allow it.
    async fn store_secret(&self, _name: &str, _value: &str) -> Result<(), String> {
        Err("secret persistence is not supported in this context".to_string())
    }

    /// Review an `execute_sql` step's SQL — rendered, exactly as it would run —
    /// before any connector is built for `database`.
    ///
    /// Defaults to [`SqlReview::Proceed`], and every production host keeps the
    /// default: the only override is the workspace-preview platform, which holds
    /// writes (see [`SqlReview`]). `Err` fails the step; a host that cannot
    /// decide must never fall back to running the SQL.
    async fn review_sql(&self, _database: &str, _sql: &str) -> Result<SqlReview, String> {
        Ok(SqlReview::Proceed)
    }

    /// Review an `http_request` step — method upper-cased, URL rendered —
    /// before the request is built. Defaults to [`HttpReview::Proceed`]; see
    /// [`Self::review_sql`] for who overrides it.
    async fn review_http(&self, _method: &str, _url: &str) -> HttpReview {
        HttpReview::Proceed
    }

    /// The tenant an `http_request` step's outbound call is counted against
    /// by the per-host circuit breaker (`oxy_http::SendGuarded::send_guarded_for`):
    /// the workspace's id. The step's host is one the workspace chose, so its
    /// failures must stop only this workspace's calls to it.
    ///
    /// Named apart from `ProjectHost::workspace_id`, which a type implementing
    /// both traits would otherwise call ambiguously. `None`, the default, is a
    /// host with no workspace row (the CLI, test fakes): the step then sends
    /// in the breaker's budget for configured hosts. Both production hosts
    /// override it.
    fn egress_tenant(&self) -> Option<uuid::Uuid> {
        None
    }

    async fn list_automation_files(&self) -> Result<Vec<PathBuf>, String>;

    /// Read the raw YAML content of an automation file.
    ///
    /// The error distinguishes "not in this workspace" from "this node could
    /// not look" — see [`WorkspaceReadError`]. The HTTP route answers 404 for
    /// the first and 503 for the second.
    async fn resolve_automation_yaml(
        &self,
        automation_ref: &str,
    ) -> Result<String, WorkspaceReadError>;

    /// Compile-boundary hook for an airway pipeline (`.airway.yml`) body,
    /// keyed by its workspace-relative `pipeline_ref`.
    ///
    /// `Ok(Some(yaml))` — the host served the pipeline from its compiled
    /// `airway_pipelines` rows; the caller parses that string and never
    /// touches the filesystem. This is what lets the durable worker fleet
    /// (stateless, no working copy) run a pipeline at all.
    ///
    /// `Ok(None)` (the default) — "read the workspace filesystem". Covers hosts
    /// that don't participate in the compile boundary (test fakes, CLI) *and*
    /// the host's own fall-through cases (unpromoted workspace, draft branch,
    /// no matching row). The FS read + its containment guard live in one place
    /// on the caller side:
    /// `agentic_pipeline::pipeline_ref::load_pipeline_yaml`.
    ///
    /// `Err` — the boundary could not be *asked*: a lookup error, not an
    /// answer. This is a `Result` rather than an `Option` for exactly that
    /// distinction. While it was one, a host had no way to say "I don't know"
    /// and had to report a database blip as `None`, which reads as "nothing is
    /// compiled here" — so a retryable condition became a terminal run on a
    /// replica with no working copy to fall back to. An `Option` cannot carry
    /// the difference between *absent* and *unknown*, and every caller that
    /// has to guess gets it wrong in the direction of the cheerful answer.
    ///
    /// Mirrors `ProjectContext::resolve_agent`, the same hook shape for
    /// `.agentic.yml`.
    async fn resolve_pipeline_yaml(&self, _pipeline_ref: &str) -> Result<Option<String>, String> {
        Ok(None)
    }

    /// The promoted revision this context reads compiled artifacts from, if it
    /// reads any.
    ///
    /// The one thing [`Self::resolve_pipeline_yaml`]'s `Ok(None)` cannot say.
    /// That value carries two facts a caller has to act on differently:
    ///
    /// * *there is no boundary answer here* — nothing is promoted, this is a
    ///   draft branch, or the host does not do the boundary at all. Another
    ///   node or another moment may well answer, so the read is **retryable**.
    /// * *the boundary answered, for a real revision, and the ref is not in
    ///   it* — the file is uncommitted, was never compiled, or was removed.
    ///   No amount of waiting fixes that.
    ///
    /// Collapsing the two is how an airway run whose pipeline existed only in
    /// the IDE's working copy was deferred every 30 seconds for thirteen hours
    /// while its run sat in `running`: the submit resolved the ref from the
    /// filesystem on the node that holds the checkout, and the stateless
    /// worker that claimed it read the promoted revision, correctly found
    /// nothing, and reported it as "could not answer".
    ///
    /// `None` — the default — keeps every existing host (test fakes, the CLI,
    /// local mode) on the retryable reading it has today.
    fn compiled_revision(&self) -> Option<uuid::Uuid> {
        None
    }

    /// Ask the host to compile and promote this workspace, because a caller
    /// found a ref the promoted revision does not serve and this node holds no
    /// working copy to read instead.
    ///
    /// Returns whether the host **took** the request — not whether a compile
    /// ran. A host that queues compiles dedupes and backs off on its own, so
    /// `true` means only "there is a compile queue and it has been told"; the
    /// caller may then say "a compile has been requested" and nothing stronger.
    ///
    /// Only an interactive request may call this. A queue claim or a schedule
    /// tick repeats on a timer, and a ref that is simply gone would then buy a
    /// fresh revision on every repeat — see
    /// `agentic_pipeline::airway_request`, which is the one caller.
    ///
    /// `false` — the default — is every host with no compile queue to ask: test
    /// fakes, the CLI, a workspace preview.
    async fn request_compile(&self) -> bool {
        false
    }

    /// Read a `.sql` file's body from the compile boundary, keyed by its
    /// workspace-relative path.
    ///
    /// Same three-way contract as [`Self::resolve_pipeline_yaml`] above, and
    /// for the same reasons — see that doc for the full argument about why
    /// `Err` is distinct from `Ok(None)`. In short: `Ok(Some(sql))` came from
    /// Postgres and touched no filesystem; `Ok(None)` means "read the working
    /// copy"; `Err` means the boundary could not be *asked*, and must not fall
    /// through to a filesystem this node may not have.
    ///
    /// **The key must be the walker's normalized rel-path** — forward slashes,
    /// no `./` prefix — because that is what `verified_queries.file_path`
    /// holds. `step_executor` normalizes before calling; a `./`-prefixed ref
    /// reaching here would miss a row that exists and silently degrade to the
    /// instance affinity this hook removes.
    ///
    /// **The `Err` arm trades availability for consistency, deliberately.**
    /// Unlike the pipeline path's typed `PipelineRefError::Unavailable`, this
    /// returns a bare `String` with no retryable signal, and the root
    /// automation task is enqueued with `policy: None` (see this crate's
    /// `CLAUDE.md`), so nothing re-attempts it. A transient DB blip on a node
    /// that *does* hold the working copy therefore fails a step that would
    /// previously have read the file successfully. That is the intended
    /// direction: a run that silently read a stale or instance-local file is
    /// worse than one that fails visibly. If this becomes a practical problem,
    /// the fix is a typed error here, not a fall-through.
    ///
    /// Defaults to `Ok(None)` so test fakes and the CLI keep their existing
    /// filesystem behaviour without implementing it.
    async fn resolve_sql_file(&self, _sql_ref: &str) -> Result<Option<String>, String> {
        Ok(None)
    }
}

#[cfg(test)]
#[path = "workspace_host_tests.rs"]
mod tests;
