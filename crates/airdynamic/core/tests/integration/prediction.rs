//! The writer's pure core (design §11.1): ids, horizon, as-of, leakage, support and first-seen.

use oxy_airdynamic::batch::{FeatureId, PredictionBatch, SeriesKey, StateBatch, TargetId};
use oxy_airdynamic::error::{IssueCode, RowIssue};
use oxy_airdynamic::ports::PortError;
use oxy_airdynamic::ports::control::{CompiledWorld, ModelIdentity};
use oxy_airdynamic::ports::store::SupportBins;
use oxy_airdynamic::prediction::{
    MAX_RECORD_ROWS, RecordContext, RecordInput, RecordPlan, check_declared, checked_identities,
    identities, plan_record,
};
use oxy_airdynamic::rows::ProducerRows;
use oxy_airdynamic::run_error::RunError;
use oxy_airdynamic::support::{SupportParams, support_fit, support_pairs_fit};
use oxy_airdynamic_wire::codes::{CheckCode, WorldKind};
use oxy_airdynamic_wire::ids::{PredictionKey, prediction_id};
use oxy_airdynamic_wire::world::parse_world;
use proptest::prelude::*;
use std::collections::BTreeMap;
use std::sync::Arc;
use uuid::Uuid;

const SHOP: &str = r#"
name: shop
module: ./shop.world.ts
stages:
  - name: daily
    grain: { entity: stores.store, time: sales.day, step: day }
    state: [inv.stock, list.price]
    support_pairs: [[list.price, inv.stock]]
  - name: plain
    grain: { entity: stores.store, time: sales.day, step: day }
    auxiliary: [stores.open]
targets:
  - { name: units, stage: daily, actual: sales.units, support: [0, .inf] }
  - { name: visits, stage: plain, actual: sales.visits, support: [0, .inf] }
producers:
  - { name: pusher, source: push, targets: [units, visits] }
  - name: vendor
    source: warehouse
    target: units
    rows: [vf.p50]
    issued_at: vf.issued_at
    model_version: vf.model_version
    available_lag: { inv.stock: 6h }
scoring:
  schedule: "0 5 * * *"
  observation_lag: 1d
  settle_after: 2d
  horizons: [1]
  coverage: [0.8]
"#;

const DAY_US: i64 = 86_400_000_000;
const HOUR_US: i64 = 3_600_000_000;
/// 2026-03-07, in days since the epoch (UTC).
const D: i64 = 20_519;
const STOCK: &str = "inv.stock";
const PRICE: &str = "list.price";

fn world() -> CompiledWorld {
    CompiledWorld {
        def: parse_world(SHOP).unwrap(),
        revision: Arc::from("rev-1"),
        schema_hash: [0; 16],
    }
}

/// One input row: issued at `issued_at`, for step `t`, quantiles `q` at the levels of [`rows`].
#[derive(Debug, Clone)]
struct Row {
    target: &'static str,
    entity: String,
    t: i64,
    issued_at: i64,
    q: [f64; 3],
    features: Vec<(&'static str, f64)>,
}

fn row(entity: &str, t: i64, issued_at: i64) -> Row {
    Row {
        target: "units",
        entity: entity.into(),
        t,
        issued_at,
        q: [1.0, 2.0, 3.0],
        features: vec![],
    }
}

/// Issued at 10:00 UTC on day `D`, for day `D + 1`.
fn next_day(entity: &str) -> Row {
    row(entity, D + 1, D * DAY_US + 10 * HOUR_US)
}

fn rows(producer: &str, rs: &[Row]) -> ProducerRows {
    let names: Vec<&str> = rs
        .iter()
        .flat_map(|r| r.features.iter().map(|f| f.0))
        .collect();
    let mut features: BTreeMap<FeatureId, Vec<f64>> = BTreeMap::new();
    for name in names {
        let col = rs
            .iter()
            .map(|r| r.features.iter().find(|f| f.0 == name).map_or(0.0, |f| f.1))
            .collect();
        features.insert(FeatureId::from(name), col);
    }
    ProducerRows {
        producer: Arc::from(producer),
        target: rs.iter().map(|r| TargetId::from(r.target)).collect(),
        entity: rs.iter().map(|r| Arc::from(r.entity.as_str())).collect(),
        t: rs.iter().map(|r| r.t).collect(),
        issued_at: rs.iter().map(|r| r.issued_at).collect(),
        model_version: rs.iter().map(|_| Arc::from("v1")).collect(),
        config_hash: rs.iter().map(|_| Arc::from("c1")).collect(),
        levels: vec![0.1, 0.5, 0.9],
        q: rs.iter().flat_map(|r| r.q).collect(),
        point: vec![None; rs.len()],
        prob: vec![None; rs.len()],
        epistemic_sd: vec![None; rs.len()],
        features,
        feature_available_at: BTreeMap::new(),
    }
}

/// `rows` with feature `f`'s availability per row.
fn stamped(mut r: ProducerRows, f: &str, at: Vec<Option<i64>>) -> ProducerRows {
    r.feature_available_at.insert(FeatureId::from(f), at);
    r
}

/// Everything a plan reads besides the rows.
#[derive(Default)]
struct Ctx {
    state: StateBatch,
    support: Vec<SupportBins>,
    existing: Vec<PredictionBatch>,
}

fn plan_at(r: &ProducerRows, c: &Ctx, now_us: i64) -> Result<RecordPlan, RunError> {
    let ids: BTreeMap<ModelIdentity, Uuid> = identities("shop", r)
        .into_iter()
        .zip((1u128..).map(Uuid::from_u128))
        .collect();
    plan_with(r, c, now_us, &ids)
}

fn plan_with(
    r: &ProducerRows,
    c: &Ctx,
    now_us: i64,
    model_ids: &BTreeMap<ModelIdentity, Uuid>,
) -> Result<RecordPlan, RunError> {
    let def = world();
    let ctx = RecordContext {
        state: &c.state,
        support: &c.support,
        existing: &c.existing,
        model_ids,
        now_us,
    };
    plan_record(&RecordInput {
        def: &def,
        world_kind: WorldKind::Real,
        rows: r,
        ctx: &ctx,
    })
}

/// Before the target day starts: one minute after a [`next_day`] issue.
const LIVE_NOW: i64 = D * DAY_US + 10 * HOUR_US + 60_000_000;

fn plan(r: &ProducerRows, c: &Ctx) -> RecordPlan {
    plan_at(r, c, LIVE_NOW).unwrap()
}

fn series(entity: &str) -> SeriesKey {
    SeriesKey::new("shop", "units", entity)
}

fn state(entries: &[(&str, &str, i64, f64, i64)]) -> StateBatch {
    let mut s = StateBatch::default();
    for &(entity, feature, t, value, available_at) in entries {
        s.series.push(series(entity));
        s.t.push(t);
        s.feature.push(FeatureId::from(feature));
        s.value.push(value);
        s.available_at.push(available_at);
    }
    s
}

fn checks(p: &RecordPlan) -> Vec<(CheckCode, u64)> {
    (0..p.findings.len())
        .map(|i| (p.findings.check[i], p.findings.count[i]))
        .collect()
}

fn has(p: &RecordPlan, code: CheckCode) -> bool {
    p.findings.check.contains(&code)
}

fn only(p: &RecordPlan) -> &PredictionBatch {
    assert_eq!(p.accepted.len(), 1, "one level grid");
    &p.accepted[0]
}

/// History where price sits in [1, 5] while stock is under 50, and in [6, 10] above.
fn history() -> (Vec<f64>, Vec<f64>) {
    let stock: Vec<f64> = (0..100).map(f64::from).collect();
    let price = (0..100)
        .map(|i| f64::from(if i < 50 { 1 + i % 5 } else { 6 + i % 5 }))
        .collect();
    (stock, price)
}

fn params() -> SupportParams {
    SupportParams {
        bins: 4,
        tail: 0.0,
        n_min: 1,
    }
}

fn bins(with_pairs: bool) -> SupportBins {
    bins_for("pusher", with_pairs)
}

fn bins_for(producer: &str, with_pairs: bool) -> SupportBins {
    let (stock, price) = history();
    let p = params();
    let pair_summary = with_pairs.then(|| support_pairs_fit(&[(&price, &stock)], &p).unwrap());
    SupportBins {
        producer: Arc::from(producer),
        model_version: Arc::from("v1"),
        features: vec![FeatureId::from(STOCK), FeatureId::from(PRICE)],
        params: p,
        summary: support_fit(&[&stock, &price], &p).unwrap(),
        pairs: vec![(FeatureId::from(PRICE), FeatureId::from(STOCK))],
        pair_summary,
    }
}

fn with(mut r: Row, features: &[(&'static str, f64)]) -> Row {
    r.features = features.to_vec();
    r
}

#[test]
fn ids_and_horizon() {
    let r = next_day("A");
    let p = plan(&rows("pusher", std::slice::from_ref(&r)), &Ctx::default());
    let b = only(&p);
    let want = prediction_id(&PredictionKey {
        world: "shop",
        world_kind: WorldKind::Real,
        target: "units",
        series_key: "shop|units|A",
        producer: "pusher",
        model_version: "v1",
        config_hash: "c1",
        issued_at_us: r.issued_at,
        target_step: D + 1,
    });
    assert_eq!(b.id, vec![want]);
    assert_eq!(b.horizon, vec![1]);
    assert_eq!(b.series, vec![series("A")]);
    assert_eq!(b.recorded_at, vec![LIVE_NOW]);
    assert_eq!(b.backfill, vec![false]);
    assert_eq!(b.producer[0].model_id, Uuid::from_u128(1));
    assert_eq!(&*b.producer[0].family, "pusher");
    assert!(p.rejected.is_empty());
    assert_eq!(MAX_RECORD_ROWS, 10_000);
}

#[test]
fn incoming_computed_fields_are_ignored() {
    // ProducerRows carries no backfill flag to trust: one recorded after the target day
    // started is a backfill whatever the caller meant.
    let late = (D + 1) * DAY_US + HOUR_US;
    let p = plan_at(&rows("pusher", &[next_day("A")]), &Ctx::default(), late).unwrap();
    assert_eq!(only(&p).backfill, vec![true]);
    assert_eq!(only(&p).recorded_at, vec![late]);
}

#[test]
fn issued_more_than_a_step_before_record_is_backfill() {
    let r = row("A", D + 3, D * DAY_US);
    let p = plan_at(
        &rows("pusher", &[r]),
        &Ctx::default(),
        D * DAY_US + DAY_US + 1,
    )
    .unwrap();
    assert_eq!(only(&p).backfill, vec![true]);
}

#[test]
fn resend_keeps_first_seen() {
    let r = rows("pusher", &[next_day("A")]);
    let first = plan(&r, &Ctx::default());
    let ctx = Ctx {
        existing: first.accepted.clone(),
        ..Ctx::default()
    };
    let after_start = (D + 1) * DAY_US + 5 * HOUR_US;
    let again = plan_at(&r, &ctx, after_start).unwrap();
    assert!(again.accepted.is_empty(), "no backfill version is appended");
    assert_eq!(again.unchanged, 1);
    assert!(again.state.is_empty());
    assert_eq!(checks(&again), vec![(CheckCode::Unchanged, 1)]);
}

#[test]
fn changed_resend_is_a_new_version() {
    let first = plan(&rows("pusher", &[next_day("A")]), &Ctx::default());
    let mut changed = next_day("A");
    changed.q = [1.0, 2.5, 3.0];
    let ctx = Ctx {
        existing: first.accepted.clone(),
        ..Ctx::default()
    };
    let after_start = (D + 1) * DAY_US + 5 * HOUR_US;
    let again = plan_at(&rows("pusher", &[changed]), &ctx, after_start).unwrap();
    let b = only(&again);
    assert_eq!(b.id, only(&first).id, "same key, so the same id");
    assert_eq!(b.recorded_at, vec![after_start]);
    assert_eq!(b.backfill, vec![true]);
    assert_eq!(b.q, vec![1.0, 2.5, 3.0]);
    assert_eq!(again.unchanged, 0);
}

#[test]
fn negative_horizon_is_an_invalid_row() {
    let r = row("A", D - 1, D * DAY_US + 10 * HOUR_US);
    let p = plan(&rows("pusher", &[r]), &Ctx::default());
    assert!(p.accepted.is_empty());
    let want = RowIssue {
        row: 0,
        code: IssueCode::NegativeHorizon,
    };
    assert_eq!(p.rejected, vec![want]);
    assert_eq!(checks(&p), vec![(CheckCode::InvalidRow, 1)]);
}

#[test]
fn bad_quantiles_are_rejected() {
    let mut r = next_day("A");
    r.q = [3.0, 2.0, 1.0];
    let p = plan(&rows("pusher", &[next_day("B"), r]), &Ctx::default());
    assert_eq!(only(&p).len(), 1);
    assert_eq!(p.rejected[0].row, 1);
    assert_eq!(p.rejected[0].code, IssueCode::NonMonotoneQuantiles);
    assert!(has(&p, CheckCode::InvalidRow));
}

#[test]
fn feature_after_issue_is_invisible_not_a_leak() {
    // Ruling (Task 6, 4): state not yet available at issue is not seen, so nothing leaks.
    let r = next_day("A");
    let ctx = Ctx {
        state: state(&[("A", STOCK, D - 1, 40.0, r.issued_at + HOUR_US)]),
        ..Ctx::default()
    };
    let p = plan(&rows("pusher", &[r]), &ctx);
    assert_eq!(only(&p).len(), 1);
    assert!(p.rejected.is_empty());
    assert!(!has(&p, CheckCode::Leak));
}

#[test]
fn late_feature_is_a_leak() {
    let r = with(next_day("A"), &[(STOCK, 10.0)]);
    let late = stamped(
        rows("pusher", std::slice::from_ref(&r)),
        STOCK,
        vec![Some(r.issued_at + 1)],
    );
    let p = plan(&late, &Ctx::default());
    assert!(p.accepted.is_empty());
    let want = RowIssue {
        row: 0,
        code: IssueCode::Leak,
    };
    assert_eq!(p.rejected, vec![want]);
    assert_eq!(checks(&p), vec![(CheckCode::Leak, 1)]);
}

#[test]
fn on_time_or_unstamped_feature_is_accepted() {
    let rs = [
        with(next_day("A"), &[(STOCK, 10.0)]),
        with(next_day("B"), &[(STOCK, 10.0)]),
        with(next_day("C"), &[(STOCK, 10.0)]),
    ];
    let at = vec![None, Some(rs[1].issued_at), Some(rs[2].issued_at - DAY_US)];
    let p = plan(&stamped(rows("pusher", &rs), STOCK, at), &Ctx::default());
    assert!(p.rejected.is_empty());
    assert_eq!(only(&p).len(), 3);
    // Each own feature is stored with its availability; unstamped means `issued_at`.
    let mut got: Vec<(SeriesKey, i64)> = p
        .state
        .series
        .iter()
        .cloned()
        .zip(p.state.available_at.iter().copied())
        .collect();
    got.sort();
    let want = vec![
        (series("A"), rs[0].issued_at),
        (series("B"), rs[1].issued_at),
        (series("C"), rs[2].issued_at - DAY_US),
    ];
    assert_eq!(got, want);
}

#[test]
fn own_features_never_leak_and_become_state() {
    let r = with(next_day("A"), &[(STOCK, 40.0)]);
    let ctx = Ctx {
        state: state(&[("A", STOCK, D - 1, 40.0, r.issued_at + HOUR_US)]),
        ..Ctx::default()
    };
    let p = plan(&rows("pusher", std::slice::from_ref(&r)), &ctx);
    assert_eq!(only(&p).len(), 1);
    assert_eq!(p.state.series, vec![series("A")]);
    assert_eq!(p.state.t, vec![D]);
    assert_eq!(p.state.feature, vec![FeatureId::from(STOCK)]);
    assert_eq!(p.state.value, vec![40.0]);
    assert_eq!(p.state.available_at, vec![r.issued_at]);
}

#[test]
fn older_available_value_is_used_when_newer_is_not() {
    // Day D−1's stock lands after the issue, so the state at issue is day D−2's (in range).
    let r = with(next_day("A"), &[(PRICE, 3.0)]);
    let ctx = Ctx {
        support: vec![bins(true)],
        state: state(&[
            ("A", STOCK, D - 2, 10.0, r.issued_at - DAY_US),
            ("A", STOCK, D - 1, 500.0, r.issued_at + HOUR_US),
        ]),
        ..Ctx::default()
    };
    let p = plan(&rows("pusher", &[r]), &ctx);
    assert!(
        p.rejected.is_empty(),
        "an unavailable value is invisible, not a leak"
    );
    assert_eq!(only(&p).support_violation, vec![0]);
    assert!(p.findings.is_empty());
}

#[test]
fn available_lag_makes_history_visible() {
    // Backfilled history: day D−1's stock was first observed a month later. The vendor
    // declares a 6 h lag, so it is visible from 06:00 on day D, before the 10:00 issue.
    let r = with(next_day("A"), &[(PRICE, 3.0)]);
    let ctx = Ctx {
        support: vec![bins_for("vendor", true), bins(true)],
        state: state(&[("A", STOCK, D - 1, 10.0, r.issued_at + 30 * DAY_US)]),
        ..Ctx::default()
    };
    let vendor = plan(&rows("vendor", std::slice::from_ref(&r)), &ctx);
    assert_eq!(only(&vendor).support_violation, vec![0]);
    assert!(vendor.findings.is_empty());
    // With no lag declared the same history is invisible: out of support, not a leak.
    let pusher = plan(&rows("pusher", &[r]), &ctx);
    assert!(pusher.rejected.is_empty());
    assert_eq!(only(&pusher).support_violation, vec![1]);
    assert!(has(&pusher, CheckCode::StateMissing));
}

#[test]
fn support_violation_set_at_record() {
    let ctx = Ctx {
        support: vec![bins(true)],
        ..Ctx::default()
    };
    let inside = with(next_day("A"), &[(STOCK, 10.0), (PRICE, 3.0)]);
    let outside = with(next_day("B"), &[(STOCK, 10.0), (PRICE, 50.0)]);
    let p = plan(&rows("pusher", &[inside, outside]), &ctx);
    let b = only(&p);
    let mut got: Vec<(SeriesKey, u16)> = b
        .series
        .iter()
        .cloned()
        .zip(b.support_violation.iter().copied())
        .collect();
    got.sort();
    assert_eq!(got, vec![(series("A"), 0), (series("B"), 2)]);
    assert_eq!(checks(&p), vec![(CheckCode::SupportViolation, 1)]);
    assert_eq!(p.findings.value[0], Some(2.0));
    assert_eq!(p.findings.series[0], Some(series("B")));
}

#[test]
fn no_bins_is_unfitted() {
    let r = with(next_day("A"), &[(STOCK, 10.0), (PRICE, 3.0)]);
    let p = plan(
        &rows("pusher", &[r.clone(), with(next_day("B"), &[])]),
        &Ctx::default(),
    );
    assert_eq!(only(&p).support_violation, vec![0, 0]);
    assert_eq!(checks(&p), vec![(CheckCode::SupportUnfitted, 2)]);
    // A stage with no binned feature and no pairs has nothing to fit: no finding.
    let mut plain = next_day("A");
    plain.target = "visits";
    let p = plan(&rows("pusher", &[plain]), &Ctx::default());
    assert_eq!(only(&p).support_violation, vec![0]);
    assert!(p.findings.is_empty());
}

#[test]
fn missing_state_is_out_of_support() {
    let ctx = Ctx {
        support: vec![bins(true)],
        ..Ctx::default()
    };
    // Stock (feature 0) has no value at issue: not in the row, not in the state.
    let r = with(next_day("A"), &[(PRICE, 3.0)]);
    let p = plan(&rows("pusher", &[r]), &ctx);
    assert_eq!(only(&p).support_violation, vec![1]);
    assert!(has(&p, CheckCode::StateMissing));
    assert!(has(&p, CheckCode::SupportViolation));
}

#[test]
fn state_at_issue_fills_a_feature() {
    let r = with(next_day("A"), &[(PRICE, 3.0)]);
    let ctx = Ctx {
        support: vec![bins(true)],
        state: state(&[
            ("A", STOCK, D - 1, 10.0, r.issued_at - HOUR_US),
            // A later step is not the state at issue.
            ("A", STOCK, D + 1, 500.0, r.issued_at - HOUR_US),
        ]),
        ..Ctx::default()
    };
    let p = plan(&rows("pusher", &[r]), &ctx);
    assert_eq!(only(&p).support_violation, vec![0]);
    assert!(p.findings.is_empty());
}

#[test]
fn pair_violation_is_f_plus_one_plus_j() {
    let ctx = Ctx {
        support: vec![bins(true)],
        ..Ctx::default()
    };
    // Price 9 is inside its marginal range, but at stock 10 only prices 1..=5 were seen.
    let r = with(next_day("A"), &[(STOCK, 10.0), (PRICE, 9.0)]);
    let p = plan(&rows("pusher", &[r]), &ctx);
    assert_eq!(only(&p).support_violation, vec![3]);
}

#[test]
fn pairs_without_summary_are_unfitted() {
    let ctx = Ctx {
        support: vec![bins(false)],
        ..Ctx::default()
    };
    let r = with(next_day("A"), &[(STOCK, 10.0), (PRICE, 9.0)]);
    let p = plan(&rows("pusher", &[r]), &ctx);
    assert_eq!(only(&p).support_violation, vec![0], "marginal only");
    assert_eq!(checks(&p), vec![(CheckCode::SupportUnfitted, 1)]);
}

fn refused(r: Result<RecordPlan, RunError>) -> bool {
    matches!(r, Err(RunError::Port(PortError::Refused(_))))
}

#[test]
fn undeclared_producer_is_refused() {
    let def = world();
    let ghost = rows("ghost", &[next_day("A")]);
    assert!(refused(plan_at(&ghost, &Ctx::default(), LIVE_NOW)));
    assert!(check_declared(&def.def, &ghost).is_err());
    // A declared producer naming a target it does not produce.
    let mut r = next_day("A");
    r.target = "visits";
    let vendor = rows("vendor", &[r]);
    assert!(refused(plan_at(&vendor, &Ctx::default(), LIVE_NOW)));
    assert!(check_declared(&def.def, &rows("pusher", &[next_day("A")])).is_ok());
}

#[test]
fn identical_duplicate_rows_collapse_to_one() {
    let p = plan(
        &rows("pusher", &[next_day("A"), next_day("A")]),
        &Ctx::default(),
    );
    assert_eq!(only(&p).len(), 1);
    assert!(p.rejected.is_empty());
}

#[test]
fn any_differing_row_rejects_every_row_of_the_id() {
    let mut x = next_day("A");
    x.q = [1.0, 2.0, 4.0];
    let p = plan(
        &rows("pusher", &[x, next_day("A"), next_day("A")]),
        &Ctx::default(),
    );
    assert!(p.accepted.is_empty());
    let codes: Vec<(u32, IssueCode)> = p.rejected.iter().map(|i| (i.row, i.code)).collect();
    let dup = IssueCode::DuplicateId;
    assert_eq!(codes, vec![(0, dup), (1, dup), (2, dup)]);
}

#[test]
fn bins_for_another_stage_are_ignored() {
    // `pusher`'s bins fit the `daily` stage; `plain` declares nothing to check.
    let ctx = Ctx {
        support: vec![bins(true)],
        ..Ctx::default()
    };
    let mut plain = next_day("A");
    plain.target = "visits";
    let p = plan(&rows("pusher", &[plain]), &ctx);
    assert_eq!(only(&p).support_violation, vec![0]);
    assert!(p.findings.is_empty());
}

#[test]
fn rejected_is_in_row_order() {
    // Duplicates are rejected before the row checks, so this needs the final sort.
    let mut bad = next_day("B");
    bad.q = [3.0, 2.0, 1.0];
    let mut x = next_day("A");
    x.q = [1.0, 2.0, 4.0];
    let p = plan(
        &rows("pusher", &[next_day("C"), bad, x, next_day("A")]),
        &Ctx::default(),
    );
    let got: Vec<(u32, IssueCode)> = p.rejected.iter().map(|i| (i.row, i.code)).collect();
    let dup = IssueCode::DuplicateId;
    assert_eq!(
        got,
        vec![(1, IssueCode::NonMonotoneQuantiles), (2, dup), (3, dup)]
    );
}

#[test]
fn conflicting_duplicate_id_is_rejected() {
    let mut other = next_day("A");
    other.q = [1.0, 2.0, 4.0];
    let p = plan(
        &rows("pusher", &[next_day("A"), other, next_day("B")]),
        &Ctx::default(),
    );
    assert_eq!(only(&p).series, vec![series("B")]);
    let dup = IssueCode::DuplicateId;
    let codes: Vec<(u32, IssueCode)> = p.rejected.iter().map(|i| (i.row, i.code)).collect();
    assert_eq!(codes, vec![(0, dup), (1, dup)]);
    let invalid = p
        .findings
        .check
        .iter()
        .filter(|c| **c == CheckCode::InvalidRow);
    assert_eq!(invalid.count(), 2);
}

#[test]
fn rows_differing_only_in_features_are_not_collapsed() {
    let a = with(next_day("A"), &[(STOCK, 1.0)]);
    let b = with(next_day("A"), &[(STOCK, 2.0)]);
    let p = plan(&rows("pusher", &[a, b]), &Ctx::default());
    assert!(p.accepted.is_empty());
    assert_eq!(p.rejected.len(), 2);
}

#[test]
fn missing_model_id_for_an_accepted_row_is_an_error() {
    let r = rows("pusher", &[next_day("A")]);
    let got = plan_with(&r, &Ctx::default(), LIVE_NOW, &BTreeMap::new());
    assert!(
        matches!(got, Err(RunError::Kernel(_))),
        "never a nil model id"
    );
}

#[test]
fn a_rejected_only_identity_needs_no_id() {
    let mut bad = next_day("B");
    bad.q = [3.0, 2.0, 1.0];
    let mut r = rows("pusher", &[next_day("A"), bad]);
    r.model_version[1] = Arc::from("v2");
    // Task 7 upserts exactly these: the identities of rows that pass the row checks.
    let def = world();
    let passing = checked_identities(&def, WorldKind::Real, &r).unwrap();
    let versions: Vec<&str> = passing.iter().map(|i| &*i.model_version).collect();
    assert_eq!(versions, vec!["v1"]);
    let ids: BTreeMap<ModelIdentity, Uuid> = passing
        .into_iter()
        .map(|i| (i, Uuid::from_u128(7)))
        .collect();
    let p = plan_with(&r, &Ctx::default(), LIVE_NOW, &ids).unwrap();
    assert_eq!(only(&p).producer[0].model_id, Uuid::from_u128(7));
    assert_eq!(p.rejected.len(), 1);
}

#[test]
fn checked_identities_refuses_an_undeclared_producer() {
    let def = world();
    let ghost = rows("ghost", &[next_day("A")]);
    assert!(matches!(
        checked_identities(&def, WorldKind::Real, &ghost),
        Err(RunError::Port(PortError::Refused(_)))
    ));
}

#[test]
fn duplicates_differing_only_in_a_late_stamp_are_rejected_in_either_order() {
    let r = with(next_day("A"), &[(STOCK, 10.0)]);
    for at in [
        vec![None, Some(r.issued_at + 1)],
        vec![Some(r.issued_at + 1), None],
    ] {
        let rs = stamped(rows("pusher", &[r.clone(), r.clone()]), STOCK, at);
        let p = plan(&rs, &Ctx::default());
        assert!(p.accepted.is_empty());
        let codes: Vec<IssueCode> = p.rejected.iter().map(|i| i.code).collect();
        assert_eq!(codes, vec![IssueCode::DuplicateId, IssueCode::DuplicateId]);
    }
}

#[test]
fn identities_are_sorted_and_deduped() {
    let mut r = rows("pusher", &[next_day("B"), next_day("A"), next_day("C")]);
    r.model_version[2] = Arc::from("v0");
    let ids = identities("shop", &r);
    let versions: Vec<&str> = ids.iter().map(|i| &*i.model_version).collect();
    assert_eq!(versions, vec!["v0", "v1"]);
}

#[test]
fn accepted_rows_sort_by_id() {
    let p = plan(
        &rows("pusher", &[next_day("C"), next_day("A"), next_day("B")]),
        &Ctx::default(),
    );
    let ids = &only(&p).id;
    assert!(ids.windows(2).all(|w| w[0] < w[1]));
}

fn grace_us() -> i64 {
    DAY_US
}

/// Distinct (entity, t) keys, each with an issue time and quantiles.
fn arb_rows() -> impl Strategy<Value = Vec<Row>> {
    prop::collection::btree_map(
        (0u8..6, 0i64..6),
        (0i64..4 * DAY_US, 0.0f64..10.0, 0.0f64..5.0),
        1..12,
    )
    .prop_map(|m| {
        m.into_iter()
            .map(|((e, t), (issue, lo, w))| Row {
                q: [lo, lo + w, lo + 2.0 * w],
                ..row(&format!("e{e}"), D + t, D * DAY_US + issue)
            })
            .collect()
    })
}

/// Every accepted row as (id, recorded_at, backfill, q bits), sorted.
fn flat(p: &[PredictionBatch]) -> Vec<([u8; 16], i64, bool, Vec<u64>)> {
    let mut out: Vec<_> = p
        .iter()
        .flat_map(|b| {
            let k = b.levels.len();
            (0..b.len()).map(move |i| {
                let q = b.q[i * k..(i + 1) * k]
                    .iter()
                    .map(|x| x.to_bits())
                    .collect();
                (b.id[i], b.recorded_at[i], b.backfill[i], q)
            })
        })
        .collect();
    out.sort();
    out
}

proptest! {

    /// §12.5: a feature landing after `issued_at` is refused, every time.
    #[test]
    fn late_features_are_always_refused(
        rs in arb_rows(),
        lateness in prop::collection::vec(1i64..30 * DAY_US, 12),
    ) {
        let rs: Vec<Row> = rs.into_iter().map(|r| with(r, &[(STOCK, 10.0)])).collect();
        let at = rs.iter().zip(&lateness).map(|(r, l)| Some(r.issued_at + l)).collect();
        let p = plan_at(&stamped(rows("pusher", &rs), STOCK, at), &Ctx::default(), LIVE_NOW).unwrap();
        prop_assert!(p.accepted.is_empty());
        prop_assert_eq!(p.rejected.len(), rs.len());
        for i in &p.rejected {
            prop_assert!(matches!(i.code, IssueCode::Leak | IssueCode::NegativeHorizon));
        }
    }
    #[test]
    fn as_of_never_sees_the_future(rs in arb_rows(), now_off in 0i64..6 * DAY_US) {
        let now = D * DAY_US + now_off;
        let p = plan_at(&rows("pusher", &rs), &Ctx::default(), now).unwrap();
        for b in &p.accepted {
            for i in (0..b.len()).filter(|&i| !b.backfill[i]) {
                prop_assert!(b.recorded_at[i] <= b.t[i] * DAY_US);
                prop_assert!(b.recorded_at[i] - b.issued_at[i] <= grace_us());
            }
        }
    }

    #[test]
    fn split_record_equals_one(rs in arb_rows(), cut in 0usize..12, now_off in 0i64..6 * DAY_US) {
        let now = D * DAY_US + now_off;
        let cut = cut.min(rs.len());
        let one = plan_at(&rows("pusher", &rs), &Ctx::default(), now).unwrap();
        let head = plan_at(&rows("pusher", &rs[..cut]), &Ctx::default(), now).unwrap();
        let ctx = Ctx { existing: head.accepted.clone(), ..Ctx::default() };
        let tail = plan_at(&rows("pusher", &rs[cut..]), &ctx, now).unwrap();
        let mut both = head.accepted.clone();
        both.extend(tail.accepted);
        prop_assert_eq!(flat(&one.accepted), flat(&both));
        prop_assert_eq!(one.rejected.len(), head.rejected.len() + tail.rejected.len());
    }
}

mod record;
