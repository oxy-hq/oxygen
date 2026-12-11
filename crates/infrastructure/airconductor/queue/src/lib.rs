//! Airconductor's durable task queue (AC1): the `agentic_task_queue` and
//! `agentic_task_outcomes` tables' entities and crud, the claim and dead-letter
//! paths, the Postgres LISTEN router, the local and durable transports, the
//! retention sweeps, and [`task_queue::DurableTaskQueue`], the one adapter of
//! the kernel `TaskQueue` and `TaskStore` ports.
//!
//! T1 infrastructure beside `agentic-runtime`, out of its `orchestrator/` in
//! the Airconductor lift (`internal-docs/crate-tiers.md`). It names
//! `agentic-core` and nothing else internal: the runtime and the worker reach
//! it through the kernel ports, and only the composition (`agentic-pipeline`,
//! `oxy-commands`, `oxy-server`), the queue consoles and the LISTEN helper's
//! users name it directly. The tables' DDL stays in `RuntimeMigrator`.

pub mod background;
pub mod crud;
pub mod entity;
pub mod router;
pub mod task_queue;
pub mod transport;
