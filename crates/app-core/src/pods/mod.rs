//! Pod placement: which pod may answer a request.
//!
//! - [`role_manifest`]: the process role and the route declarations the router
//!   installs, which `classify` reads.
//!
//! Moved down from `oxy-app`'s `server::{role_manifest, role_middleware,
//! ide_proxy, servability}` and `server::router::role_router` (decompose G3),
//! and re-exported at those paths. The test installer that builds the real
//! router to read its declarations stays in `oxy-app` beside the router.
//!
//! The router where a route's pod is a type (`role_router`, `IdeState`,
//! `FleetState`) is `oxy-server`'s `router` since domain S1-6b: only the
//! composition root mounts routes, and both states wrap `AppState`. The relay
//! to the Factory (`ide_proxy`) and the layer that calls it
//! (`role_middleware`) are `oxy-server`'s since domain S2-j: the relay records
//! metrics and propagates the trace, and app-core names no telemetry. Whether
//! a pod with no working copy can serve a workspace (`servability`) is
//! `oxy-compile`'s `pod_servability` since domain S2-f3: it judges compiled
//! revisions.

pub mod role_manifest;
