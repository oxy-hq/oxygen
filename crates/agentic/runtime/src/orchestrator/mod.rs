//! FSM execution: the coordinator and the worker pool.
//!
//! Owns the "how a run executes" half of the runtime — the agent that
//! drains the durable task queue, fans children out, accumulates their
//! results, and resumes parents. The queue itself (tables, claims, the
//! LISTEN router, the transports, the sweeps) is `oxy-airconductor`'s since
//! the Airconductor lift (AC1); this layer reaches it only through the
//! agentic-core ports (`TaskStore`, `RunLedger`, the transports' traits).

pub mod coordinator;
pub mod worker;
