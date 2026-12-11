//! The promote checks' vocabulary, an app's settings for them and their
//! producer, below the surface that runs them (`oxy-api-custom-apps-build-checks`,
//! which re-exports each at its old `custom_apps_build_checks::` path): what a
//! check is and where it stands ([`kind`]), whether the gate is on for an org
//! and what one app asks of it ([`settings`]), the environment of an attempt
//! ([`environment`]), its rows ([`store`]) and how they read ([`stalled`],
//! [`dto`]), and the one queued task that checks a build ([`task`]) with the
//! moves that queue it ([`queue`]).
//!
//! **The producer is here so the publish and promote saga can queue a build's
//! checks without naming the piece that runs them** (domain CA3): a move
//! writes the durable task and its `queued` rows, and the piece's executor,
//! registered by `oxy-server`, picks the task up. The task is the seam.

pub mod dto;
pub mod environment;
pub mod kind;
pub mod queue;
pub mod settings;
pub mod stalled;
pub mod store;
pub mod task;
