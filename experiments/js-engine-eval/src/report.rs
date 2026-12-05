//! The cases, their results, and the one-JSON-line protocol the orchestrator
//! reads child processes through.

use std::fmt;
use std::time::Duration;

use serde_json::{Value, json};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Case {
    /// Time to a usable isolate with the bootstrap in effect.
    Create,
    /// Bytes one idle isolate costs, engine-reported and as process RSS.
    Memory,
    /// Pure-JS call rate: the shipped `decide()` loop.
    HotLoop,
    /// A base64 + JSON.parse + reduce pass, the shape that reached the ceiling
    /// in production on 2026-10-05.
    Json,
    /// Does the memory cap stop a small-allocation loop, and does the *process*
    /// survive it?
    MemCap,
    /// Can a tight compute-only loop be stopped from another thread?
    Interrupt,
}

impl Case {
    pub const ALL: [Case; 6] = [
        Case::Create,
        Case::Memory,
        Case::HotLoop,
        Case::Json,
        Case::MemCap,
        Case::Interrupt,
    ];

    pub fn slug(self) -> &'static str {
        match self {
            Case::Create => "create",
            Case::Memory => "memory",
            Case::HotLoop => "hotloop",
            Case::Json => "json",
            Case::MemCap => "memcap",
            Case::Interrupt => "interrupt",
        }
    }

    pub fn parse(s: &str) -> Option<Case> {
        Case::ALL.into_iter().find(|c| c.slug() == s)
    }
}

impl fmt::Display for Case {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.slug())
    }
}

/// One case's measurement, as the child prints it and the parent reads it.
pub struct Outcome(pub Value);

impl Outcome {
    pub fn create(with_snapshot_us: f64, without_snapshot_us: f64, snapshot_bytes: Option<u64>) -> Self {
        Outcome(json!({
            "create_us": with_snapshot_us,
            "create_no_snapshot_us": without_snapshot_us,
            "snapshot_bytes": snapshot_bytes,
        }))
    }

    pub fn memory(rss_per_context_kib: f64, engine_per_context_bytes: f64, base_rss_kib: u64) -> Self {
        Outcome(json!({
            "rss_per_context_kib": rss_per_context_kib,
            "engine_per_context_bytes": engine_per_context_bytes,
            "base_rss_kib": base_rss_kib,
        }))
    }

    pub fn throughput(calls: u64, elapsed: Duration, correct: bool, error: Option<String>) -> Self {
        let secs = elapsed.as_secs_f64();
        Outcome(json!({
            "calls": calls,
            "elapsed_ms": secs * 1e3,
            "calls_per_sec": if secs > 0.0 { calls as f64 / secs } else { 0.0 },
            "correct": correct,
            "error": error,
        }))
    }

    /// `heap_after_bytes` is read *after* the workload returns, not at its
    /// peak. The two engines reclaim on different schedules — QuickJS
    /// refcounts and frees as values drop, V8 retains until a GC — so this
    /// number compares what each engine is still holding at the end, and is
    /// not a high-water mark for either.
    pub fn json(elapsed: Duration, result: Option<String>, heap_after_bytes: u64, error: Option<String>) -> Self {
        Outcome(json!({
            "elapsed_ms": elapsed.as_secs_f64() * 1e3,
            "result": result,
            "heap_after_bytes": heap_after_bytes,
            "error": error,
        }))
    }

    pub fn mem_cap(elapsed: Duration, cap_attributed: bool, detail: String, stopped: bool) -> Self {
        Outcome(json!({
            "elapsed_ms": elapsed.as_secs_f64() * 1e3,
            "stopped": stopped,
            "cap_attributed": cap_attributed,
            "detail": detail,
        }))
    }

    pub fn interrupt(elapsed: Duration, stopped: bool, detail: String) -> Self {
        Outcome(json!({
            "elapsed_ms": elapsed.as_secs_f64() * 1e3,
            "stopped": stopped,
            "detail": detail,
        }))
    }
}

/// This process's resident set, in KiB. `ps` rather than a platform crate: the
/// harness has one job and this keeps its dependency list to what is being
/// measured.
pub fn rss_kib() -> u64 {
    std::process::Command::new("ps")
        .args(["-o", "rss=", "-p", &std::process::id().to_string()])
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .and_then(|s| s.trim().parse::<u64>().ok())
        .unwrap_or(0)
}
