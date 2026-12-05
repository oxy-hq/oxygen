//! Identity domain logic shared across surfaces (`internal-docs/domain-boundaries.md`
//! S3, S9): below `oxy-app` and every `api-*` surface, and beside, not above,
//! `oxy-surface-core`: its audit rows go out through the kernel port
//! `entity::audit_sink::AuditSink`, which the surface hands in and app-core
//! implements. No routes, no entities, no migrator.
//!
//! - [`token_lifecycle`]: the personal-token lifecycle audit. Written by the
//!   token routes and by the custom-app sandbox sweep, two surfaces that may
//!   not import each other; too context-owned for `oxy-surface-core` (S9).
//! - [`user_labels`]: a set of user ids to their display labels, for the
//!   "created by" columns of the workspace's secrets listing
//!   (`oxy-api-workspace-config`) and a custom app's (`oxy-api-custom-apps`).

pub mod token_lifecycle;
pub mod user_labels;
