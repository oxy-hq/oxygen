//! What a workspace publisher leaves on a request for the workspace-manager
//! extractors to read (domain S7-3a).
//!
//! The extractors live in `oxy-workspace-request` (T1), and the publishers
//! (`oxy`'s `OpenedWorkspace::install` and oxy-server's `local_context`) may
//! not name that crate, so both sides meet here, in the kernel: the writer and
//! the readers share one private key per capability and cannot disagree on
//! it, as `oxy_shared::workspace_request_facts` does for its fact.
//!
//! Two keys, one per capability, never one value downgraded into the other:
//! the read-only extractor reads its own, so a process that publishes no
//! working copy (a fleet replica) still serves every read-only handler.

use std::sync::Arc;

use crate::workspace_source::{WorkingCopySource, WorkspaceSecretWrites, WorkspaceSource};

#[derive(Clone)]
struct ReadOnlyKey(Arc<dyn WorkspaceSource>);

#[derive(Clone)]
struct WorkingCopyKey(Arc<dyn WorkingCopySource>);

#[derive(Clone)]
struct SecretWritesKey(Arc<dyn WorkspaceSecretWrites>);

/// Publish the read-only source: every request a workspace middleware
/// resolves gets one.
pub fn publish_read_only(extensions: &mut http::Extensions, source: Arc<dyn WorkspaceSource>) {
    extensions.insert(ReadOnlyKey(source));
}

/// Publish the working copy: only on a process that owns the workspace's
/// files.
pub fn publish_working_copy(extensions: &mut http::Extensions, source: Arc<dyn WorkingCopySource>) {
    extensions.insert(WorkingCopyKey(source));
}

/// The read-only source a publisher left, if any.
pub fn read_only(extensions: &http::Extensions) -> Option<Arc<dyn WorkspaceSource>> {
    extensions.get::<ReadOnlyKey>().map(|key| key.0.clone())
}

/// The working copy a publisher left, if any.
pub fn working_copy(extensions: &http::Extensions) -> Option<Arc<dyn WorkingCopySource>> {
    extensions.get::<WorkingCopyKey>().map(|key| key.0.clone())
}

/// Publish the workspace's secret write port (domain S7-3b(v)): beside the
/// read-only source on every request, because writing a secret needs no
/// files, and the source itself hands out only the read side.
pub fn publish_secret_writes(
    extensions: &mut http::Extensions,
    writes: Arc<dyn WorkspaceSecretWrites>,
) {
    extensions.insert(SecretWritesKey(writes));
}

/// The secret write port a publisher left, if any.
pub fn secret_writes(extensions: &http::Extensions) -> Option<Arc<dyn WorkspaceSecretWrites>> {
    extensions.get::<SecretWritesKey>().map(|key| key.0.clone())
}
