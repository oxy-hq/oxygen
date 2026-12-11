//! Airconductor's worker: the coordinator and the worker pool.
//!
//! Owns the "how a run executes" half: the agent that drains the durable task
//! queue, fans children out, accumulates their results, and resumes parents.
//! It left `agentic-runtime/src/orchestrator/` in the Airconductor lift (AC1
//! PR 2). The queue itself (tables, claims, the LISTEN router, the transports,
//! the sweeps) is `oxy-airconductor`'s, and the run rows are
//! `agentic-runtime`'s; this crate reaches both only through the agentic-core
//! ports (`TaskStore`, `RunLedger`, `RunWakes`, the transports' traits), never
//! a normal dependency (rule `airconductor-below-runtime`).

pub mod coordinator;
pub mod worker;
