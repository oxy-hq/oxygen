//! Pod placement: which pod may answer a request, and the relay to the one
//! that may.
//!
//! - [`role_manifest`]: the process role and the route declarations the router
//!   installs, which `classify` reads.
//! - [`role_middleware`]: the layer that refuses (421) or relays an `IdeOnly`
//!   route on a pod with no working copy.
//! - [`ide_proxy`]: the relay itself, to the Factory (`OXY_IDE_UPSTREAM`).
//! - [`servability`]: whether a pod with no working copy can serve a workspace.
//!
//! Moved down from `oxy-app`'s `server::{role_manifest, role_middleware,
//! ide_proxy, servability}` and `server::router::role_router` (decompose G3),
//! and re-exported at those paths. The test installer that builds the real
//! router to read its declarations stays in `oxy-app` beside the router.
//!
//! The router where a route's pod is a type (`role_router`, `IdeState`,
//! `FleetState`) is `oxy-server`'s `router` since domain S1-6b: only the
//! composition root mounts routes, and both states wrap `AppState`.

pub mod ide_proxy;
pub mod role_manifest;
pub mod role_middleware;
pub mod servability;
