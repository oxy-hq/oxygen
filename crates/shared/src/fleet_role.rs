//! Which pod a process is, and which pods a route may run on.
//!
//! Two pure enums, here rather than in `oxy-app` so that crates BELOW it can
//! name them. `agentic-http` is the reason: it owns ~40 routes under
//! `/analytics` and `/agentic-*`, cannot import `oxy-app` (the layering forbids
//! it), and therefore could not state whether its own routes need the ide. That
//! left `oxy-app` declaring them from the outside, as four wildcard entries in a
//! hand-written table, with the per-route carve-outs that a wildcard forces.
//!
//! The process-wide fact lives here too: the one `OnceLock` holding this
//! process's role, its getter and the pure predicates over a role, plus the
//! route-pattern matcher ([`pattern_matches`]) and its tie-break
//! ([`specificity`]). They moved down from `oxy-surface-core` (`process_role`,
//! `pods::role_manifest`) so that a crate which only asks "which pod am I" or
//! "does this path match this pattern" does not need `oxy-surface-core`, and
//! `oxy-surface-core` re-exports them at those paths.
//!
//! [`IdeRouterState`] is the vocabulary half of the role router: the marker an
//! IDE-only router state carries, so an extractor below `oxy-surface-core` can
//! resolve only on IDE routes (depth E10).
//!
//! The env plumbing stays in `oxy-surface-core`: reading `OXY_ROLE`
//! (`process_role::init_process_role_from_env*`, which writes the cell through
//! [`set_process_role`]), and the route declarations and `classify`.

use std::sync::OnceLock;

/// The router state of routes that run only on a pod with a working copy.
///
/// `oxy_server::router::IdeState` implements it and `FleetState` does not, so an
/// extractor that reaches for the working copy (`WorkspaceManagerWorkingCopy`,
/// in `oxy_workspace_request::workspace_manager` since domain S7-3a, and the
/// only one since S7-5 deleted oxy's twin) is implemented for `S: IdeRouterState` and a
/// handler that asks for one cannot be mounted on a fleet route: the router does
/// not compile. A marker trait rather than a generic `IdeState<S>` wrapper,
/// because the wrapper would make `oxy-server`'s `FromRef` impls for its
/// wrapped state foreign on both sides (the orphan rule).
///
/// **Sealed by a guard, not by the type system.** Rust cannot restrict a
/// kernel trait's impls to one downstream crate, and any surface that
/// implemented this on its own state could take a working-copy extractor on a
/// FleetOk route. `oxy-guards`' `ide_router_state_impls` lists every impl in
/// `crates/` (oxy-server's `IdeState`, plus two test-only states) and fails on
/// any other (domain S7-3a-2). Do not implement it anywhere else.
pub trait IdeRouterState {}

/// Marker inserted by the workspace middleware when a serve replica
/// refuses to fall through to FS. The workspace-manager extractors
/// (`oxy_workspace_request::workspace_manager`; `oxy`'s, until domain S7-5)
/// promote it to a structured rejection
/// so handlers don't have to know about role-aware short-circuiting.
///
/// Kernel vocabulary since depth G4b (wave G): `oxy-workspace-runtime`'s
/// middleware inserts it and the extractors read it, so it lives below
/// both. It was a private type of the middleware's module before.
#[derive(Clone)]
pub struct NeedsRecompileMarker {
    pub workspace_id: uuid::Uuid,
}

/// Which workspace capability is unavailable, for the one case the status code
/// cannot express on its own. Exactly one value is emitted:
///   - `workspace-materializing`: the ide owns this workspace but its working
///     copy is not on disk yet (pod restart / rolling update, before the volume
///     is populated). It rides a `503` and means "not ready yet, retry" — NOT
///     the ide-down `502` below, where the ide is unreachable rather than
///     un-warmed. Produced by `workspaces::handlers` and `workspace_context`,
///     read by the FE's `isWorkspaceMaterializingError`.
///
/// The ide-down `502` does NOT carry this header. It used to split into
/// `workspace-{runtime,editing}` from a hand-written path table in
/// `role_manifest`, but nothing consumed the distinction — the FE banner keys
/// off `x-oxy-required-role` alone (see `ideHealth.ts`) — so the table was
/// pure drift risk. `oxy_server::ide_proxy::forward_to_ide_opt` already WARNs with the failing `url`,
/// which is the signal ops actually had.
// `oxy-api-workspaces`' details and `oxy-workspace-runtime`'s workspace
// middleware raise the "materializing" 503 with it; it was
// the ide relay's (then `oxy_surface_core::pods::ide_proxy`) until depth E10.
pub const HEADER_UNAVAILABLE: &str = "x-oxy-unavailable";

/// Process-role for this server.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    /// Singleton owning the workspace FS + git working tree.
    Ide,
    /// Stateless fleet replica.
    Serve,
    /// Queue drainer. Today has only `/healthz` over HTTP.
    Worker,
    /// Single-process all-in-one. Accepts every route.
    All,
}

impl Role {
    pub fn as_str(self) -> &'static str {
        match self {
            Role::Ide => "ide",
            Role::Serve => "serve",
            Role::Worker => "worker",
            Role::All => "all",
        }
    }
}

/// Which pods may serve a route.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RouteRole {
    IdeOnly,
    FleetOk,
    WorkerOnly,
}

impl RouteRole {
    pub fn as_str(self) -> &'static str {
        match self {
            RouteRole::IdeOnly => "ide-only",
            RouteRole::FleetOk => "fleet-ok",
            RouteRole::WorkerOnly => "worker-only",
        }
    }

    /// Whether a process of `process_role` may serve a route of `self`.
    /// Notably FleetOk is accepted by Worker too: kubelet health probes
    /// must succeed on every role.
    pub fn accepted_by(self, process_role: Role) -> bool {
        match (self, process_role) {
            (_, Role::All) => true,
            (RouteRole::IdeOnly, Role::Ide) => true,
            (RouteRole::FleetOk, Role::Ide | Role::Serve | Role::Worker) => true,
            (RouteRole::WorkerOnly, Role::Worker) => true,
            _ => false,
        }
    }
}

/// One route's declared role, as a crate states it about its OWN routes.
///
/// `path` is relative to wherever the router is nested — the mounting crate
/// prepends its prefix. That is what lets a sub-router declare per-route
/// instead of being covered by a wildcard from outside.
#[derive(Clone, Copy, Debug)]
pub struct RouteRoleDecl {
    /// HTTP method, or `"*"` for any.
    pub method: &'static str,
    /// Path relative to the mount point, e.g. `"/runs/{run_id}"`.
    pub path: &'static str,
    pub role: RouteRole,
}

/// This process's role. Exactly one cell in the process: written once, by
/// `oxy_surface_core::process_role::init_process_role_from_env*`, through
/// [`set_process_role`].
static PROCESS_ROLE: OnceLock<Role> = OnceLock::new();

/// Record this process's role. The first write wins and a later one is
/// refused (returned as `Err(role)`), as `OnceLock::set` does: a process has
/// exactly one role.
pub fn set_process_role(role: Role) -> Result<(), Role> {
    PROCESS_ROLE.set(role)
}

/// This process's role, or `All` when none was recorded (a test, a CLI
/// command that never initialised it).
pub fn current_process_role() -> Role {
    *PROCESS_ROLE.get().unwrap_or(&Role::All)
}

pub fn role_owns_workspace_files(role: Role) -> bool {
    matches!(role, Role::Ide | Role::All)
}

pub fn process_can_compile() -> bool {
    role_owns_workspace_files(current_process_role())
}

pub fn role_runs_inprocess_workers(role: Role) -> bool {
    !matches!(role, Role::Serve)
}

/// Whether this process may write the workspace filesystem: only one that owns
/// the workspace files (`Ide`, or `All` in single-process mode). This was
/// `role != Serve`, which let a `worker` through, so a write a worker reached
/// went to a checkout that process does not have.
pub fn process_is_fs_writable() -> bool {
    role_owns_workspace_files(current_process_role())
}

/// Whether `path` matches the route `pattern`, segment by segment: a literal
/// segment matches itself, `{param}` matches any one non-empty segment, and a
/// trailing `{*rest}` matches one or more remaining segments. The route
/// classifier (`oxy_surface_core::pods::role_manifest`), the previews read-only
/// table and the factory-access table all match with this one function, and
/// rank the declarations that match with [`specificity`].
pub fn pattern_matches(pattern: &str, path: &str) -> bool {
    let mut pat = pattern.trim_start_matches('/').split('/');
    let mut req = path.trim_start_matches('/').split('/');
    loop {
        match (pat.next(), req.next()) {
            (None, None) => return true,
            (Some(_), None) | (None, Some(_)) => return false,
            (Some(p), Some(r)) => {
                if is_rest_wildcard(p) {
                    return !r.is_empty();
                }
                if is_param(p) {
                    if r.is_empty() {
                        return false;
                    }
                    continue;
                }
                if p != r {
                    return false;
                }
            }
        }
    }
}

/// How specific a declaration is, for picking between two that both match.
///
/// Literal segments are the measure. `/secrets/env` and `/secrets/{id}` both
/// match `/secrets/env`, and the rank this replaced could not tell them apart:
/// it scored only "has no `{*}`" and "names a method", so the two tied and
/// `>` kept whichever was mounted first. Both real collisions in the tree
/// happened to be mounted literal-first, so classification was correct by
/// accident — reordering a mount would have flipped `/secrets/env` to FleetOk
/// and let a replica with no working copy answer it.
///
/// `{*rest}` still loses to everything, and an exact method still breaks a tie
/// between two equally literal patterns.
pub fn specificity(decl_method: &str, pattern: &str) -> u32 {
    let literal_segments = pattern
        .split('/')
        .filter(|seg| !seg.is_empty() && !seg.starts_with('{'))
        .count() as u32;
    (u32::from(!pattern.contains("{*")) << 16)
        | (literal_segments << 1)
        | u32::from(decl_method != "*")
}

fn is_param(seg: &str) -> bool {
    seg.starts_with('{') && seg.ends_with('}') && !seg.starts_with("{*")
}

fn is_rest_wildcard(seg: &str) -> bool {
    seg.starts_with("{*") && seg.ends_with('}')
}

/// The global driver's default tick interval, in seconds: how often
/// `oxy-commands`' `drivers::recovery` loop runs when
/// `OXY_INPROC_GLOBAL_WORKER_INTERVAL_SECS` is unset or invalid. In the kernel
/// since domain S3 B2 (out of `oxy_workspace_runtime::driver_ctx`, which
/// re-exports it), so a surface that reasons about the driver's cadence (the
/// experiment status's staleness window) and the driver itself name one value
/// without naming the workspace runtime.
pub const DEFAULT_INPROC_GLOBAL_WORKER_INTERVAL_SECS: u64 = 30;
