//! The `agentic_runs.source_type` of the runs the domains start, for callers
//! that read run rows without depending on a domain.
//!
//! Both are `agentic-runtime`'s, the one definition each on the production
//! path; the domains' own `SOURCE_TYPE` constants are the same strings
//! (`agentic_pipeline`'s `source_types_tests` holds them equal). Pipeline's
//! `AIRWAY_SOURCE_TYPE` and `WORKFLOW_SOURCE_TYPE` stay its domain re-exports.

/// An Airway pipeline run (`agentic_airway::SOURCE_TYPE`).
pub use agentic_runtime::coordinator::AIRWAY_SOURCE_TYPE;

/// An automation run (`agentic_automation::SOURCE_TYPE`).
pub use agentic_runtime::automation_run::SOURCE_TYPE as WORKFLOW_SOURCE_TYPE;
