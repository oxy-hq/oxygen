//! The collector of one Oxy Function invocation's call trace: every `ctx.*`
//! host call it made, as a timed record, for the console's waterfall. The
//! records it produces are kernel data
//! (`oxy_custom_apps_contracts::call_trace`); this collector and the
//! [`InvocationMeters`] it rides moved here from `oxy-custom-apps` with
//! custom-apps functions split F3b, so the isolate engine port can name them.
//!
//! **What a record holds is a subset of what that op's platform span (F2,
//! `oxy_custom_apps_isolate::runtime::host_call_span`) already records, never
//! more**: the registry op and family, the start offset from the invocation's
//! zero, the duration, a status, the fixed `error.type` facet, and the
//! identifiers the span carries — a SQL verb and table, a fetch's host and
//! method, a namespace, a count. Never SQL text or parameters, a URL path,
//! query or userinfo, headers, bodies, email addresses, subjects, notify text,
//! storage keys, filters, secret values or a per-call error message: the
//! invocation row keeps the one message it failed with.
//!
//! The gate is applied here, in [`CallTrace::record`], so no caller can bypass
//! it: a `verb` or `target` that is not [`identifier_like`] is dropped, not
//! recorded.
//!
//! **Bounds.** At most [`MAX_TRACED_CALLS`] calls per invocation are kept,
//! decided when a call *begins* (by its arrival number at the broker), so the
//! kept set is the first calls to start — not the first to finish. The rest
//! are counted as `dropped`. A kept call still in flight when the invocation
//! settles (a fire-and-forget promise, a call detached by a timeout) is
//! counted as `unfinished`; it records nothing once the trace has closed.
//!
//! **The collector, and the alternative rejected.** A `tracing` layer over the
//! `oxy::host_call` spans would make "a subset of the span" true by
//! construction, with no label code. It was rejected because the layer would
//! have to be installed in every process and test harness that runs a
//! function, and wherever it was missing the waterfall would silently go
//! empty. This explicit collector rides `InvocationMeters`, which every run
//! already carries across the isolate boundary.
//!
//! Storage and retention are in `oxy_custom_apps::call_trace_store`.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

use oxy_custom_apps_contracts::call_trace::{CallRecord, CallSnapshot, CallStatus};
use oxy_shared::sql_literal::identifier_like;

/// Calls kept per invocation. The rest are counted, not kept.
pub const MAX_TRACED_CALLS: u32 = 200;

/// One call's facts, from the broker: its registry op and the span's own
/// identifiers. Gated by [`CallTrace::record`].
#[derive(Clone, Debug, Default)]
pub struct CallFacts {
    pub op: &'static str,
    pub family: &'static str,
    pub status: CallStatus,
    pub error_type: Option<&'static str>,
    pub verb: Option<String>,
    pub target: Option<String>,
    pub count: Option<u32>,
    pub rows: Option<u64>,
    pub rows_truncated: Option<bool>,
    pub http_status: Option<u16>,
}

/// A call the broker has begun: taken before dispatch, handed to
/// [`CallTrace::record`] when it returns.
#[derive(Clone, Copy, Debug)]
pub struct CallStart {
    seq: u32,
    at: Instant,
    start_ms: u32,
    kept: bool,
}

impl CallStart {
    pub fn seq(&self) -> u32 {
        self.seq
    }
}

/// The per-invocation collector. Shared by every host-call task of one run.
#[derive(Debug)]
pub struct CallTrace {
    started: Instant,
    inner: Mutex<Inner>,
}

#[derive(Debug, Default)]
struct Inner {
    calls: Vec<CallRecord>,
    closed: bool,
}

fn millis(d: std::time::Duration) -> u32 {
    d.as_millis().min(u32::MAX as u128) as u32
}

impl CallTrace {
    /// A trace whose zero is `started`, the invocation's.
    pub fn new(started: Instant) -> Self {
        Self {
            started,
            inner: Mutex::new(Inner::default()),
        }
    }

    /// Begin call number `seq` (its arrival order, from 0). Lock-free.
    pub fn begin(&self, seq: u32) -> CallStart {
        let at = Instant::now();
        CallStart {
            seq,
            at,
            start_ms: millis(at.saturating_duration_since(self.started)),
            kept: seq < MAX_TRACED_CALLS,
        }
    }

    /// Record a call that has returned. Dropped when it is past the cap or the
    /// trace has closed. The lock is held only for the push.
    pub fn record(&self, start: CallStart, facts: CallFacts) {
        if !start.kept {
            return;
        }
        let record = CallRecord {
            seq: start.seq,
            op: facts.op.to_string(),
            family: facts.family.to_string(),
            start_ms: start.start_ms,
            duration_ms: millis(start.at.elapsed()),
            status: facts.status,
            error_type: facts.error_type.map(str::to_string),
            verb: facts.verb.filter(|v| identifier_like(v)),
            target: facts.target.filter(|t| identifier_like(t)),
            count: facts.count,
            rows: facts.rows,
            rows_truncated: facts.rows_truncated,
            http_status: facts.http_status,
        };
        let mut inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        if !inner.closed {
            inner.calls.push(record);
        }
    }

    /// Close the trace and take what it holds. `total_calls` is every call the
    /// invocation made (`InvocationMeters::host_calls`).
    pub fn finish(&self, total_calls: u32) -> CallSnapshot {
        let mut calls = {
            let mut inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
            inner.closed = true;
            std::mem::take(&mut inner.calls)
        };
        calls.sort_by_key(|c| (c.start_ms, c.seq));
        let kept = total_calls.min(MAX_TRACED_CALLS);
        CallSnapshot {
            unfinished: kept.saturating_sub(calls.len() as u32),
            dropped: total_calls.saturating_sub(MAX_TRACED_CALLS),
            total_calls,
            calls,
        }
    }
}

// ── Invocation meters ────────────────────────────────────────────────────────
//
// These live here rather than in `oxy_custom_apps_isolate::runtime` because that
// module holds the deno_core runtime and this type is plain atomics with no
// deno_core in it, which the isolate engine port names.

/// Per-invocation counters the caller reads once the run is over.
///
/// Shared handles rather than return values, because the isolate thread can
/// **outlive `run`** — on the `runtime::TIMEOUT_GRACE` path it is detached and
/// keeps going — so anything it writes has to live somewhere the caller still
/// owns.
/// Same shape, and the same reason, as the `logs` buffer beside it.
#[derive(Clone)]
pub struct InvocationMeters {
    /// Host ops dispatched over the broker channel: Cloudflare's "subrequest
    /// count", and the number that separates "the warehouse is slow" from "this
    /// function runs 200 queries in a loop". Those two are otherwise
    /// indistinguishable in a `duration_ms`.
    pub host_calls: Arc<AtomicU32>,
    /// Wall milliseconds from [`InvocationMeters::start`] to the moment tenant
    /// code first runs — OS thread spawn, isolate creation, bootstrap and
    /// script compile.
    ///
    /// We build a fresh isolate *and* a fresh OS thread per invocation with no
    /// code cache. Cloudflare reuses isolates, so it does not pay this and does
    /// not measure it; we pay it on every call, and without this field "the
    /// function is slow" and "the platform is slow to start the function"
    /// produce the same `duration_ms`.
    pub init_ms: Arc<AtomicU32>,
    /// Every `ctx.*` call as a timed record, on the same zero as `init_ms`:
    /// the console's waterfall ([`CallTrace`]).
    pub calls: Arc<CallTrace>,
    /// The zero point `init_ms` is measured from. Carried here rather than
    /// passed alongside so the isolate thread needs one argument, not two.
    started: std::time::Instant,
}

impl Default for InvocationMeters {
    fn default() -> Self {
        Self::start()
    }
}

impl InvocationMeters {
    /// Begin measuring. Called by the request handler just before it runs the
    /// function, so `init_ms` covers everything between deciding to run and
    /// tenant code actually running.
    pub fn start() -> Self {
        let started = std::time::Instant::now();
        Self {
            host_calls: Arc::new(AtomicU32::new(0)),
            init_ms: Arc::new(AtomicU32::new(0)),
            calls: Arc::new(CallTrace::new(started)),
            started,
        }
    }

    /// Count one host call and begin its trace record. The count's previous
    /// value is the call's arrival number, so the trace needs no counter of
    /// its own. Called once per call, where every call funnels through.
    pub fn begin_call(&self) -> CallStart {
        let seq = self.host_calls.fetch_add(1, Ordering::Relaxed);
        self.calls.begin(seq)
    }

    /// Stamp `init_ms`. One call site: the boundary in
    /// `runtime::execute_isolate` between platform setup and the tenant's own
    /// module evaluating.
    ///
    /// Only the isolate calls this; a run that never reaches that boundary
    /// leaves the meters at their zero values.
    pub fn mark_tenant_code_entered(&self) {
        self.mark_tenant_code_entered_at(std::time::Instant::now());
    }

    /// [`Self::mark_tenant_code_entered`] for a boundary crossed elsewhere and
    /// reported afterwards: a sandboxed child's isolate measures its own setup
    /// and says so in its last frame (`runtime::sandbox`, in the isolate crate),
    /// so its parent places the boundary at `at` on this clock.
    ///
    /// Under a millisecond reads as 1, never 0: 0 is the "never reached"
    /// sentinel, and an isolate built ahead of the run (a warm sandbox child)
    /// reaches tenant code that fast.
    pub fn mark_tenant_code_entered_at(&self, at: std::time::Instant) {
        let ms = at
            .saturating_duration_since(self.started)
            .as_millis()
            .clamp(1, u32::MAX as u128) as u32;
        self.init_ms.store(ms, Ordering::Relaxed);
    }

    /// Host ops dispatched so far.
    pub fn host_calls(&self) -> u32 {
        self.host_calls.load(Ordering::Relaxed)
    }

    /// Setup time in milliseconds, or `None` if tenant code was never reached —
    /// a build that failed to compile, or a timeout during setup. A zero would
    /// claim setup was instant; absence says it never finished.
    pub fn init_ms(&self) -> Option<u32> {
        match self.init_ms.load(Ordering::Relaxed) {
            0 => None,
            ms => Some(ms),
        }
    }
}

#[cfg(test)]
#[path = "call_trace_tests.rs"]
mod tests;
