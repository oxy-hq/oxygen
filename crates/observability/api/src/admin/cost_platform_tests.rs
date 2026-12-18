//! The sandbox's and custom apps' spend in the Cost panel's folds: priced by
//! the shared table, calls kept apart from runs.

use super::*;

fn row(day: &str, model: Option<&str>, input: i64, output: i64, runs: i64) -> DayModelRow {
    DayModelRow {
        day: day.into(),
        model: model.map(Into::into),
        input_tokens: input,
        output_tokens: output,
        cache_creation: 0,
        cache_read: 0,
        run_count: runs,
        platform_calls: 0,
    }
}

fn bucket(key: &str, label: &str, model: Option<&str>, input: i64, runs: i64) -> BucketModelRow {
    BucketModelRow {
        bucket: key.into(),
        label: label.into(),
        model: model.map(Into::into),
        input_tokens: input,
        output_tokens: 0,
        cache_creation: 0,
        cache_read: 0,
        run_count: runs,
        platform_calls: 0,
    }
}

fn platform_day(
    day: &str,
    model: Option<&str>,
    input: i64,
    output: i64,
    calls: i64,
) -> DayModelRow {
    DayModelRow {
        platform_calls: calls,
        run_count: 0,
        ..row(day, model, input, output, 0)
    }
}

/// A sandbox row's dollars land in the total and the day, priced by the
/// shared table, and its calls are `platform_calls`, never runs.
#[test]
fn platform_dollars_land_in_totals_daily_and_by_model() {
    let run = row("2026-11-01", Some("claude-sonnet-4-6"), 1_000_000, 0, 2);
    let sandbox = platform_day(
        "2026-11-01",
        Some("claude-sonnet-4-6"),
        1_000_000,
        1_000_000,
        5,
    );
    let (total, by_day) = fold_days(&sorted_by_day(vec![run, sandbox]));
    // sonnet: $3/M in, $15/M out. Run: $3. Sandbox: $3 + $15.
    assert!((total.cost_usd - 21.0).abs() < 1e-9, "{total:?}");
    assert!((total.platform_cost_usd - 18.0).abs() < 1e-9, "{total:?}");
    assert_eq!(total.run_count, 2, "calls are not runs");
    assert_eq!(total.platform_calls, 5);
    assert_eq!(by_day.len(), 1);
    assert!((by_day[0].cost_usd - 21.0).abs() < 1e-9);
    assert_eq!((by_day[0].run_count, by_day[0].platform_calls), (2, 5));

    let model_rows = [
        bucket(
            "claude-sonnet-4-6",
            "claude-sonnet-4-6",
            Some("claude-sonnet-4-6"),
            1_000_000,
            2,
        ),
        BucketModelRow {
            platform_calls: 5,
            run_count: 0,
            output_tokens: 1_000_000,
            ..bucket(
                "claude-sonnet-4-6",
                "claude-sonnet-4-6",
                Some("claude-sonnet-4-6"),
                1_000_000,
                0,
            )
        },
    ];
    let by_model = fold_buckets(&model_rows, total.cost_usd);
    assert_eq!(by_model.len(), 1, "one model, one bucket");
    assert!((by_model[0].cost_usd - 21.0).abs() < 1e-9);
    assert_eq!((by_model[0].run_count, by_model[0].platform_calls), (2, 5));
}

/// A platform row alone still makes a day and a surface bucket under its
/// own name; the days of both sources interleave in day order.
#[test]
fn platform_rows_alone_make_buckets_and_days_stay_ordered() {
    let rows = vec![
        platform_day("2026-11-02", Some("claude-sonnet-4-6"), 10, 10, 1),
        row("2026-11-01", Some("claude-sonnet-4-6"), 10, 10, 1),
        platform_day("2026-11-01", Some("claude-sonnet-4-6"), 10, 10, 1),
    ];
    let (_, by_day) = fold_days(&sorted_by_day(rows));
    let days: Vec<&str> = by_day.iter().map(|d| d.day.as_str()).collect();
    assert_eq!(days, ["2026-11-01", "2026-11-02"]);
    let surface = fold_buckets(
        &[BucketModelRow {
            platform_calls: 3,
            run_count: 0,
            ..bucket(
                "isolation_agent",
                "isolation_agent",
                Some("claude-sonnet-4-6"),
                10,
                0,
            )
        }],
        0.0,
    );
    assert_eq!(surface[0].key, "isolation_agent");
    assert_eq!((surface[0].run_count, surface[0].platform_calls), (0, 3));
}

/// An unknown model on a platform row keeps its tokens and calls, adds no
/// dollars, and is counted as unpriced calls, not unpriced runs. Negative
/// token counts never lower the dollars.
#[test]
fn an_unpriced_platform_row_is_counted_not_priced() {
    let (total, _) = fold_days(&[
        platform_day("2026-11-01", Some("not-a-real-model"), 500, 500, 4),
        platform_day("2026-11-01", None, 7, 7, 1),
        platform_day("2026-11-01", Some("claude-sonnet-4-6"), -5, -5, 1),
    ]);
    assert_eq!(total.unpriced_platform_calls, 5);
    assert_eq!(total.unpriced_runs, 0);
    assert_eq!(total.platform_calls, 6);
    assert_eq!(
        total.input_tokens, 502,
        "tokens count (the negative row subtracts)"
    );
    assert!(total.cost_usd >= 0.0, "{total:?}");
}

/// `$/run` and the unattended share are about runs, so the sandbox's
/// dollars come out of both: $100 of runs and $100 of sandbox is still
/// $1/run over 100 runs and a 50% share when $50 was scheduled.
#[test]
fn run_ratios_exclude_platform_dollars() {
    let total = CostTotals {
        cost_usd: 200.0,
        platform_cost_usd: 100.0,
        run_count: 100,
        platform_calls: 900,
        ..Default::default()
    };
    let attendance = vec![CostBucket {
        key: "scheduled".into(),
        label: "scheduled".into(),
        cost_usd: 50.0,
        input_tokens: 0,
        output_tokens: 0,
        run_count: 10,
        platform_calls: 0,
        share: None,
    }];
    let d = derive_from(&total, 30, &attendance);
    assert_eq!(d.cost_per_run_usd, Some(1.0));
    assert_eq!(d.unattended_share, Some(0.5));
}

/// The fleet list prices a platform row into the org's dollars, keeps its
/// calls out of the run count, and leaves `$/run` to the runs' dollars.
#[test]
fn the_fleet_list_prices_platform_rows_and_keeps_them_out_of_run_ratios() {
    use super::super::cost_rollup::FleetOrgRow;
    let org = Uuid::from_u128(9);
    let fleet_row = |runs: i64, calls: i64, input: i64| FleetOrgRow {
        org_id: org,
        model: Some("claude-sonnet-4-6".into()),
        input_tokens: input,
        output_tokens: 0,
        cache_read: 0,
        cache_creation: 0,
        run_count: runs,
        unattended_runs: 0,
        platform_calls: calls,
    };
    let by_org = super::super::cost_to_serve::accumulate_cost(&[
        fleet_row(2, 0, 1_000_000),
        fleet_row(0, 7, 2_000_000),
    ]);
    let acc = &by_org[&org];
    // sonnet: $3/M in. Runs $3, sandbox $6.
    assert!((acc.cost_usd - 9.0).abs() < 1e-9);
    assert!((acc.platform_cost_usd - 6.0).abs() < 1e-9);
    assert_eq!((acc.run_count, acc.platform_calls), (2, 7));
}
