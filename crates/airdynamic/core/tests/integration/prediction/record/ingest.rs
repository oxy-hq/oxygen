//! An ingest call's run: its id covers the call's whole input, so no call is dropped as a
//! repeat of a different one.

use super::*;
use oxy_airdynamic::prediction::{IngestKey, decision_payload, ingest_run_id, prediction_payload};

fn key<'a>(world: &'a str, now_us: i64, payload: &'a [u8]) -> IngestKey<'a> {
    IngestKey {
        workspace_id: WS,
        world,
        world_kind: WorldKind::Real,
        source: PredictionSource::HostOp,
        now_us,
        payload,
    }
}

#[test]
fn ingest_run_id_is_deterministic() {
    let a = ingest_run_id(&key("shop", 5, b"rows"));
    assert_eq!(a, ingest_run_id(&key("shop", 5, b"rows")));
    assert_eq!(a.len(), 32, "the hex of an h128");
    assert_ne!(a, ingest_run_id(&key("shop", 6, b"rows")));
    assert_ne!(a, ingest_run_id(&key("shop", 5, b"other")));
    assert_ne!(a, ingest_run_id(&key("mall", 5, b"rows")));
    let other_ws = IngestKey {
        workspace_id: Uuid::from_u128(0xB8),
        ..key("shop", 5, b"rows")
    };
    assert_ne!(a, ingest_run_id(&other_ws));
    let http = IngestKey {
        source: PredictionSource::Http,
        ..key("shop", 5, b"rows")
    };
    assert_ne!(a, ingest_run_id(&http));
    let sim = IngestKey {
        world_kind: WorldKind::Sim,
        ..key("shop", 5, b"rows")
    };
    assert_ne!(
        a,
        ingest_run_id(&sim),
        "a sim call is not a repeat of a real one"
    );
}

#[test]
fn payloads_cover_every_value() {
    let r = rows("pusher", &[next_day("A")]);
    let mut q = r.clone();
    q.q[0] += 1.0;
    let mut point = r.clone();
    point.point[0] = Some(1.0);
    for changed in [q, point] {
        assert_ne!(prediction_payload(&r), prediction_payload(&changed));
    }
    assert_eq!(prediction_payload(&r), prediction_payload(&r.clone()));
    assert_ne!(
        decision_payload(&decision(10.0)),
        decision_payload(&decision(12.0))
    );
}

/// Two calls in one microsecond with the same keys but other values are two runs: both land.
#[tokio::test]
async fn same_now_same_keys_other_values_both_land() {
    let s = stack(LIVE_NOW);
    let (at, w) = (target(), world());
    let c = call(&at, &w, PredictionSource::HostOp);
    let first = rows("pusher", &[next_day("A")]);
    let mut second = first.clone();
    second.q.iter_mut().for_each(|v| *v += 1.0);
    for r in [first, second] {
        let out = record_predictions(&s.record_ports(), &c, r).await.unwrap();
        assert_eq!(out.accepted, 1, "{:?}", out.rejected);
    }
    let runs = s.store.committed_runs();
    assert_eq!(runs.len(), 2, "two committed runs");
    assert_ne!(runs[0].run_id, runs[1].run_id);
    for run in &runs {
        assert!(s.store.rows_in(&run.run_id) > 0, "{} appended", run.run_id);
    }

    let (at, w) = (target(), acting_world());
    let c = call(&at, &w, PredictionSource::HostOp);
    for taken in [10.0, 12.0] {
        record_decisions(&s.record_ports(), &c, decision(taken))
            .await
            .unwrap();
    }
    assert_eq!(s.store.committed_runs().len(), 4, "two decision runs too");
}

/// A producer-only feature (no stage declares it).
const PROMO: &str = "promo.flag";

/// The committed state rows of series A.
async fn committed_state(s: &Stack) -> Vec<(i64, String, f64)> {
    let prior = s.store.committed(&scope(D - 5, D + 5)).await.unwrap();
    let st = &prior.state;
    (0..st.len())
        .filter(|&i| st.series[i] == SeriesKey::new("shop", "units", "A"))
        .map(|i| (st.t[i], st.feature[i].0.to_string(), st.value[i]))
        .collect()
}

/// One call, two horizons of one entity issued together: one state row per (series, issue
/// step, feature), not one per row.
#[tokio::test]
async fn multi_horizon_push_writes_one_state_row_per_key() {
    let s = stack(LIVE_NOW);
    let (at, w) = (target(), world());
    let c = call(&at, &w, PredictionSource::HostOp);
    let issued = D * DAY_US + 10 * HOUR_US;
    let h1 = super::super::with(row("A", D + 1, issued), &[(PROMO, 1.0)]);
    let h2 = super::super::with(row("A", D + 2, issued), &[(PROMO, 1.0)]);
    let out = record_predictions(&s.record_ports(), &c, rows("pusher", &[h1, h2]))
        .await
        .unwrap();
    assert_eq!(out.accepted, 2, "{:?}", out.rejected);
    let appended = s.store.appended();
    assert_eq!(appended.len(), 1);
    assert_eq!(appended[0].state.len(), 1, "{:?}", appended[0].state);
    assert_eq!(committed_state(&s).await, vec![(D, PROMO.to_string(), 1.0)]);
}

/// A feature a stage declares is world state, L1's alone: a push call never writes it, and the
/// producer-only feature beside it is written.
#[tokio::test]
async fn push_never_writes_a_world_state_feature() {
    let s = stack(LIVE_NOW);
    let (at, w) = (target(), world());
    let c = call(&at, &w, PredictionSource::Http);
    let r = super::super::with(next_day("A"), &[(STOCK, 40.0), (PROMO, 1.0)]);
    let out = record_predictions(&s.record_ports(), &c, rows("pusher", &[r]))
        .await
        .unwrap();
    assert_eq!(out.accepted, 1, "{:?}", out.rejected);
    assert_eq!(committed_state(&s).await, vec![(D, PROMO.to_string(), 1.0)]);
}

/// `a`'s rows, then `b`'s.
fn both(mut a: DecisionRows, b: DecisionRows) -> DecisionRows {
    a.series.extend(b.series);
    a.t.extend(b.t);
    a.action.extend(b.action);
    a.recommended.extend(b.recommended);
    a.taken.extend(b.taken);
    a.propensity.extend(b.propensity);
    a.arm.extend(b.arm);
    a.policy_version.extend(b.policy_version);
    a
}

/// One call appends at most one decision row per key: bit-identical rows collapse to the first,
/// and rows of one key that differ are all rejected (`DuplicateId`), as the prediction writer
/// and L1 treat theirs.
#[tokio::test]
async fn one_decision_row_per_key_per_call() {
    let s = stack(LIVE_NOW);
    let (at, w) = (target(), acting_world());
    let c = call(&at, &w, PredictionSource::HostOp);
    let out = record_decisions(&s.record_ports(), &c, both(decision(10.0), decision(12.0)))
        .await
        .unwrap();
    assert_eq!(out.accepted, 0);
    let dup = |row| RowIssue {
        row,
        code: IssueCode::DuplicateId,
    };
    assert_eq!(out.rejected, vec![dup(0), dup(1)]);
    assert_eq!(s.store.appended()[0].decisions.len(), 0);

    s.clock.advance(1);
    let out = record_decisions(&s.record_ports(), &c, both(decision(10.0), decision(10.0)))
        .await
        .unwrap();
    assert_eq!((out.accepted, out.rejected.len()), (2, 0));
    assert_eq!(s.store.appended()[1].decisions.taken, vec![10.0]);
}

/// A push door refuses a producer the world declares `source: warehouse`, before any I/O.
#[tokio::test]
async fn push_door_refuses_a_warehouse_producer() {
    let s = stack(LIVE_NOW);
    let (at, w) = (target(), world());
    for source in [PredictionSource::HostOp, PredictionSource::Http] {
        let got = record_predictions(
            &s.record_ports(),
            &call(&at, &w, source),
            rows("vendor", &[next_day("A")]),
        )
        .await;
        assert!(
            matches!(&got, Err(RunError::Port(PortError::Refused(m))) if m.contains("warehouse")),
            "{source:?}: {got:?}"
        );
    }
    assert!(s.store.ops().is_empty(), "refused before any read");
    assert_eq!(s.registry.len(), 0);
}

/// [`FakeModule`] whose ingest names its rows for the push producer `pusher`.
struct AsPusher;

#[async_trait::async_trait]
impl WorldModuleRunner for AsPusher {
    async fn derive(&self, c: &ModuleCall<'_>, rows: StageRows) -> Result<StageRows, PortError> {
        FakeModule.derive(c, rows).await
    }
    async fn observe(
        &self,
        c: &ModuleCall<'_>,
        rows: &StageRows,
        aux: Option<&StageRows>,
    ) -> Result<ObservedRows, PortError> {
        FakeModule.observe(c, rows, aux).await
    }
    async fn events(&self, c: &ModuleCall<'_>, rows: &StageRows) -> Result<EventBatch, PortError> {
        FakeModule.events(c, rows).await
    }
    async fn ingest(
        &self,
        c: &ModuleCall<'_>,
        producer: &str,
        rows: &StageRows,
    ) -> Result<ProducerRows, PortError> {
        let mut out = FakeModule.ingest(c, producer, rows).await?;
        out.producer = Arc::from("pusher");
        Ok(out)
    }
}

/// The pull refuses rows its module names for a push producer: no registry row.
#[tokio::test]
async fn pull_refuses_a_push_producer() {
    let s = stack(LIVE_NOW);
    s.semantic
        .set(&VENDOR_MEASURES, vendor_rows(&[("A", ISSUED, 12.0)]));
    let (w, b) = (world(), build());
    let window = Window {
        from: D + 1,
        to: D + 1,
        settled_through: D,
    };
    let l1 = StateBatch::default();
    let c = PullCall {
        params: &Default::default(),
        workspace_id: WS,
        world: &w,
        world_kind: WorldKind::Real,
        build: &b,
        window: &window,
        l1_state: &l1,
        now_us: LIVE_NOW,
    };
    let ports = Ports {
        module: Arc::new(AsPusher),
        ..s.ports()
    };
    let got = pull(&ports, &c, &Prior::default()).await;
    assert!(
        matches!(&got, Err(RunError::Port(PortError::Refused(m))) if m.contains("push")),
        "{got:?}"
    );
    assert_eq!(s.registry.len(), 0);
}
