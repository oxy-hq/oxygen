//! What the custom-app gate admitted a request as: the workspace row it
//! resolved, the authenticated caller, the project and the staging pin (`None`
//! on every live request).
//!
//! In the kernel since domain S3 B1, generic over the workspace row so it names
//! no entity: `oxy-custom-apps` builds it (`CustomAppContext::gated`) and
//! `oxy-workspace-runtime` reads it, and the two sit side by side, so the type
//! needs a home both reach. Each names it at the row it holds,
//! `GatedCaller<'_, entity::workspaces::Model>`, through the `GatedCaller`
//! alias in `oxy_host_dispatch::gate_response` and in
//! `oxy_workspace_runtime::custom_apps_gates`.
//!
//! **Built in one place.** Its one constructor, `from_gate`, has one production
//! caller, `oxy_custom_apps::gate::CustomAppContext::gated`, and every surface
//! that ran the gate asks the context for it. `staging_pin` picks the
//! result-cache partition ([`crate::pin_scope`]), so a second constructor that
//! read the pin from somewhere else would serve a branch's answer to live
//! users; `oxy-guards`' `gated_caller_has_one_constructor` fails the build on
//! one. The fields are private for the same reason.

use uuid::Uuid;

/// The gate's admitted caller as plain fields, over the workspace row `W`.
pub struct GatedCaller<'a, W> {
    workspace: &'a W,
    user_id: Uuid,
    project_id: Uuid,
    staging_pin: Option<Uuid>,
}

// By hand, not derived: a derive would bound `W: Clone`, and the row is held
// by reference.
impl<W> Clone for GatedCaller<'_, W> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<W> Copy for GatedCaller<'_, W> {}

impl<'a, W> GatedCaller<'a, W> {
    /// The gate's answer as plain fields. Call it only from
    /// `CustomAppContext::gated` (see the module doc).
    pub fn from_gate(
        workspace: &'a W,
        user_id: Uuid,
        project_id: Uuid,
        staging_pin: Option<Uuid>,
    ) -> Self {
        Self {
            workspace,
            user_id,
            project_id,
            staging_pin,
        }
    }

    pub fn workspace(&self) -> &'a W {
        self.workspace
    }

    pub fn user_id(&self) -> Uuid {
        self.user_id
    }

    pub fn project_id(&self) -> Uuid {
        self.project_id
    }

    pub fn staging_pin(&self) -> Option<Uuid> {
        self.staging_pin
    }
}

/// What a `503 semantic_branch_not_ready` says: the environment that is
/// refused, the commit it waits on (`""` when none was recorded) and the way
/// out. The gate (`oxy_custom_apps::gate::CustomAppContext::render`) fills it
/// and each surface answers it with `oxy_host_dispatch::gate_response`.
/// In the kernel since domain CA9, beside the gate's other answer.
#[derive(Debug, Clone, Copy)]
pub struct NotReady<'a> {
    pub environment: &'a str,
    pub git_sha: &'a str,
    pub fix: &'a str,
    /// The pin is refused because the environment's `planes` do not parse.
    /// That is not retryable, so `gate_response::pin_refused` answers it the
    /// `409` every reader of an unreadable row answers, not this `503`.
    pub planes_unreadable: bool,
}
