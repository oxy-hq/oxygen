use serde_json::json;

use super::*;

fn w(start: &str, end: &str) -> DecisionWindow {
    DecisionWindow {
        start: start.into(),
        end: end.into(),
    }
}

/// Back-to-back windows of `every`, the last cut at `end`.
#[test]
fn decision_backtest_series_splits_the_span_into_windows() {
    let got = windows(&w("2026-09-01", "2026-09-17"), "7d").unwrap();
    assert_eq!(
        got,
        vec![
            w("2026-09-01T00:00:00", "2026-09-08T00:00:00"),
            w("2026-09-08T00:00:00", "2026-09-15T00:00:00"),
            w("2026-09-15T00:00:00", "2026-09-17T00:00:00"),
        ]
    );
    let hours = windows(&w("2026-09-01", "2026-09-02"), "12h").unwrap();
    assert_eq!(hours.len(), 2);
    assert_eq!(
        windows(&w("2026-09-01", "2026-09-29"), "2w").unwrap().len(),
        2
    );
}

#[test]
fn decision_backtest_series_refuses_a_bad_split() {
    let span = w("2026-01-01", "2026-12-31");
    for (every, says) in [
        ("7", "`every`"),
        ("0d", "`every`"),
        ("3m", "`every`"),
        ("1d", "windows"),
    ] {
        let e = windows(&span, every).unwrap_err();
        assert!(e.contains(says), "{every}: {e}");
    }
    assert!(windows(&w("2026-09-08", "2026-09-01"), "1d").is_err());
}

/// Review F16: an `every` past what a duration holds is refused, and one that fits a
/// duration but not a date is one window cut at the span's end: neither panics.
#[test]
fn decision_backtest_series_refuses_an_every_too_large_without_panicking() {
    let span = w("2026-01-01", "2026-03-01");
    for every in [
        "30000000000w",
        "9223372036854775807h",
        "9223372036854775807d",
    ] {
        let e = windows(&span, every).unwrap_err();
        assert!(e.contains("`every`"), "{every}: {e}");
    }
    for every in ["100000000w", "1000000000d"] {
        let cut = windows(&span, every).expect(every);
        assert_eq!(
            cut,
            vec![w("2026-01-01T00:00:00", "2026-03-01T00:00:00")],
            "{every}"
        );
    }
}

fn report(window: &str, total: Value, per_entity: Value, counterfactual: Value) -> Value {
    json!({
        "window": { "start": window, "end": window },
        "total": total,
        "per_entity": per_entity,
        "counterfactual": counterfactual,
    })
}

fn view(status: &str, backtest: Option<Value>) -> RunView {
    let mut v = super::super::tests::poll_view();
    v.run.status = status.into();
    v.backtest = backtest;
    v
}

/// The pool sums each output's simulated and actual over the windows that reported, and
/// each candidate's paired difference; the mean absolute window error says how far a
/// typical window is off, which a pooled total can hide when windows cancel.
#[test]
fn decision_backtest_series_pools_the_windows() {
    let a = view(
        "done",
        Some(report(
            "a",
            json!([{ "output": "sold", "simulated": 110.0, "actual": 100.0, "error_pct": 0.1 }]),
            json!([
                { "entity": "s1", "output": "sold", "simulated": 60.0, "actual": 50.0 },
                { "entity": "s2", "output": "sold", "simulated": 50.0, "actual": 50.0 },
            ]),
            json!([{ "candidate": 1, "scored": true,
                     "total": [{ "output": "sold", "diff": 4.0 }] }]),
        )),
    );
    let b = view(
        "done",
        Some(report(
            "b",
            json!([{ "output": "sold", "simulated": 90.0, "actual": 100.0, "error_pct": -0.1 }]),
            json!([{ "entity": "s1", "output": "sold", "simulated": 40.0, "actual": 50.0 }]),
            json!([{ "candidate": 1, "scored": false, "total": null }]),
        )),
    );
    let running = view("running", None);
    let got = pool(&[&a, &b, &running]);
    assert_eq!(got["windows_reported"], json!(2));
    assert_eq!(
        got["total"],
        json!([{ "output": "sold", "simulated": 200.0, "actual": 200.0, "error_pct": 0.0,
                 "mean_abs_window_error_pct": 0.1 }])
    );
    assert_eq!(
        got["per_entity"],
        json!([
            { "entity": "s1", "output": "sold", "simulated": 100.0, "actual": 100.0, "error_pct": 0.0 },
            { "entity": "s2", "output": "sold", "simulated": 50.0, "actual": 50.0, "error_pct": 0.0 },
        ])
    );
    assert_eq!(
        got["counterfactual"],
        json!([{ "candidate": 1, "output": "sold", "diff": 4.0, "windows": 1 }])
    );
}
