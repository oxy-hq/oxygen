//! The run-output vocabulary the eval, Slack and thread surfaces share: what a
//! run emits (`exec_types`: events, outputs, tables, charts, usage, timings),
//! the chat content blocks it streams (`types`), and the writer and renderer
//! that turn those events into a client stream (`exec_runtime`, `render`).
//!
//! Down from `oxy` in domain S7 (DOMAIN-DESIGN §16.3, user decision G,
//! 2026-12-02). `oxy` is the config adapter and is leaving for T3, where no
//! surface may name it; this vocabulary names only the kernel (`oxy-config`'s
//! model types, `oxy-shared`), so it sits at T1 and the surfaces take it from
//! here. Nothing in `oxy` names it.

pub mod exec_runtime;
pub mod exec_types;
pub mod render;
pub mod types;
pub mod utils;

pub use render::{ClientRenderer, render_stream};
