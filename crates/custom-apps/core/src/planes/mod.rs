//! The planes of a custom app: the kinds of state an app has, each of which an
//! environment or branch gives its own home
//! (`internal-docs/2026-11-02-custom-app-branches-design.md` §3).
//!
//! The vocabulary (the planes, their modes, a request's choice and its checks,
//! the storage silo, the outbox prefix, the secret paths) is the kernel's,
//! `oxy_shared::custom_apps_planes`. What stays here reads or acts:
//! `environment_planes` reads an environment's row, `airhouse::snapshot_window`
//! reads the snapshot window from the process environment, `storage` is the
//! object stores behind `ctx.storage`, and `outbox` is the messages plane's
//! `capture` home: the email and notifications a function sent, kept in the
//! environment's own storage silo.

pub mod airhouse;
/// The app resolution cache's fan-out, sending half: a cache drop, `NOTIFY`d
/// to every server.
pub mod app_cache_notify;
mod environment;
pub mod outbox;
/// The read plane's fan-out: an invalidation, `NOTIFY`d to every process.
pub mod read_plane_notify;
pub mod storage;

pub use environment::{environment_planes, planes_from_row};
