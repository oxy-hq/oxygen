//! The record-command router: one queued command mapped onto one world's targets, entities
//! and steps (plan 4, R3 to R6).

use chrono::NaiveDateTime;
use oxy_airdynamic::grain::{Grain, grain_of, local_to_step, to_step};
use oxy_airdynamic::prediction::route::{BAND_LEVELS, Routed, SkipReason, route_command};
use oxy_airdynamic::scoring::DEFAULT_LEVELS;
use oxy_airdynamic_wire::command::{At, CommandGrain, CommandRow, Dist, RecordCommand};
use oxy_airdynamic_wire::world::{Step, WorldDef, parse_world};
use std::collections::BTreeMap;
use uuid::Uuid;

const STORE: &str = r#"
name: store
module: ./store.world.ts
stages:
  - name: daily
    grain: { entity: stores.store_id, time: sales.day, step: day, timezone: Australia/Sydney }
targets:
  - { name: net_sales, stage: daily, actual: sales.net_sales, support: [0, .inf] }
  - { name: units_sold, stage: daily, actual: sales.units, support: [0, .inf] }
producers:
  - name: anomaly_monitor
    source: push
    targets: [net_sales]
    from: { net_sales: store_sales.net_sales }
  - name: decision_reorder
    source: push
    targets: [units_sold]
scoring:
  schedule: "0 5 * * *"
  observation_lag: 1d
  settle_after: 2d
  horizons: [1]
  coverage: [0.8]
"#;

fn world() -> WorldDef {
    parse_world(STORE).unwrap()
}

fn day() -> Grain {
    grain_of(&world().stages[0].grain).unwrap()
}

fn dims(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

fn band(mean: f64, lo: f64, hi: f64) -> Dist {
    Dist::NormalBand {
        mean,
        lo,
        hi,
        level: 0.95,
    }
}

fn monitor_row() -> CommandRow {
    CommandRow {
        series: "store_sales.net_sales".into(),
        dims: dims(&[("stores.store_id", "7")]),
        at: At::PeriodStart {
            local: "2026-12-01T00:00:00".into(),
        },
        dist: band(100.0, 80.4, 119.6),
        issued_at_us: None,
    }
}

const ISSUED: i64 = 1_796_100_000_000_000; // 2026-12-01T05:00:00Z

fn command(producer: &str, rows: Vec<CommandRow>) -> RecordCommand {
    RecordCommand {
        workspace_id: Uuid::from_u128(1),
        producer: producer.into(),
        model_version: "v1".into(),
        config_hash: "h1".into(),
        issued_at_us: ISSUED,
        grain: CommandGrain {
            step: Step::Day,
            timezone: None,
        },
        rows,
    }
}

fn route(cmd: &RecordCommand) -> Routed {
    route_command(&world(), cmd)
}

fn skip_of(row: CommandRow) -> SkipReason {
    let out = route(&command("anomaly_monitor", vec![row]));
    assert!(out.rows.is_empty());
    assert_eq!(out.skipped.len(), 1);
    assert_eq!(out.skipped[0].0, 0);
    out.skipped[0].1
}

#[test]
fn route_maps_a_monitor_row() {
    let out = route(&command("anomaly_monitor", vec![monitor_row()]));
    assert!(out.skipped.is_empty());
    let r = &out.rows;
    r.check_shape().unwrap();
    assert_eq!(r.len(), 1);
    assert_eq!(&*r.producer, "anomaly_monitor");
    assert_eq!(&*r.target[0].0, "net_sales");
    assert_eq!(&*r.entity[0], "7");
    let local = NaiveDateTime::parse_from_str("2026-12-01T00:00:00", "%Y-%m-%dT%H:%M:%S").unwrap();
    assert_eq!(r.t[0], local_to_step(&day(), local));
    assert_eq!(r.issued_at[0], ISSUED);
    assert_eq!(&*r.model_version[0], "v1");
    assert_eq!(&*r.config_hash[0], "h1");
    assert!(r.features.is_empty());
    assert_eq!(r.levels.len(), 11);
    assert_eq!(r.levels, BAND_LEVELS);
    let at = |l: f64| r.levels.iter().position(|x| *x == l).unwrap();
    assert_eq!(r.q[at(0.5)], 100.0);
    assert!((r.q[at(0.975)] - 119.6).abs() < 1e-9);
    assert!((r.q[at(0.025)] - 80.4).abs() < 1e-9);
    assert_eq!(r.point[0], Some(100.0));
}

#[test]
fn band_levels_are_the_default_levels_and_the_tails() {
    let mut want: Vec<f64> = DEFAULT_LEVELS.to_vec();
    want.extend([0.025, 0.975]);
    want.sort_by(f64::total_cmp);
    assert_eq!(BAND_LEVELS.to_vec(), want);
}

#[test]
fn normal_band_clips_to_support() {
    let mut row = monitor_row();
    row.dist = band(1.0, -5.0, 7.0);
    let out = route(&command("anomaly_monitor", vec![row]));
    let q = &out.rows.q;
    assert_eq!(q.len(), 11);
    assert_eq!(q[0], 0.0);
    assert_eq!(q[1], 0.0);
    assert!(q.windows(2).all(|w| w[0] <= w[1]));
}

#[test]
fn route_skips_a_filtered_series() {
    let mut row = monitor_row();
    row.dims = dims(&[("stores.store_id", "7"), ("region", "west")]);
    assert_eq!(skip_of(row), SkipReason::FilteredSeries);
    let mut other = monitor_row();
    other.dims = dims(&[("region", "west")]);
    assert_eq!(skip_of(other), SkipReason::FilteredSeries);
}

#[test]
fn route_skips_no_entity_and_grain_mismatch() {
    let mut row = monitor_row();
    row.dims = BTreeMap::new();
    assert_eq!(skip_of(row), SkipReason::NoEntity);

    let mut cmd = command("anomaly_monitor", vec![monitor_row()]);
    cmd.grain.step = Step::Week;
    assert_eq!(route(&cmd).skipped, vec![(0, SkipReason::GrainMismatch)]);
    let mut cmd = command("anomaly_monitor", vec![monitor_row()]);
    cmd.grain.timezone = Some("UTC".into());
    assert_eq!(route(&cmd).skipped, vec![(0, SkipReason::GrainMismatch)]);
    let mut cmd = command("anomaly_monitor", vec![monitor_row()]);
    cmd.grain.timezone = Some("Australia/Sydney".into());
    assert!(route(&cmd).skipped.is_empty());
}

/// `STORE` with its stage in `zone`, or with no `timezone:` (UTC) when `None`.
fn world_in(zone: Option<&str>) -> WorldDef {
    let from = ", timezone: Australia/Sydney }";
    let to = zone.map_or(" }".to_string(), |z| format!(", timezone: {z} }}"));
    parse_world(&STORE.replace(from, &to)).unwrap()
}

/// Whether a monitor row in `want` routes into a stage in `stage`.
fn zone_routes(want: &str, stage: Option<&str>) -> bool {
    let mut cmd = command("anomaly_monitor", vec![monitor_row()]);
    cmd.grain.timezone = Some(want.into());
    let out = route_command(&world_in(stage), &cmd);
    match out.skipped.as_slice() {
        [] => true,
        [(0, SkipReason::GrainMismatch)] => false,
        other => panic!("{other:?}"),
    }
}

/// R4 compares zones as parsed `chrono_tz::Tz` values. chrono-tz 0.10 keeps each IANA link a
/// variant of its own with no link table (`Etc/UTC` is not `UTC`, `US/Pacific` is not
/// `America/Los_Angeles`, and `Tz::name()` echoes the link), so a link and its target still
/// differ: pinned here so a chrono-tz that resolves links shows up as a failing test.
#[test]
fn route_compares_zones_as_parsed_zones() {
    assert!(zone_routes("UTC", None), "an unset stage zone is UTC");
    assert!(zone_routes("UTC", Some("UTC")));
    assert!(zone_routes(
        "America/Los_Angeles",
        Some("America/Los_Angeles")
    ));

    let etc: chrono_tz::Tz = "Etc/UTC".parse().unwrap();
    assert_ne!(etc, chrono_tz::Tz::UTC);
    assert_eq!(etc.name(), "Etc/UTC");
    assert!(!zone_routes("Etc/UTC", None), "a link is not its target");
    assert!(!zone_routes("Etc/UTC", Some("UTC")));

    let pacific: chrono_tz::Tz = "US/Pacific".parse().unwrap();
    assert_ne!(pacific, chrono_tz::Tz::America__Los_Angeles);
    assert_eq!(pacific.name(), "US/Pacific");
    assert!(!zone_routes("US/Pacific", Some("America/Los_Angeles")));

    assert!(
        !zone_routes("Mars/Olympus", None),
        "an unparseable zone compares as a string"
    );
}

#[test]
fn route_skips_an_unmapped_series() {
    let mut row = monitor_row();
    row.series = "units_sold".into();
    assert_eq!(skip_of(row), SkipReason::NoTarget);
}

#[test]
fn route_maps_a_decision_offset() {
    let issued = 1_796_101_200_000_000; // 2026-12-01T05:00Z, 16:00 in Sydney
    let row = CommandRow {
        series: "units_sold".into(),
        dims: dims(&[("stores.store_id", "9")]),
        at: At::Offset { k: 2 },
        dist: Dist::Quantiles {
            levels: vec![0.05, 0.5, 0.95],
            q: vec![1.0, 2.0, 3.0],
        },
        issued_at_us: None,
    };
    let mut cmd = command("decision_reorder", vec![row]);
    cmd.issued_at_us = issued;
    let out = route(&cmd);
    assert!(out.skipped.is_empty());
    let r = &out.rows;
    r.check_shape().unwrap();
    assert_eq!(r.t[0], to_step(&day(), issued) + 2);
    assert_eq!(r.levels, vec![0.05, 0.5, 0.95]);
    assert_eq!(r.q, vec![1.0, 2.0, 3.0]);
    assert_eq!(r.point[0], None);
    assert_eq!(&*r.target[0].0, "units_sold");
}

#[test]
fn route_without_the_producer_skips_all() {
    let cmd = command("nobody", vec![monitor_row(), monitor_row()]);
    let out = route(&cmd);
    assert!(out.rows.is_empty());
    assert_eq!(
        out.skipped,
        vec![(0, SkipReason::NoProducer), (1, SkipReason::NoProducer)]
    );
}

#[test]
fn bad_period_and_bad_dist() {
    let mut row = monitor_row();
    row.at = At::PeriodStart {
        local: "yesterday".into(),
    };
    assert_eq!(skip_of(row), SkipReason::BadPeriod);

    let bad = [
        Dist::Quantiles {
            levels: vec![0.1, 0.9],
            q: vec![1.0],
        },
        Dist::Quantiles {
            levels: vec![0.0, 0.5],
            q: vec![1.0, 2.0],
        },
        Dist::Quantiles {
            levels: vec![0.5, 1.0],
            q: vec![1.0, 2.0],
        },
        Dist::Quantiles {
            levels: vec![0.9, 0.1],
            q: vec![1.0, 2.0],
        },
        Dist::Quantiles {
            levels: vec![0.5, 0.5],
            q: vec![1.0, 2.0],
        },
        band(1.0, 5.0, 2.0),
        Dist::NormalBand {
            mean: 1.0,
            lo: 0.0,
            hi: 2.0,
            level: 1.0,
        },
        Dist::NormalBand {
            mean: 1.0,
            lo: 0.0,
            hi: 2.0,
            level: 0.0,
        },
    ];
    for dist in bad {
        let mut row = monitor_row();
        row.dist = dist.clone();
        assert_eq!(skip_of(row), SkipReason::BadDist, "{dist:?}");
    }
}

#[test]
fn row_issued_at_overrides_the_command() {
    let mut row = monitor_row();
    row.issued_at_us = Some(ISSUED - 7);
    let out = route(&command("anomaly_monitor", vec![monitor_row(), row]));
    assert_eq!(out.rows.issued_at, vec![ISSUED, ISSUED - 7]);
}

#[test]
fn skip_reason_names_are_snake_case() {
    assert_eq!(SkipReason::GrainMismatch.as_str(), "grain_mismatch");
    assert_eq!(SkipReason::NoEntity.as_str(), "no_entity");
    assert_eq!(SkipReason::FilteredSeries.as_str(), "filtered_series");
    assert_eq!(SkipReason::NoProducer.as_str(), "no_producer");
}

#[test]
fn rows_with_other_levels_are_skipped_not_mixed() {
    let q = |levels: Vec<f64>| Dist::Quantiles {
        q: levels.iter().map(|_| 1.0).collect(),
        levels,
    };
    let mut a = monitor_row();
    a.dist = q(vec![0.1, 0.9]);
    let mut b = monitor_row();
    b.dist = q(vec![0.5]);
    let out = route(&command("anomaly_monitor", vec![a, b]));
    out.rows.check_shape().unwrap();
    assert_eq!(out.rows.len(), 1);
    assert_eq!(out.skipped, vec![(1, SkipReason::BadDist)]);
}
