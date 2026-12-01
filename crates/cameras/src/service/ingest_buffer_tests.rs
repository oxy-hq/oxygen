// `TEST_LOCK` is a deliberate test serializer held across the system-under-
// test `.await` (the async `push_*` call) to keep the global buffer state
// from racing between tests — that's the intent, not a bug, so silence the
// `await_holding_lock` lint for this test module only.
#![allow(clippy::await_holding_lock)]
use super::*;
use serial_test::serial;

/// The port for tests that must never reach Airhouse: every open is
/// refused, so a write that slipped past the buffer fails the test.
struct NoAirhouse;

#[async_trait::async_trait]
impl CameraAirhouse for NoAirhouse {
    async fn open(
        &self,
        _workspace_id: Uuid,
        _kind: crate::ports::airhouse::SessionKind,
    ) -> Result<Arc<dyn crate::ports::airhouse::AirhouseSession>, crate::airhouse::AirhouseError>
    {
        Err(crate::airhouse::AirhouseError::Connect(
            "this test must not reach airhouse".into(),
        ))
    }

    fn insert_chunk_rows(&self) -> usize {
        500
    }
}

// Serialize buffer-state tests so global OnceLock state doesn't race.
static TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn event(track: &str) -> EventPayload {
    EventPayload {
        event_id: uuid::Uuid::nil(),
        ts: chrono::DateTime::from_timestamp(0, 0).unwrap(),
        camera_id: uuid::Uuid::nil(),
        event_type: "person".into(),
        zone_id: None,
        line_id: None,
        track_id: track.into(),
        dwell_seconds: None,
        confidence: None,
        frame_uri: None,
        evidence_s3_key: None,
        label: None,
    }
}

#[serial]
#[tokio::test]
async fn push_events_buffers_without_writing() {
    let _g = TEST_LOCK.lock().unwrap();
    // SAFETY: serialized via TEST_LOCK.
    unsafe {
        std::env::remove_var("OXY_CAMERAS_INGEST_BUFFER_DISABLED");
    }
    {
        buffers()
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .events
            .clear();
    }
    let ws = uuid::Uuid::from_u128(7);
    let n = push_events(&NoAirhouse, ws, vec![event("a"), event("b")])
        .await
        .unwrap();
    assert_eq!(n, 2);
    assert_eq!(
        buffers().lock().unwrap_or_else(|p| p.into_inner()).events[&ws].len(),
        2
    );
}

#[test]
fn push_generic_drops_oldest_beyond_cap() {
    let mut m: HashMap<uuid::Uuid, Vec<i32>> = HashMap::new();
    let mut dropped = 0u64;
    let ws = uuid::Uuid::nil();
    // cap=3, flush_at=100. Push 1,2 then 3,4,5 → keep last 3 = [3,4,5], dropped=2.
    push_generic(&mut m, &mut dropped, ws, vec![1, 2], 3, 100);
    push_generic(&mut m, &mut dropped, ws, vec![3, 4, 5], 3, 100);
    assert_eq!(m[&ws], vec![3, 4, 5]);
    assert_eq!(dropped, 2);
}

#[test]
fn push_generic_signals_at_flush_threshold() {
    let mut m: HashMap<uuid::Uuid, Vec<i32>> = HashMap::new();
    let mut dropped = 0u64;
    let ws = uuid::Uuid::nil();
    assert!(!push_generic(&mut m, &mut dropped, ws, vec![1, 2], 100, 3)); // 2 < 3
    assert!(push_generic(&mut m, &mut dropped, ws, vec![3], 100, 3)); // 3 >= 3
}

// ── flush_all tests ──────────────────────────────────────────────────────

struct FakeSink {
    events: std::sync::Mutex<Vec<(uuid::Uuid, usize)>>, // (ws, rows) per write_events call
    fail_events: bool,
}

#[async_trait::async_trait]
impl Sink for FakeSink {
    async fn write_events(
        &self,
        ws: uuid::Uuid,
        rows: &[EventPayload],
    ) -> crate::service::ServiceResult<()> {
        if self.fail_events {
            return Err(crate::service::ServiceError::Airhouse(
                crate::airhouse::AirhouseError::Insert("boom".into()),
            ));
        }
        self.events.lock().unwrap().push((ws, rows.len()));
        Ok(())
    }

    async fn write_camera_health(
        &self,
        _ws: uuid::Uuid,
        _r: &[CameraHealthPayload],
    ) -> crate::service::ServiceResult<()> {
        Ok(())
    }

    async fn write_box_health(
        &self,
        _ws: uuid::Uuid,
        _r: &[BoxHealthPayload],
    ) -> crate::service::ServiceResult<()> {
        Ok(())
    }
}

#[tokio::test]
async fn flush_coalesces_pushes_into_one_write() {
    let bufs = Mutex::new(Buffers::default());
    let ws = uuid::Uuid::from_u128(1);
    {
        let mut b = bufs.lock().unwrap();
        let Buffers {
            events, dropped, ..
        } = &mut *b;
        push_generic(
            events,
            dropped,
            ws,
            vec![event("a"), event("b")],
            100_000,
            100_000,
        );
        push_generic(events, dropped, ws, vec![event("c")], 100_000, 100_000);
    }
    let sink = FakeSink {
        events: Mutex::new(vec![]),
        fail_events: false,
    };
    flush_all(&bufs, &sink).await;
    // 3 pushes → ONE write_events of 3 rows; buffer now empty.
    assert_eq!(*sink.events.lock().unwrap(), vec![(ws, 3)]);
    assert!(bufs.lock().unwrap().events.is_empty());
}

#[tokio::test]
async fn flush_failure_requeues_rows() {
    let bufs = Mutex::new(Buffers::default());
    let ws = uuid::Uuid::from_u128(2);
    {
        let mut b = bufs.lock().unwrap();
        let Buffers {
            events, dropped, ..
        } = &mut *b;
        push_generic(
            events,
            dropped,
            ws,
            vec![event("a"), event("b")],
            100_000,
            100_000,
        );
    }
    let sink = FakeSink {
        events: Mutex::new(vec![]),
        fail_events: true,
    };
    flush_all(&bufs, &sink).await;
    // write failed → rows requeued for the next cycle.
    assert_eq!(bufs.lock().unwrap().events[&ws].len(), 2);
}

/// Below the bound a rejected batch keeps its place at the head, so a
/// transient backend fault (DP rollout, tripped breaker) loses nothing.
#[test]
fn rejected_batch_is_requeued_while_under_the_attempt_bound() {
    let ws = Uuid::nil();
    let mut map: HashMap<Uuid, Vec<EventPayload>> = HashMap::new();
    let (mut dropped, mut quarantined) = (0u64, 0u64);
    let mut failures = HashMap::new();

    let mut batch = vec![event("a")];
    for i in 1..3 {
        requeue_or_quarantine(
            &mut map,
            &mut dropped,
            &mut failures,
            &mut quarantined,
            "events",
            ws,
            batch,
            3,
        );
        assert_eq!(map[&ws].len(), 1, "batch must survive attempt {i}");
        assert_eq!(failures[&("events", ws)], i);
        batch = map.remove(&ws).unwrap(); // the next flush drains it again
    }
    assert_eq!(quarantined, 0);
}

/// The bug this exists for: a batch rejected on its content is re-sent every
/// flush interval forever, wedging the stream and feeding the DP's breaker
/// (prod 2026-07-15: ~12 failures/min/stream for 2.5h). At the bound it must
/// be discarded so the stream can drain again.
#[test]
fn batch_is_quarantined_once_it_hits_the_attempt_bound() {
    let ws = Uuid::nil();
    let mut map: HashMap<Uuid, Vec<EventPayload>> = HashMap::new();
    let (mut dropped, mut quarantined) = (0u64, 0u64);
    let mut failures = HashMap::new();

    // Three flush cycles: drain the buffer, fail, requeue — until the bound.
    let mut batch = vec![event("a"), event("b")];
    for _ in 0..3 {
        requeue_or_quarantine(
            &mut map,
            &mut dropped,
            &mut failures,
            &mut quarantined,
            "events",
            ws,
            batch,
            3,
        );
        batch = map.remove(&ws).unwrap_or_default();
    }

    assert_eq!(quarantined, 2, "the rejected rows are counted as discarded");
    assert!(
        map.get(&ws).is_none_or(|b| b.is_empty()),
        "the poison batch must not be put back"
    );
    assert!(
        !failures.contains_key(&("events", ws)),
        "counter resets after quarantine so the next batch starts clean"
    );
}

/// Rows that arrived *during* the failed write are innocent — they were
/// never attempted. Quarantine must discard only the batch that was
/// actually rejected.
#[test]
fn quarantine_keeps_rows_that_arrived_during_the_write() {
    let ws = Uuid::nil();
    let mut map: HashMap<Uuid, Vec<EventPayload>> = HashMap::new();
    map.insert(ws, vec![event("arrived-during-write")]);
    let (mut dropped, mut quarantined) = (0u64, 0u64);
    let mut failures = HashMap::new();

    requeue_or_quarantine(
        &mut map,
        &mut dropped,
        &mut failures,
        &mut quarantined,
        "events",
        ws,
        vec![event("poison")],
        1,
    );

    assert_eq!(quarantined, 1);
    assert_eq!(map[&ws].len(), 1);
    assert_eq!(map[&ws][0].track_id, "arrived-during-write");
}

/// A success between rejections means the backend is flaky, not the batch —
/// the run must restart so flakiness never accumulates into a quarantine.
#[test]
fn success_resets_the_consecutive_failure_run() {
    let ws = Uuid::nil();
    let bufs = Mutex::new(Buffers::default());
    bufs.lock()
        .unwrap()
        .flush_failures
        .insert(("events", ws), 2);

    clear_failures(&bufs, "events", ws);

    assert!(bufs.lock().unwrap().flush_failures.is_empty());
}

/// `0` restores the pre-existing retry-forever behaviour as an escape hatch.
#[test]
fn attempt_bound_of_zero_never_quarantines() {
    let ws = Uuid::nil();
    let mut map: HashMap<Uuid, Vec<EventPayload>> = HashMap::new();
    let (mut dropped, mut quarantined) = (0u64, 0u64);
    let mut failures = HashMap::new();

    for _ in 0..50 {
        requeue_or_quarantine(
            &mut map,
            &mut dropped,
            &mut failures,
            &mut quarantined,
            "events",
            ws,
            vec![event("a")],
            0,
        );
    }
    assert_eq!(quarantined, 0);
    assert_eq!(map[&ws].len(), 50);
}
