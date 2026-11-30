//! The agentic platform handle, and (from later steps) the ports and
//! vocabulary callers name, below `agentic-pipeline`.
//!
//! `agentic-pipeline` composes the domains (analytics, automation, airway) and
//! is headed for tier 3, used only by `oxy-server`. What its callers name
//! without needing a domain moves here, a tier-2 crate on the same tier-1
//! pieces the domains use, so a caller can depend on this crate instead of the
//! composition (`internal-docs/crate-tiers.md`, depth agentic-4).
//!
//! - [`platform`]: [`platform::ProjectContext`] (connectors, models, secrets,
//!   flags) and [`platform::PlatformContext`], the full handle a run is given,
//!   plus [`platform::RunPlatformResolver`]. `PlatformContext` is made of the
//!   tier-1 pieces only, so naming it needs no domain crate.
//!
//! Every item is re-exported by `agentic-pipeline` at its old path.

pub mod platform;
