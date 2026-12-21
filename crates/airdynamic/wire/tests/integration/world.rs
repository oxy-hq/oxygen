use oxy_airdynamic_wire::WireError;
use oxy_airdynamic_wire::world::{
    ObserveMode, ProducerSource, ReferenceKind, Step, TargetKind, parse_world, schema_hash,
};
use std::time::Duration;

const FBA: &str = include_str!("fixtures/fba_inventory.dynamic.yml");
const STORE: &str = include_str!("fixtures/store_sales.dynamic.yml");

fn refused_path(yaml: &str) -> String {
    match parse_world(yaml) {
        Err(WireError::Definition { path, .. }) => path,
        Ok(_) => panic!("expected a refusal"),
    }
}

fn hex(b: [u8; 16]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

#[test]
fn fba_inventory_parses() {
    let w = parse_world(FBA).unwrap();
    assert_eq!(w.name, "fba_inventory");
    assert_eq!(w.stages[0].grain.step, Step::Day);
    assert_eq!(w.stages[0].season, Some(7));
    assert_eq!(w.targets[0].support, [0.0, f64::INFINITY]);
    assert_eq!(w.targets[0].kind, TargetKind::Quantity);
    assert_eq!(w.producers[0].source, ProducerSource::Push);
    assert_eq!(w.scoring.observation_lag, Duration::from_secs(2 * 86400));
    assert_eq!(w.scoring.coverage_floor, 0.8);
    assert_eq!(w.events[0].lead_time, Duration::from_secs(14 * 86400));
    assert_eq!(
        w.detectors.support.as_ref().unwrap().window,
        Duration::from_secs(365 * 86400)
    );
    assert!(w.sim.is_some());
}

#[test]
fn store_sales_parses() {
    let w = parse_world(STORE).unwrap();
    assert_eq!(w.stages[0].group.as_deref(), Some("stores.region"));
    assert_eq!(w.stages[0].auxiliary, ["labor.hours_traded"]);
    assert_eq!(w.producers.len(), 1);
}

#[test]
fn bad_fixtures_refuse_with_paths() {
    let cases = [
        (
            include_str!("fixtures/bad_unknown_stage.dynamic.yml"),
            "targets[0].stage",
        ),
        (
            include_str!("fixtures/bad_unknown_producer_target.dynamic.yml"),
            "producers[0].targets",
        ),
        (
            include_str!("fixtures/bad_unknown_event_target.dynamic.yml"),
            "events[0].target",
        ),
        (
            include_str!("fixtures/bad_given_not_occurrence.dynamic.yml"),
            "targets[0].given",
        ),
        (
            include_str!("fixtures/bad_settle_before_lag.dynamic.yml"),
            "scoring.settle_after",
        ),
        (
            include_str!("fixtures/bad_coverage_range.dynamic.yml"),
            "scoring.coverage",
        ),
        (
            include_str!("fixtures/bad_coverage_duplicate.dynamic.yml"),
            "scoring.coverage",
        ),
        (
            include_str!("fixtures/bad_horizons_empty.dynamic.yml"),
            "scoring.horizons",
        ),
        (
            include_str!("fixtures/bad_horizons_nonpositive.dynamic.yml"),
            "scoring.horizons",
        ),
        (
            include_str!("fixtures/bad_support_inverted.dynamic.yml"),
            "targets[0].support",
        ),
        (
            include_str!("fixtures/bad_foresight_range.dynamic.yml"),
            "events[0].foresight_threshold",
        ),
        (
            include_str!("fixtures/bad_warehouse_producer_missing_rows.dynamic.yml"),
            "producers[0].rows",
        ),
    ];
    for (yaml, path) in cases {
        assert_eq!(refused_path(yaml), path);
    }
}

#[test]
fn unknown_field_and_syntax_refuse() {
    let p = refused_path(include_str!("fixtures/bad_unknown_field.dynamic.yml"));
    assert_eq!(p, "<root>");
    assert_eq!(refused_path("name: [unclosed"), "<root>");
}

#[test]
fn push_producer_refuses_warehouse_fields_and_nan_support() {
    let y = STORE.replace(
        "targets: [net_sales]",
        "targets: [net_sales]\n    rows: [a.b]",
    );
    assert_eq!(refused_path(&y), "producers[0].rows");
    let y = STORE.replace("support: [0, .inf]", "support: [.nan, 1]");
    assert_eq!(refused_path(&y), "targets[0].support");
}

#[test]
fn schema_hash_ignores_params_and_schedule() {
    let base = schema_hash(&parse_world(FBA).unwrap());
    let edited = FBA
        .replace("lead_time_days: 14", "lead_time_days: 21")
        .replace("30 6 * * *", "0 1 * * *");
    assert_eq!(schema_hash(&parse_world(&edited).unwrap()), base);
    let edited = FBA.replace("actual: orders.units_sold,", "actual: orders.other,");
    assert_ne!(schema_hash(&parse_world(&edited).unwrap()), base);
}

#[test]
fn schema_hash_golden() {
    // Printed by golden/schema_hash.py (python3 -I), never from this crate.
    assert_eq!(
        hex(schema_hash(&parse_world(FBA).unwrap())),
        "57cd973a87abfc71131e5a1521b58f6e"
    );
}

#[test]
fn schema_hash_golden_occurrence_given_first_seen_no_timezone() {
    let w = parse_world(include_str!("fixtures/stockouts.dynamic.yml")).unwrap();
    assert_eq!(w.stages[0].grain.timezone, None);
    assert_eq!(w.targets[0].kind, TargetKind::Occurrence);
    assert_eq!(w.targets[1].given.as_deref(), Some("stockout"));
    assert!(w.targets[1].first_seen);
    // Line 2 of golden/schema_hash.py (python3 -I), never from this crate.
    assert_eq!(hex(schema_hash(&w)), "aace6a0441bf61dd013e3d3529bd6ad8");
}

/// The names `schema_hash` hashes are the names serde reads.
#[test]
fn step_and_target_kind_names_round_trip_through_serde() {
    for s in [Step::Hour, Step::Day, Step::Week] {
        assert_eq!(serde_yaml::from_str::<Step>(s.name()).unwrap(), s);
    }
    for k in [TargetKind::Quantity, TargetKind::Occurrence] {
        assert_eq!(serde_yaml::from_str::<TargetKind>(k.name()).unwrap(), k);
    }
}

#[test]
fn duplicate_names_are_refused() {
    let dup_target = STORE.replace(
        "  - { name: net_sales, stage: daily, actual: sales.net_sales, support: [0, .inf] }",
        concat!(
            "  - { name: net_sales, stage: daily, actual: sales.net_sales, support: [0, .inf] }\n",
            "  - { name: net_sales, stage: daily, actual: sales.other, support: [0, .inf] }",
        ),
    );
    assert_eq!(refused_path(&dup_target), "targets[1].name");
    let dup_producer = STORE.replace(
        "    targets: [net_sales]",
        "    targets: [net_sales]\n  - name: sales_model\n    source: push\n    targets: [net_sales]",
    );
    assert_eq!(refused_path(&dup_producer), "producers[1].name");
    let stage = "  - name: daily\n    grain: { entity: a.b, time: a.t, step: day }\n";
    let dup_stage = STORE.replace("targets:\n", &format!("{stage}\ntargets:\n"));
    let dup_stage = dup_stage.replacen("stages:\n", &format!("stages:\n{stage}"), 1);
    assert_eq!(refused_path(&dup_stage), "stages[1].name");
    let ev =
        "  - { name: stockout, target: demand_cum_14d, lead_time: 14d, foresight_threshold: 0.5 }";
    let dup_event = FBA.replace(ev, &format!("{ev}\n{ev}"));
    assert_eq!(refused_path(&dup_event), "events[1].name");
}

#[test]
fn detector_bounds_are_checked_at_parse_time() {
    let cusum =
        "cusum:   { shift_sd: 1.0, arl0_steps: 730, close_after: 14, horizons: [1, 7, 14] }";
    let w = parse_world(FBA).unwrap();
    let c = w.detectors.cusum.as_ref().unwrap();
    assert_eq!(c.horizons, [1u32, 7, 14]);
    assert_eq!(w.detectors.support.as_ref().unwrap().bins, 20u16);
    assert_eq!(w.detectors.support.as_ref().unwrap().min_count, 20u64);
    let cases = [
        (
            cusum,
            "shift_sd: 1.0",
            "shift_sd: 0.0",
            "detectors.cusum.shift_sd",
        ),
        (
            cusum,
            "shift_sd: 1.0",
            "shift_sd: .nan",
            "detectors.cusum.shift_sd",
        ),
        (
            cusum,
            "shift_sd: 1.0",
            "shift_sd: .inf",
            "detectors.cusum.shift_sd",
        ),
        (
            cusum,
            "arl0_steps: 730",
            "arl0_steps: 1",
            "detectors.cusum.arl0_steps",
        ),
        (
            cusum,
            "arl0_steps: 730",
            "arl0_steps: 100001",
            "detectors.cusum.arl0_steps",
        ),
        (
            cusum,
            "close_after: 14",
            "close_after: 0",
            "detectors.cusum.close_after",
        ),
        (
            cusum,
            "horizons: [1, 7, 14]",
            "horizons: []",
            "detectors.cusum.horizons",
        ),
        (
            cusum,
            "horizons: [1, 7, 14]",
            "horizons: [1, 0]",
            "detectors.cusum.horizons",
        ),
        (
            "lag1:    { fdr: 0.05 }",
            "fdr: 0.05",
            "fdr: 0.0",
            "detectors.lag1.fdr",
        ),
        (
            "lag1:    { fdr: 0.05 }",
            "fdr: 0.05",
            "fdr: 1.5",
            "detectors.lag1.fdr",
        ),
        (
            "support: { bins: 20,",
            "bins: 20",
            "bins: 0",
            "detectors.support.bins",
        ),
        (
            "tail: 0.005",
            "tail: 0.005",
            "tail: 0.5",
            "detectors.support.tail",
        ),
        (
            "tail: 0.005",
            "tail: 0.005",
            "tail: -0.1",
            "detectors.support.tail",
        ),
    ];
    for (line, from, to, path) in cases {
        let y = FBA.replace(line, &line.replace(from, to));
        assert_ne!(y, FBA, "{line}: {from}");
        assert_eq!(refused_path(&y), path, "{to}");
    }
    // The boundaries themselves parse.
    for (from, to) in [
        ("arl0_steps: 730", "arl0_steps: 2"),
        ("arl0_steps: 730", "arl0_steps: 100000"),
        ("fdr: 0.05", "fdr: 1.0"),
        ("tail: 0.005", "tail: 0.0"),
    ] {
        parse_world(&FBA.replace(from, to)).unwrap();
    }
    // Widths: a negative horizon or a bins count past u16 is a parse error.
    assert_eq!(
        refused_path(&FBA.replace("[1, 7, 14] }", "[1, -7] }")),
        "<root>"
    );
    assert_eq!(
        refused_path(&FBA.replace("bins: 20", "bins: 70000")),
        "<root>"
    );
}

#[test]
fn references_are_an_enum_and_seasonal_naive_needs_a_season() {
    let w = parse_world(FBA).unwrap();
    assert_eq!(
        w.scoring.references,
        [ReferenceKind::Zero, ReferenceKind::SeasonalNaive]
    );
    let season = "    season:   7 ";
    assert_eq!(
        refused_path(&FBA.replace(season, "    # no season ")),
        "stages[0].season"
    );
    assert_eq!(
        refused_path(&FBA.replace(season, "    season:   0 ")),
        "stages[0].season"
    );
    // Without seasonal_naive no season is needed.
    let zero_only = FBA
        .replace(season, "    # no season ")
        .replace("[zero, seasonal_naive]", "[zero]");
    parse_world(&zero_only).unwrap();
    assert_eq!(
        refused_path(&FBA.replace("[zero, seasonal_naive]", "[zero, naive]")),
        "<root>"
    );
}

#[test]
fn params_must_be_a_map() {
    let p = refused_path(include_str!("fixtures/bad_params_not_map.dynamic.yml"));
    assert_eq!(p, "<root>");
    for bad in ["params: [a]", "params: \"x\""] {
        assert_eq!(
            refused_path(&STORE.replace("params: { open_hour: 10 }", bad)),
            "<root>"
        );
    }
}

/// Every producer refusal, and which field wins when several are wrong.
#[test]
fn producer_refusal_table() {
    const PUSH: &str = "    source: push\n    targets: [net_sales]";
    let wh = |extra: &str| {
        format!(
            "    source: warehouse\n    target: net_sales\n    rows: [a.b]\n    \
             issued_at: a.issued\n    model_version: a.v{extra}"
        )
    };
    let cases: Vec<(String, &str)> = vec![
        // push
        ("    source: push".into(), "producers[0].targets"),
        (
            "    source: push\n    targets: [nope]".into(),
            "producers[0].targets",
        ),
        (
            "    source: push\n    targets: [nope]\n    rows: [a.b]".into(),
            "producers[0].targets",
        ),
        (
            format!("{PUSH}\n    target: net_sales"),
            "producers[0].target",
        ),
        (format!("{PUSH}\n    rows: [a.b]"), "producers[0].rows"),
        (
            format!("{PUSH}\n    issued_at: a.i"),
            "producers[0].issued_at",
        ),
        (
            format!("{PUSH}\n    model_version: a.v"),
            "producers[0].model_version",
        ),
        (
            format!("{PUSH}\n    available_lag: {{ a.b: 1d }}"),
            "producers[0].available_lag",
        ),
        (
            format!("{PUSH}\n    model_version: a.v\n    rows: [a.b]"),
            "producers[0].rows",
        ),
        // warehouse
        (wh("\n    targets: [net_sales]"), "producers[0].targets"),
        (
            "    source: warehouse\n    targets: [net_sales]".into(),
            "producers[0].targets",
        ),
        ("    source: warehouse".into(), "producers[0].target"),
        (
            "    source: warehouse\n    target: nope".into(),
            "producers[0].target",
        ),
        (
            "    source: warehouse\n    target: net_sales".into(),
            "producers[0].rows",
        ),
        (
            "    source: warehouse\n    target: net_sales\n    rows: [a.b]".into(),
            "producers[0].issued_at",
        ),
        (
            "    source: warehouse\n    target: net_sales\n    rows: [a.b]\n    issued_at: a.i"
                .into(),
            "producers[0].model_version",
        ),
    ];
    for (body, path) in &cases {
        let y = STORE.replace(PUSH, body);
        assert_eq!(refused_path(&y), *path, "producer body:\n{body}");
    }
    // The full shapes parse.
    parse_world(&STORE.replace(PUSH, &wh("\n    available_lag: { a.b: 1d }"))).unwrap();
    parse_world(STORE).unwrap();
}

/// A world with no producers parses: `producers` defaults to empty (the engine's
/// `empty_everything` run starts from such a world).
#[test]
fn world_without_producers_parses() {
    let yaml = r#"
name: bare
module: ./bare.world.ts
stages:
  - name: daily
    grain: { entity: stores.store, time: sales.day, step: day }
targets:
  - { name: units, stage: daily, actual: sales.units, support: [0, .inf] }
scoring:
  schedule: "0 5 * * *"
  observation_lag: 1d
  settle_after: 2d
  horizons: [1]
  coverage: [0.8]
"#;
    let w = parse_world(yaml).unwrap();
    assert!(w.producers.is_empty());
}

const EXACT: &str = r#"
name: exact_toy
observe: exact
stages:
  - name: daily
    grain: { entity: stores.store, time: sales.day, step: day }
targets:
  - { name: units, stage: daily, actual: sales.units, support: [0, .inf] }
producers:
  - { name: pusher, source: push, targets: [units] }
scoring:
  schedule: "0 5 * * *"
  observation_lag: 1d
  settle_after: 2d
  horizons: [1]
  coverage: [0.8]
"#;

#[test]
fn exact_world_parses_and_hashes() {
    let w = parse_world(EXACT).unwrap();
    assert_eq!(w.module, None);
    assert_eq!(w.observe, Some(ObserveMode::Exact));
    let m = parse_world(&EXACT.replace("observe: exact", "module: ./x.ts")).unwrap();
    assert_eq!(m.module.as_deref(), Some("./x.ts"));
    assert_eq!(schema_hash(&w), schema_hash(&m));
}

#[test]
fn world_without_module_or_observe_is_refused() {
    let neither = EXACT.replace("observe: exact\n", "");
    match parse_world(&neither) {
        Err(WireError::Definition { path, reason }) => {
            assert_eq!(path, "module");
            assert_eq!(reason, "world declares neither module nor observe: exact");
        }
        other => panic!("expected a refusal, got {other:?}"),
    }
    let both = EXACT.replace("observe: exact", "observe: exact\nmodule: ./x.ts");
    match parse_world(&both) {
        Err(WireError::Definition { path, reason }) => {
            assert_eq!(path, "observe");
            assert_eq!(reason, "world declares both module and observe: exact");
        }
        other => panic!("expected a refusal, got {other:?}"),
    }
}

#[test]
fn observe_value_other_than_exact_is_refused() {
    let y = EXACT.replace("observe: exact", "observe: censored");
    assert_eq!(refused_path(&y), "<root>");
}

#[test]
fn exact_world_refuses_module_features() {
    let stage = "grain: { entity: stores.store, time: sales.day, step: day }";
    let cases = [
        (
            EXACT.replace(stage, &format!("{stage}\n    derived: [x]")),
            "stages[0].derived",
        ),
        (
            EXACT.replace(stage, &format!("{stage}\n    auxiliary: [x]")),
            "stages[0].auxiliary",
        ),
        (
            EXACT.replace(
                "scoring:",
                "events:\n  - { name: e, target: units, lead_time: 1d, foresight_threshold: 0.5 }\nscoring:",
            ),
            "events[0]",
        ),
        (
            EXACT.replace(
                "{ name: pusher, source: push, targets: [units] }",
                "{ name: w, source: warehouse, target: units, rows: [a.b], issued_at: a.i, model_version: a.m }",
            ),
            "producers[0].source",
        ),
    ];
    for (y, path) in &cases {
        assert_eq!(refused_path(y), *path, "{y}");
    }
}

const PUSH_BODY: &str = "    source: push\n    targets: [net_sales]";

#[test]
fn producer_from_parses_and_defaults_empty() {
    let with = PUSH_BODY.to_string() + "\n    from: { net_sales: store_sales.net_sales }";
    let w = parse_world(&STORE.replace(PUSH_BODY, &with)).unwrap();
    assert_eq!(w.producers[0].from["net_sales"], "store_sales.net_sales");
    assert!(parse_world(STORE).unwrap().producers[0].from.is_empty());
}

#[test]
fn from_on_a_warehouse_producer_is_refused() {
    let body = "    source: warehouse\n    target: net_sales\n    rows: [a.b]\n    \
                issued_at: a.i\n    model_version: a.v\n    from: { net_sales: a.b }";
    assert_eq!(
        refused_path(&STORE.replace(PUSH_BODY, body)),
        "producers[0].from"
    );
}

#[test]
fn from_key_not_in_targets_is_refused() {
    let body = PUSH_BODY.to_string() + "\n    from: { other: x.y }";
    assert_eq!(
        refused_path(&STORE.replace(PUSH_BODY, &body)),
        "producers[0].from"
    );
}

#[test]
fn from_does_not_change_schema_hash() {
    let with = PUSH_BODY.to_string() + "\n    from: { net_sales: store_sales.net_sales }";
    let a = parse_world(STORE).unwrap();
    let b = parse_world(&STORE.replace(PUSH_BODY, &with)).unwrap();
    assert_eq!(schema_hash(&a), schema_hash(&b));
}
