//! Camera-fleet HTTP surface: the axum routes over the `oxy-cameras` domain,
//! and the adapters that domain's ports take.
//!
//! - [`routes`]: the edge `/control/*` and `/fleet/*` tree, the
//!   workspace-scoped operator tree, and the two EXTERNAL API subtrees
//!   (live streams, clip playback). Moved out of `oxy-cameras` (domain phase,
//!   wave D, design F9(a)), so the domain crate holds the service layer, the
//!   entities and the device-token auth, and no route.
//! - [`camera_alerts`]: the `AlertSender` adapter (Slack `chat.postMessage`),
//!   up from `oxy-server`, where it sat until this crate existed.
//! - [`airhouse`]: the `ports::airhouse` adapter (the `airhouse::tenant`
//!   sessions), handed to the routes and the camera loops by `oxy-server`.
//! - [`org_secrets`]: the `ports::org_secrets` adapter (the platform's
//!   `OrgSecretsService`), handed to the routes and the alerter by
//!   `oxy-server`.
//! - [`unifi`]: the `ports::unifi` adapter (the `oxy-unifi` client), which
//!   the operator routes build per request from the workspace's API key.
//!
//! Mounted by `oxy-server` exactly as before: the edge tree merged at the app
//! root, the operator tree `merge_undeclared` inside the `/{workspace_id}`
//! nest, the stream tree nested FleetOk and the clip route merged undeclared
//! in the external tree.

// SeaORM 2.0's query types nest deeper generically than 1.1's, and rustc's
// default query depth is not enough to lay out the async fns that build
// queries here (as in `oxy-cameras`, where these routes came from).
#![recursion_limit = "256"]

pub mod airhouse;
pub mod camera_alerts;
pub mod org_secrets;
pub mod routes;
pub mod unifi;
