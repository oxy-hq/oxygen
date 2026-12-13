use chrono::TimeZone;

use super::*;

const SONNET: &str = "claude-sonnet-4-6";

fn at(day: u32, hour: u32) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, day, hour, 0, 0).unwrap()
}

/// `load` is `(calls, tokens)`: the tokens count as both input and output.
fn row(function: &str, env: &str, model: &str, day: u32, load: (i64, i64)) -> UsageRow {
    let (calls, tokens) = load;
    UsageRow {
        function_name: function.into(),
        environment: env.into(),
        model: model.into(),
        day: NaiveDate::from_ymd_opt(2026, 12, day).unwrap(),
        calls,
        failed_calls: 0,
        input_tokens: tokens,
        output_tokens: tokens,
        cache_read_tokens: 0,
        cache_write_tokens: 0,
        last_called_at: at(day, 9),
    }
}

#[test]
fn no_rows_are_zero_totals_and_empty_lists() {
    let out = roll_up(vec![], true, 7);
    assert_eq!((out.days, out.paused), (7, true));
    assert_eq!(out.total.calls, 0);
    assert_eq!(out.total.cost_usd, Some(0.0));
    assert!(out.by_function.is_empty() && out.by_model.is_empty() && out.by_day.is_empty());
}

#[test]
fn totals_add_every_row() {
    let mut failed = row("a", "production", SONNET, 10, (2, 0));
    failed.failed_calls = 2;
    let out = roll_up(
        vec![row("a", "production", SONNET, 11, (3, 1_000_000)), failed],
        false,
        30,
    );
    assert_eq!(out.total.calls, 5);
    assert_eq!(out.total.failed_calls, 2);
    assert_eq!(out.total.input_tokens, 1_000_000);
    assert_eq!(out.total.output_tokens, 1_000_000);
    let cost = out.total.cost_usd.expect("priced");
    assert!((cost - 18.0).abs() < 1e-9, "{cost}");
}

#[test]
fn a_function_in_two_environments_is_two_rows_and_the_most_called_comes_first() {
    let out = roll_up(
        vec![
            row("read-bill", "staging", SONNET, 11, (1, 10)),
            row("read-bill", "production", SONNET, 10, (4, 10)),
            row("read-bill", "production", SONNET, 11, (2, 10)),
            row("summarise", "production", SONNET, 11, (9, 10)),
        ],
        false,
        30,
    );
    let order: Vec<_> = out
        .by_function
        .iter()
        .map(|f| (f.function_name.as_str(), f.environment.as_str(), f.calls))
        .collect();
    assert_eq!(
        order,
        [
            ("summarise", "production", 9),
            ("read-bill", "production", 6),
            ("read-bill", "staging", 1)
        ]
    );
    // The latest call of the pair, as RFC 3339 UTC.
    assert_eq!(out.by_function[1].last_called_at, "2026-12-11T09:00:00Z");
}

#[test]
fn models_sort_by_calls_and_days_run_oldest_first_with_only_days_that_have_rows() {
    let out = roll_up(
        vec![
            row("a", "production", "m-small", 11, (2, 1)),
            row("a", "production", "m-big", 3, (5, 1)),
            row("b", "production", "m-big", 11, (1, 1)),
        ],
        false,
        30,
    );
    let models: Vec<_> = out.by_model.iter().map(|m| (&*m.model, m.calls)).collect();
    assert_eq!(models, [("m-big", 6), ("m-small", 2)]);
    let days: Vec<_> = out.by_day.iter().map(|d| (&*d.day, d.calls)).collect();
    assert_eq!(days, [("2026-12-03", 5), ("2026-12-11", 3)]);
}

#[test]
fn one_unpriced_model_makes_its_buckets_and_the_total_unknown_never_zero() {
    let out = roll_up(
        vec![
            row("a", "production", SONNET, 11, (1, 1_000_000)),
            row("a", "production", "no-such-model", 11, (1, 5)),
            row("b", "production", SONNET, 11, (1, 1_000_000)),
        ],
        false,
        30,
    );
    assert_eq!(out.total.cost_usd, None);
    let by = |f: &str| {
        out.by_function
            .iter()
            .find(|r| r.function_name == f)
            .unwrap()
    };
    assert_eq!(by("a").cost_usd, None);
    assert!(
        by("b").cost_usd.is_some(),
        "an unrelated bucket stays priced"
    );
    let model = |m: &str| out.by_model.iter().find(|r| r.model == m).unwrap();
    assert_eq!(model("no-such-model").cost_usd, None);
    assert!(model(SONNET).cost_usd.is_some());
    assert_eq!(out.by_day[0].cost_usd, None);
}

#[test]
fn a_failed_call_with_no_tokens_costs_nothing_under_any_name() {
    let mut failed = row("a", "production", "default", 11, (1, 0));
    failed.failed_calls = 1;
    let out = roll_up(vec![failed], false, 30);
    assert_eq!(out.total.cost_usd, Some(0.0));
}

#[test]
fn the_window_ends_today_and_covers_that_many_days() {
    let today = NaiveDate::from_ymd_opt(2026, 12, 11).unwrap();
    assert_eq!(first_day(today, 1), today);
    assert_eq!(
        first_day(today, 30),
        NaiveDate::from_ymd_opt(2026, 11, 12).unwrap()
    );
}

#[test]
fn the_response_has_exactly_the_contract_keys() {
    let out = roll_up(vec![row("f", "production", SONNET, 11, (1, 1))], false, 30);
    let json = serde_json::to_value(&out).unwrap();
    let keys =
        |v: &serde_json::Value| -> Vec<String> { v.as_object().unwrap().keys().cloned().collect() };
    let mut top = keys(&json);
    top.sort();
    assert_eq!(
        top,
        [
            "by_day",
            "by_function",
            "by_model",
            "days",
            "paused",
            "total"
        ]
    );
    let mut function = keys(&json["by_function"][0]);
    function.sort();
    assert_eq!(
        function,
        [
            "calls",
            "cost_usd",
            "environment",
            "failed_calls",
            "function_name",
            "input_tokens",
            "last_called_at",
            "output_tokens"
        ]
    );
}
