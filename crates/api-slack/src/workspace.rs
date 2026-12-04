//! Opening the workspace a Slack message runs against.
//!
//! One function, because resolution and execution were each constructing their
//! own. `/slack/events` is `FleetOk`, so both run on stateless replicas with no
//! working copy: a manager built from `config.yml` there carries an empty
//! `Config` — no `databases:`, no `models:` — and the run answers from nothing.
//! Reading the compile boundary first is what makes the reply correct, and doing
//! it in one place is what makes the agent that was *chosen* and the run that
//! *executes* it agree on a revision.
//!
//! A Slack message carries no branch context, so the hint is always `None`: the
//! promoted default-branch revision.

use oxy_compile::CompiledRevisions;
use oxy_config::workspace_origin::OnMissing;
use oxy_config::workspace_source::{
    IfStoreUnavailable, OpenConfig, OpenSecrets, OpenWorkspaceById, OpenedWorkspace,
    WorkspaceOpener,
};
use oxy_shared::errors::OxyError;
use uuid::Uuid;

/// What a Slack read or run opens its workspace through: the compile
/// boundary's read port (domain S2-f2b) and the workspace opener (domain
/// S7-3b(vi)), both wired by `oxy-server`.
#[derive(Clone, Copy)]
pub struct SlackOpen<'a> {
    pub revisions: &'a dyn CompiledRevisions,
    pub opener: &'a dyn WorkspaceOpener,
}

/// The workspace for a Slack-initiated read or run, with its `Origin` recorded
/// so every boundary read downstream uses the revision resolved here rather
/// than deriving its own.
///
/// The root working copy is resolved inside the opener
/// ([`WorkspaceOpener::open_working_copy_by_id`]), as `resolve_workspace_path`
/// was here before; the config is read from the resolved revision, or from the
/// working copy when there is none. `caller` only labels the debug log.
pub async fn open_workspace(
    open: SlackOpen<'_>,
    workspace_id: Uuid,
    caller: &'static str,
) -> Result<Box<dyn OpenedWorkspace>, OxyError> {
    // Resolve which revision this read is pinned to; the manager loads the
    // config from it, or from the working copy when there is none.
    let revision_id = open
        .revisions
        .resolve_request_revision(workspace_id, None)
        .await;
    tracing::debug!(%workspace_id, ?revision_id, caller, "slack workspace manager");

    // The workspace's secrets in oxydb first, then the environment — the same
    // store the request middleware and the queued-run builders hand their
    // managers, and opening fails if it cannot be built. With an
    // environment-only store, on a replica a warehouse whose credentials are
    // workspace secrets (a ClickHouse `host_var`) resolves to nothing.
    open.opener
        .open_working_copy_by_id(OpenWorkspaceById {
            workspace_id,
            config: OpenConfig::Read {
                revision_id,
                on_missing: OnMissing::Empty,
            },
            secrets: OpenSecrets::DatabaseWithEnvFallback {
                withheld: Default::default(),
                if_unavailable: IfStoreUnavailable::Fail,
            },
        })
        .await
        .map_err(|e| {
            let e = e.into_config_error();
            OxyError::from_kind(e.kind(), e.to_string())
        })
}
