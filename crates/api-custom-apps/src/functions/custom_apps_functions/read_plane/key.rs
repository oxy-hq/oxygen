//! A cached result's key and the entry stored under it.
//!
//! The key holds everything that can change what a run answers to this
//! caller (`internal-docs/custom-app-function-read-plane.md`, "Correctness
//! rules"): the project first, then the app, the environment and the
//! semantic pin it reads, the build, the function, who is asking, and what
//! they sent. Two callers share an entry only when every one of those is
//! equal.

use std::time::Instant;

use bytes::Bytes;
use oxy_shared::read_plane::ReadSet;
use sha2::{Digest, Sha256};
use uuid::Uuid;

/// Who asked for what, under which build.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct FnCacheKey {
    pub project_id: Uuid,
    /// The app, not only its build: a catalog install shares its build with
    /// the app it was installed from.
    pub app_id: Uuid,
    /// The app environment (`production` or `staging`).
    pub env: String,
    /// `oxy_shared::pin_scope::scope_for` of the semantic pin the run reads:
    /// `""` for the served model.
    pub pin_scope: String,
    pub build_id: Uuid,
    pub function: String,
    /// SHA-256 of the viewer's facts: who they are, their roles, teams and
    /// reach, and the run's `ctx.env`.
    pub viewer: [u8; 32],
    /// SHA-256 of the request body ([`body_digest`]).
    pub body: [u8; 32],
}

/// One stored result: the bytes the run answered and what they depend on.
#[derive(Clone, Debug)]
pub struct FnCacheEntry {
    pub body: Bytes,
    pub http_status: u16,
    /// The `etag` header value, quotes included.
    pub etag: String,
    pub read_set: ReadSet,
    pub stored_at: Instant,
    pub expires_at: Instant,
}

/// The digest a key holds for a request body.
pub fn body_digest(body: &[u8]) -> [u8; 32] {
    Sha256::digest(body).into()
}
