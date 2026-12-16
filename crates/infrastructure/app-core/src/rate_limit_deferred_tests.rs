//! [`Deferred`]'s unit tests, beside `rate_limit.rs` rather than inside it
//! (that file is over its size budget; domain S2-d moved them when the limiter
//! took its platform port).

use super::*;

/// A platform port with no database: these tests run outside a runtime,
/// so a [`Deferred`] never flushes and its port is never asked.
struct NoDatabase;

impl entity::platform_db::PlatformDb for NoDatabase {
    type Error = oxy_shared::errors::OxyError;

    fn connect(&self) -> entity::platform_db::ConnectFuture<'_, Self::Error> {
        Box::pin(async {
            Err(oxy_shared::errors::OxyError::DBError(
                "no database in this unit test".into(),
            ))
        })
    }

    fn master_key_text_for_signing(&self) -> Option<String> {
        None
    }

    fn seal(&self, _: &[u8]) -> Result<Vec<u8>, Self::Error> {
        Err(oxy_shared::errors::OxyError::DBError(
            "no master key in this unit test".into(),
        ))
    }

    fn open(&self, _: &[u8]) -> Result<Vec<u8>, Self::Error> {
        Err(oxy_shared::errors::OxyError::DBError(
            "no master key in this unit test".into(),
        ))
    }

    fn seal_bound(&self, plaintext: &[u8], _aad: &[u8]) -> Result<Vec<u8>, Self::Error> {
        self.seal(plaintext)
    }

    fn open_bound(&self, sealed: &[u8], _aad: &[u8]) -> Result<Vec<u8>, Self::Error> {
        self.open(sealed)
    }
}

fn at(secs: i64) -> DateTime<Utc> {
    DateTime::from_timestamp(secs, 0).unwrap()
}

const MINUTE: Duration = Duration::from_secs(60);

#[test]
fn a_deferred_limiter_answers_from_memory_and_gathers_deltas_per_key_and_window() {
    static D: Deferred = Deferred::new(&NoDatabase);
    let start = window_start(Utc::now(), MINUTE).timestamp();
    for _ in 0..2 {
        assert!(
            !D.over("k".into(), 5, MINUTE),
            "within this replica's budget"
        );
    }
    assert!(!D.over("other".into(), 5, MINUTE));
    // Two calls for `k`, one for `other`, gathered as deltas, not written,
    // and handed over in key order.
    let pending = D.take_pending();
    assert_eq!(
        pending,
        vec![
            (
                ("k".to_string(), start),
                PendingDelta {
                    delta: 2,
                    limit: 5,
                    window: MINUTE
                }
            ),
            (
                ("other".to_string(), start),
                PendingDelta {
                    delta: 1,
                    limit: 5,
                    window: MINUTE
                }
            ),
        ]
    );
    assert!(!D.has_pending(), "take leaves the map empty");
    // The pre-check still refuses this replica's own flood, and a refused
    // call joins no delta.
    for _ in 0..3 {
        D.over("k".into(), 5, MINUTE);
    }
    assert!(
        D.over("k".into(), 5, MINUTE),
        "the sixth call in the window"
    );
    assert_eq!(D.take_pending().len(), 1);
    assert_eq!(D.dropped_total(), 0);
}

/// Every replica must lock the same hot keys in the same order, or two
/// multi-row upserts deadlock: the batch a flush chunks is sorted by
/// `(key, window_start)` whatever order the map yields.
#[test]
fn a_flush_receives_its_rows_sorted_by_key_and_window() {
    static D: Deferred = Deferred::new(&NoDatabase);
    let start = window_start(Utc::now(), MINUTE).timestamp();
    for key in ["zeta", "alpha", "mid", "beta", "omega", "gamma"] {
        assert!(!D.over(key.into(), 10, MINUTE));
    }
    D.add_pending("alpha".into(), start - 60, 10, MINUTE);
    let batch = D.take_pending();
    let order: Vec<(String, i64)> = batch.iter().map(|(k, _)| k.clone()).collect();
    let mut sorted = order.clone();
    sorted.sort();
    assert_eq!(order, sorted);
    assert_eq!(
        order[0],
        ("alpha".to_string(), start - 60),
        "earlier window first"
    );
    assert_eq!(order[1], ("alpha".to_string(), start));
    for chunk in batch.chunks(DEFERRED_FLUSH_CHUNK) {
        let (sql, _) = flush_statement(chunk);
        assert!(sql.starts_with("INSERT INTO rate_limit_windows"));
    }
}

#[test]
fn a_flush_counts_every_call_it_wrote_toward_the_sweep() {
    // A synchronous take adds one: the 64th crosses the boundary.
    assert!(!crosses_gc_boundary(62, 1));
    assert!(crosses_gc_boundary(63, 1));
    // A flush of 40 calls from 30 crosses 64 at once; one of 10 does not.
    assert!(crosses_gc_boundary(30, 40));
    assert!(!crosses_gc_boundary(30, 10));
    // A flush that wrote nothing never sweeps.
    assert!(!crosses_gc_boundary(63, 0));
}

#[test]
fn a_flush_marks_over_the_keys_whose_returned_count_passed_their_limit() {
    static D: Deferred = Deferred::new(&NoDatabase);
    let start = window_start(Utc::now(), MINUTE).timestamp();
    let batch = vec![
        (
            ("a".to_string(), start),
            PendingDelta {
                delta: 3,
                limit: 10,
                window: MINUTE,
            },
        ),
        (
            ("b".to_string(), start),
            PendingDelta {
                delta: 1,
                limit: 10,
                window: MINUTE,
            },
        ),
    ];
    // Other replicas had already counted 8 for `a`: 11 > 10, over. `b` is
    // at 10, not over (the eleventh call is the first refused).
    D.apply_counts(&batch, &[("a".into(), start, 11), ("b".into(), start, 10)]);
    assert!(
        D.over("a".into(), 10, MINUTE),
        "shared over, refused at once"
    );
    assert!(!D.over("b".into(), 10, MINUTE));
    // An over from an earlier window is dead.
    D.mark_over("stale".into(), start - 60);
    assert!(!D.marked_over("stale", start));
}

#[test]
fn the_pending_map_is_bounded_and_drops_past_it() {
    static D: Deferred = Deferred::new(&NoDatabase);
    for i in 0..DEFERRED_MAX_PENDING {
        assert!(!D.over(format!("k{i}"), 5, MINUTE));
    }
    assert_eq!(D.dropped_total(), 0);
    assert!(!D.over("one-too-many".into(), 5, MINUTE), "still answered");
    assert_eq!(
        D.dropped_total(),
        1,
        "but not counted towards the shared table"
    );
    // An existing pair still accumulates.
    assert!(!D.over("k0".into(), 5, MINUTE));
    assert_eq!(D.take_pending().len(), DEFERRED_MAX_PENDING);
}

#[test]
fn a_flush_statement_is_one_multi_row_upsert_with_four_parameters_per_row() {
    let start = window_start(at(1_000_000_020), MINUTE).timestamp();
    let chunk = vec![
        (
            ("a".to_string(), start),
            PendingDelta {
                delta: 2,
                limit: 5,
                window: MINUTE,
            },
        ),
        (
            ("b".to_string(), start),
            PendingDelta {
                delta: 1,
                limit: 5,
                window: MINUTE,
            },
        ),
    ];
    let (sql, values) = flush_statement(&chunk);
    assert!(sql.contains("VALUES ($1, $2, $3, $4), ($5, $6, $7, $8) ON CONFLICT"));
    assert!(sql.ends_with("RETURNING key, window_start, count"));
    assert_eq!(values.len(), 8);
}
