//! The workspace-manager publisher: what a workspace middleware leaves on a
//! request for the extractors to read.
//!
//! The extractors themselves are `oxy_workspace_request::workspace_manager`'s
//! (domain S7-3a), typed over the `oxy_config::workspace_source` ports, so a
//! surface takes them without naming `oxy`. This module held oxy's concrete
//! twins (`WorkspaceManagerReadOnly`, `WorkspaceManagerWorkingCopy`, their
//! `WorkspaceManagerMissing` rejection and `ScanInputs`; depth G4b/G5b) until
//! domain S7-5 deleted them, once no handler took them. What is left is the
//! publisher, beside the manager it publishes.

use std::sync::Arc;

use super::manager::WorkspaceManager;
use crate::config::{ReadOnly, WorkingCopy};

/// Publish a workspace manager for the request extractors: the read-only
/// source and the secret write port always, and the working copy only when
/// `owns_files`. The one publisher both the opener's `OpenedWorkspace::install`
/// and oxy-server's `local_context` call.
///
/// Each capability goes out as its `oxy_config::workspace_request_values`
/// port value, which `oxy_workspace_request::workspace_manager` reads. The
/// read-only extractor reads its own value rather than downgrading the
/// working copy, so a process that owns no files (a fleet replica) still
/// serves every read-only handler, and a capability left unpublished 503s
/// every handler that takes it, from the first request.
///
/// The secret write port (`publish_secret_writes`, domain S7-3b(v)) goes out
/// beside the read-only source on every request, for the handlers that store a
/// secret (`oxy_workspace_request::workspace_manager::WorkspaceSecretWriter`).
pub fn publish_manager(
    extensions: &mut http::Extensions,
    manager: WorkspaceManager<WorkingCopy>,
    owns_files: bool,
) {
    let read_only: WorkspaceManager<ReadOnly> = manager.clone().into_read_only();
    oxy_config::workspace_request_values::publish_read_only(
        extensions,
        Arc::new(read_only.clone()),
    );
    oxy_config::workspace_request_values::publish_secret_writes(extensions, Arc::new(read_only));
    if owns_files {
        oxy_config::workspace_request_values::publish_working_copy(extensions, Arc::new(manager));
    }
}
