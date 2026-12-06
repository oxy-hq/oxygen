//! Identity domain logic shared across surfaces (`internal-docs/domain-boundaries.md`
//! S3, S9): below `oxy-app` and every `api-*` surface, and beside, not above,
//! `oxy-surface-core`: its audit rows go out through the kernel port
//! `entity::audit_sink::AuditSink`, which the surface hands in and app-core
//! implements. No routes, no entities, no migrator.
//!
//! - [`token_lifecycle`]: the personal-token lifecycle audit. Written by the
//!   token routes and, through the custom-apps `SandboxTokenAudit` port that
//!   `oxy-server` wires, by the custom-app sandbox sweep; too context-owned
//!   for `oxy-surface-core` (S9).
//!
//! The user display labels (`user_labels`) are `oxy-tenancy`'s since
//! custom-apps split C6-prep.

pub mod token_lifecycle;
