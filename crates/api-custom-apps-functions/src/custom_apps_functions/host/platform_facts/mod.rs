//! The `ctx.platform.facts()` host op's gate, span and cache. The facts
//! themselves (what is counted, over which windows, who counts as staff) are
//! `oxy_custom_apps::platform_facts`, the read model this op serves.
//!
//! **The gate is the deployment's internal orgs**
//! (`oxy_surface_core::internal_orgs`, `OXY_INTERNAL_ORGS`), read only by
//! `serve` (`admit`): only an app whose org (taken from the host, never from
//! the function) is internal may read the facts, and the function must have
//! declared the `platform.facts` capability. The list the gate checked is handed
//! to the build as its staff.

mod cache;
mod serve;

pub use serve::{
    BAD_WEEKS, CAPABILITY_MISSING, UNAVAILABLE, admit, admit_org, cached_reply, load_reply,
    platform_facts_gate, requested_weeks,
};

#[cfg(test)]
mod serve_tests;
