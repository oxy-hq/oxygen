//! In-memory write-coalescing buffer for high-frequency camera ingest.
//!
//! Edge handlers `push` rows and return immediately; a background flusher
//! drains each `(workspace, stream)` buffer to airhouse as ONE batched INSERT
//! per flush window, collapsing one-DuckLake-commit-per-POST into one per
//! window. Lossy-OK: a hard crash loses ≤ one flush interval (see the design
//! doc). The per-buffer cap drops oldest so a stalled airhouse can't OOM oxy.

use std::collections::HashMap;
use std::time::Duration;

use uuid::Uuid;

use super::ingest::{BoxHealthPayload, CameraHealthPayload, EventPayload};
use crate::ports::airhouse::{CameraAirhouse, SharedCameraAirhouse};

const DEFAULT_FLUSH_INTERVAL_MS: u64 = 5000;
const DEFAULT_FLUSH_MAX_ROWS: usize = 5000;
const DEFAULT_BUFFER_MAX_ROWS: usize = 100_000;
/// Consecutive rejected flushes of the same `(stream, workspace)` before the
/// batch is discarded — 60 × the 5s flush interval, so a batch is retried for
/// ~5 minutes before it is judged poison. Comfortably rides out a DP rollout or
/// a tripped circuit breaker (~30s), while bounding a content-rejected batch to
/// minutes instead of the ~2.5h it wedged prod for on 2026-07-15. `0` restores
/// the old retry-forever behaviour.
const DEFAULT_MAX_FLUSH_ATTEMPTS: u32 = 60;

/// One in-memory buffer per stream, each keyed by workspace (tenant).
#[derive(Default)]
pub(crate) struct Buffers {
    pub events: HashMap<Uuid, Vec<EventPayload>>,
    pub camera_health: HashMap<Uuid, Vec<CameraHealthPayload>>,
    pub box_health: HashMap<Uuid, Vec<BoxHealthPayload>>,
    /// Rows dropped since the last flush (cap exceeded); surfaced as a WARN.
    pub dropped: u64,
    /// Consecutive failed flushes per `(stream, workspace)`. Cleared on the
    /// first success. Drives [`requeue_or_quarantine`]'s poison-batch bound.
    pub flush_failures: HashMap<(&'static str, Uuid), u32>,
    /// Rows discarded by the poison-batch bound; surfaced as an ERROR.
    pub quarantined: u64,
}

/// Append `rows` for `ws`; drop oldest beyond `cap` (counting into `dropped`).
/// Returns `true` when the buffer has reached `flush_at` (size trigger).
pub(crate) fn push_generic<T>(
    map: &mut HashMap<Uuid, Vec<T>>,
    dropped: &mut u64,
    ws: Uuid,
    rows: Vec<T>,
    cap: usize,
    flush_at: usize,
) -> bool {
    let buf = map.entry(ws).or_default();
    buf.extend(rows);
    if cap > 0 && buf.len() > cap {
        let overflow = buf.len() - cap;
        buf.drain(0..overflow); // drop oldest
        *dropped += overflow as u64;
    }
    flush_at > 0 && buf.len() >= flush_at
}

fn env_u64(var: &str, default: u64) -> u64 {
    std::env::var(var)
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .filter(|&n| n > 0)
        .unwrap_or(default)
}

fn env_usize(var: &str, default: usize) -> usize {
    env_u64(var, default as u64) as usize
}

// Tunables are resolved from the environment ONCE at first use and cached. These
// accessors sit on the per-push hot path (the PR sizes ingest at ~216M
// events/day) — `buffer_max_rows`/`flush_max_rows` are read inside the buffers
// `Mutex` critical section — so re-`std::env::var`ing (global env-lock + a
// `String` alloc) per request would add needless contention. Env overrides
// still apply; they're just read at startup, not per push.
static FLUSH_INTERVAL: LazyLock<Duration> = LazyLock::new(|| {
    Duration::from_millis(env_u64(
        "OXY_CAMERAS_FLUSH_INTERVAL_MS",
        DEFAULT_FLUSH_INTERVAL_MS,
    ))
});
static FLUSH_MAX_ROWS: LazyLock<usize> =
    LazyLock::new(|| env_usize("OXY_CAMERAS_FLUSH_MAX_ROWS", DEFAULT_FLUSH_MAX_ROWS));
static BUFFER_MAX_ROWS: LazyLock<usize> =
    LazyLock::new(|| env_usize("OXY_CAMERAS_BUFFER_MAX_ROWS", DEFAULT_BUFFER_MAX_ROWS));
static BUFFERING_DISABLED: LazyLock<bool> = LazyLock::new(|| {
    std::env::var("OXY_CAMERAS_INGEST_BUFFER_DISABLED")
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false)
});
static MAX_FLUSH_ATTEMPTS: LazyLock<u32> = LazyLock::new(|| {
    env_u64(
        "OXY_CAMERAS_INGEST_MAX_FLUSH_ATTEMPTS",
        DEFAULT_MAX_FLUSH_ATTEMPTS as u64,
    ) as u32
});

pub(crate) fn flush_interval() -> Duration {
    *FLUSH_INTERVAL
}

pub(crate) fn flush_max_rows() -> usize {
    *FLUSH_MAX_ROWS
}

pub(crate) fn buffer_max_rows() -> usize {
    *BUFFER_MAX_ROWS
}

pub(crate) fn buffering_disabled() -> bool {
    *BUFFERING_DISABLED
}

pub(crate) fn max_flush_attempts() -> u32 {
    *MAX_FLUSH_ATTEMPTS
}

// ── Global singleton buffers + flush notify ──────────────────────────────────

use std::sync::{LazyLock, Mutex, OnceLock};
use tokio::sync::Notify;

pub(crate) fn buffers() -> &'static Mutex<Buffers> {
    static B: OnceLock<Mutex<Buffers>> = OnceLock::new();
    B.get_or_init(|| Mutex::new(Buffers::default()))
}

pub(crate) fn flush_notify() -> &'static Notify {
    static N: OnceLock<Notify> = OnceLock::new();
    N.get_or_init(Notify::new)
}

// ── Typed push API ───────────────────────────────────────────────────────────
//
// The returned `usize` is "rows accepted into the buffer", NOT a durability
// guarantee — buffered rows reach airhouse on the next flush, and a row may be
// dropped by the cap in the same call (lossy-OK), so the count is an upper
// bound on what will actually land. In the disabled (synchronous) path it's the
// real airhouse-accepted count.

pub async fn push_events(
    airhouse: &dyn CameraAirhouse,
    ws: Uuid,
    rows: Vec<EventPayload>,
) -> super::ServiceResult<usize> {
    if buffering_disabled() {
        return super::ingest::write_events(airhouse, ws, &rows)
            .await
            .map(|r| r.accepted);
    }
    let n = rows.len();
    let signal = {
        let mut b = buffers().lock().unwrap_or_else(|p| p.into_inner());
        let Buffers {
            events, dropped, ..
        } = &mut *b;
        push_generic(
            events,
            dropped,
            ws,
            rows,
            buffer_max_rows(),
            flush_max_rows(),
        )
    };
    if signal {
        flush_notify().notify_one();
    }
    Ok(n)
}

pub async fn push_camera_health(
    airhouse: &dyn CameraAirhouse,
    ws: Uuid,
    rows: Vec<CameraHealthPayload>,
) -> super::ServiceResult<usize> {
    if buffering_disabled() {
        return super::ingest::write_camera_health(airhouse, ws, &rows)
            .await
            .map(|r| r.accepted);
    }
    let n = rows.len();
    let signal = {
        let mut b = buffers().lock().unwrap_or_else(|p| p.into_inner());
        let Buffers {
            camera_health,
            dropped,
            ..
        } = &mut *b;
        push_generic(
            camera_health,
            dropped,
            ws,
            rows,
            buffer_max_rows(),
            flush_max_rows(),
        )
    };
    if signal {
        flush_notify().notify_one();
    }
    Ok(n)
}

pub async fn push_box_health(
    airhouse: &dyn CameraAirhouse,
    ws: Uuid,
    rows: Vec<BoxHealthPayload>,
) -> super::ServiceResult<usize> {
    if buffering_disabled() {
        return super::ingest::write_box_health(airhouse, ws, &rows)
            .await
            .map(|r| r.accepted);
    }
    let n = rows.len();
    let signal = {
        let mut b = buffers().lock().unwrap_or_else(|p| p.into_inner());
        let Buffers {
            box_health,
            dropped,
            ..
        } = &mut *b;
        push_generic(
            box_health,
            dropped,
            ws,
            rows,
            buffer_max_rows(),
            flush_max_rows(),
        )
    };
    if signal {
        flush_notify().notify_one();
    }
    Ok(n)
}

// ── Sink trait + flusher ─────────────────────────────────────────────────────

use std::sync::Arc;

#[async_trait::async_trait]
pub(crate) trait Sink: Send + Sync {
    async fn write_events(&self, ws: Uuid, rows: &[EventPayload]) -> super::ServiceResult<()>;
    async fn write_camera_health(
        &self,
        ws: Uuid,
        rows: &[CameraHealthPayload],
    ) -> super::ServiceResult<()>;
    async fn write_box_health(
        &self,
        ws: Uuid,
        rows: &[BoxHealthPayload],
    ) -> super::ServiceResult<()>;
}

/// The flusher's sink: the ingest writers over the port `spawn` was handed.
struct AirhouseSink(SharedCameraAirhouse);

#[async_trait::async_trait]
impl Sink for AirhouseSink {
    async fn write_events(&self, ws: Uuid, rows: &[EventPayload]) -> super::ServiceResult<()> {
        super::ingest::write_events(self.0.as_ref(), ws, rows)
            .await
            .map(|_| ())
    }

    async fn write_camera_health(
        &self,
        ws: Uuid,
        rows: &[CameraHealthPayload],
    ) -> super::ServiceResult<()> {
        super::ingest::write_camera_health(self.0.as_ref(), ws, rows)
            .await
            .map(|_| ())
    }

    async fn write_box_health(
        &self,
        ws: Uuid,
        rows: &[BoxHealthPayload],
    ) -> super::ServiceResult<()> {
        super::ingest::write_box_health(self.0.as_ref(), ws, rows)
            .await
            .map(|_| ())
    }
}

/// Re-prepend `failed` rows (oldest-first) ahead of any rows that arrived
/// during the write, then enforce the cap (drop oldest beyond it).
fn requeue<T>(map: &mut HashMap<Uuid, Vec<T>>, dropped: &mut u64, ws: Uuid, mut failed: Vec<T>) {
    let buf = map.entry(ws).or_default();
    failed.append(buf); // failed = [failed_old..., new...]
    std::mem::swap(buf, &mut failed);
    let cap = buffer_max_rows();
    if cap > 0 && buf.len() > cap {
        let overflow = buf.len() - cap;
        buf.drain(0..overflow);
        *dropped += overflow as u64;
    }
}

/// [`requeue`], bounded: once a `(stream, workspace)` has failed
/// `max_flush_attempts` times in a row, discard the batch instead of putting
/// it back.
///
/// Requeuing forever assumes every failure is transient. A batch that fails on
/// its *content* never stops failing, so it is re-sent every flush interval —
/// the same rows, the same rejection, indefinitely. The stream never drains,
/// and each retry is another backend failure feeding the DP's circuit breaker.
/// That is not hypothetical: on 2026-07-15 `oxy_cam_events` and
/// `oxy_cam_camera_health` each re-sent a rejected batch every 5s for ~2.5h
/// (~12 failures/min/stream), and only an `oxy-0` restart — which drops these
/// in-memory buffers wholesale — cleared it.
///
/// Discarding loses the batch, which the retry-forever path *also* does: the
/// buffer grows to `buffer_max_rows` and `requeue` silently drops the oldest
/// rows anyway. The difference is that this bounds the loss, says so at ERROR,
/// and lets the stream resume.
///
/// The counter resets after a quarantine so the next batch is judged on its own
/// merits — a poison batch shouldn't leave the stream permanently trigger-happy.
#[allow(clippy::too_many_arguments)]
fn requeue_or_quarantine<T>(
    map: &mut HashMap<Uuid, Vec<T>>,
    dropped: &mut u64,
    failures: &mut HashMap<(&'static str, Uuid), u32>,
    quarantined: &mut u64,
    stream: &'static str,
    ws: Uuid,
    failed: Vec<T>,
    max: u32,
) {
    let attempts = failures.entry((stream, ws)).or_insert(0);
    *attempts += 1;

    if max == 0 || *attempts < max {
        requeue(map, dropped, ws, failed);
        return;
    }

    let n = failed.len();
    *quarantined += n as u64;
    failures.remove(&(stream, ws));
    drop(failed);
    tracing::error!(
        workspace_id = %ws,
        stream,
        rows = n,
        attempts = max,
        "cameras ingest batch rejected {max} times in a row; discarding it. \
         The rows are lost. A batch that fails this consistently is being \
         refused on its content, not on a transient backend fault — check the \
         airhouse DP logs for the underlying error"
    );
}

/// Reset a `(stream, workspace)`'s consecutive-failure count after a flush
/// lands, so only an *unbroken* run of rejections trips the poison-batch bound.
/// Takes the lock only when there is something to clear — the steady state is a
/// successful flush with no entry.
fn clear_failures(buffers: &Mutex<Buffers>, stream: &'static str, ws: Uuid) {
    let mut b = buffers.lock().unwrap_or_else(|p| p.into_inner());
    b.flush_failures.remove(&(stream, ws));
}

/// Drain every buffer (swap-out under the lock) and write each batch outside
/// the lock; requeue a batch whose write fails.
pub(crate) async fn flush_all(buffers: &Mutex<Buffers>, sink: &dyn Sink) {
    // The guarded state is plain `Vec`/`HashMap`; recover from a poisoned lock
    // (`into_inner`) rather than panicking, so one unlucky panic can't wedge
    // every tenant's ingest for the process lifetime.
    let (events, camera_health, box_health, dropped, quarantined) = {
        let mut b = buffers.lock().unwrap_or_else(|p| p.into_inner());
        (
            std::mem::take(&mut b.events),
            std::mem::take(&mut b.camera_health),
            std::mem::take(&mut b.box_health),
            std::mem::take(&mut b.dropped),
            std::mem::take(&mut b.quarantined),
        )
    };
    if dropped > 0 {
        tracing::warn!(dropped, "cameras ingest buffer dropped rows (cap exceeded)");
    }
    if quarantined > 0 {
        tracing::error!(
            quarantined,
            "cameras ingest discarded rows from repeatedly-rejected batches"
        );
    }
    for (ws, rows) in events {
        let n = rows.len();
        let started = std::time::Instant::now();
        match sink.write_events(ws, &rows).await {
            Ok(()) => {
                tracing::debug!(
                    workspace_id = %ws,
                    stream = "events",
                    rows = n,
                    elapsed_ms = started.elapsed().as_millis() as u64,
                    "cameras ingest flushed"
                );
                clear_failures(buffers, "events", ws);
            }
            Err(e) => {
                tracing::warn!(
                    workspace_id = %ws,
                    stream = "events",
                    rows = n,
                    error = %e,
                    "cameras ingest flush failed; requeuing"
                );
                let mut b = buffers.lock().unwrap_or_else(|p| p.into_inner());
                let Buffers {
                    events,
                    dropped,
                    flush_failures,
                    quarantined,
                    ..
                } = &mut *b;
                requeue_or_quarantine(
                    events,
                    dropped,
                    flush_failures,
                    quarantined,
                    "events",
                    ws,
                    rows,
                    max_flush_attempts(),
                );
            }
        }
    }
    for (ws, rows) in camera_health {
        let n = rows.len();
        let started = std::time::Instant::now();
        match sink.write_camera_health(ws, &rows).await {
            Ok(()) => {
                tracing::debug!(
                    workspace_id = %ws,
                    stream = "camera_health",
                    rows = n,
                    elapsed_ms = started.elapsed().as_millis() as u64,
                    "cameras ingest flushed"
                );
                clear_failures(buffers, "camera_health", ws);
            }
            Err(e) => {
                tracing::warn!(
                    workspace_id = %ws,
                    stream = "camera_health",
                    rows = n,
                    error = %e,
                    "cameras ingest flush failed; requeuing"
                );
                let mut b = buffers.lock().unwrap_or_else(|p| p.into_inner());
                let Buffers {
                    camera_health,
                    dropped,
                    flush_failures,
                    quarantined,
                    ..
                } = &mut *b;
                requeue_or_quarantine(
                    camera_health,
                    dropped,
                    flush_failures,
                    quarantined,
                    "camera_health",
                    ws,
                    rows,
                    max_flush_attempts(),
                );
            }
        }
    }
    for (ws, rows) in box_health {
        let n = rows.len();
        let started = std::time::Instant::now();
        match sink.write_box_health(ws, &rows).await {
            Ok(()) => {
                tracing::debug!(
                    workspace_id = %ws,
                    stream = "box_health",
                    rows = n,
                    elapsed_ms = started.elapsed().as_millis() as u64,
                    "cameras ingest flushed"
                );
                clear_failures(buffers, "box_health", ws);
            }
            Err(e) => {
                tracing::warn!(
                    workspace_id = %ws,
                    stream = "box_health",
                    rows = n,
                    error = %e,
                    "cameras ingest flush failed; requeuing"
                );
                let mut b = buffers.lock().unwrap_or_else(|p| p.into_inner());
                let Buffers {
                    box_health,
                    dropped,
                    flush_failures,
                    quarantined,
                    ..
                } = &mut *b;
                requeue_or_quarantine(
                    box_health,
                    dropped,
                    flush_failures,
                    quarantined,
                    "box_health",
                    ws,
                    rows,
                    max_flush_attempts(),
                );
            }
        }
    }
}

async fn run(sink: Arc<dyn Sink>, shutdown: tokio_util::sync::CancellationToken) {
    let mut ticker = tokio::time::interval(flush_interval());
    ticker.tick().await; // consume the immediate tick
    loop {
        tokio::select! {
            _ = shutdown.cancelled() => {
                flush_all(buffers(), sink.as_ref()).await;
                tracing::info!("cameras ingest buffer drained on shutdown");
                return;
            }
            _ = ticker.tick() => flush_all(buffers(), sink.as_ref()).await,
            _ = flush_notify().notified() => flush_all(buffers(), sink.as_ref()).await,
        }
    }
}

/// Spawn the flusher. No-op (synchronous writes) when buffering is disabled.
pub fn spawn(airhouse: SharedCameraAirhouse, shutdown: tokio_util::sync::CancellationToken) {
    if buffering_disabled() {
        tracing::info!("cameras ingest buffer disabled; writes are synchronous");
        return;
    }
    tracing::info!(
        interval_ms = flush_interval().as_millis() as u64,
        flush_max_rows = flush_max_rows(),
        buffer_max_rows = buffer_max_rows(),
        "cameras ingest buffer flusher started"
    );
    tokio::spawn(run(Arc::new(AirhouseSink(airhouse)), shutdown));
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
#[path = "ingest_buffer_tests.rs"]
mod tests;
