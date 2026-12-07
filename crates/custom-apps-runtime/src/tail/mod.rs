//! The producing half of a live tail of one app environment's function
//! invocations (custom-apps split B5): the events and their `NOTIFY` wire form
//! ([`event`]), one follower per invocation wherever the isolate runs
//! ([`producer`]), the "is this pair watched?" gate ([`gate`]) and the
//! `app_environment_tails` leases it reads ([`watchers`]).
//!
//! Here, below both, because the function host produces and the serve surface's
//! route (`oxy_api_custom_apps_serve::custom_apps_tail`: the listener, the bus, the
//! stream, the resume and who may tail what) consumes. The fan-out design and
//! its bounds are written up there.

pub mod event;
pub mod gate;
pub mod producer;
pub mod watchers;
