//! `measure:` metrics: a semantic measure over the simulated rows, which the platform
//! resolves to an expression before a run.

use super::*;

const SUM: &str = r#"metrics: { revenue: { sum: "sold * price" } }"#;

fn with_metrics(metrics: &str) -> String {
    AD_EDGES.replace(SUM, metrics)
}

#[test]
fn a_measure_metric_parses_with_its_column_map() {
    let s = parse(&with_metrics(
        "metrics: { revenue: { measure: sales.revenue, columns: { amount: sold } } }",
    ))
    .unwrap();
    assert_eq!(
        s.metrics["revenue"],
        MetricSpec::Measure(MeasureMetric {
            measure: "sales.revenue".into(),
            columns: [("amount".to_string(), "sold".to_string())].into(),
        })
    );
}

#[test]
fn a_measure_metric_needs_a_view_qualified_name() {
    let p = problems(&with_metrics("metrics: { revenue: { measure: revenue } }"));
    assert!(
        p.iter()
            .any(|l| l.contains("metrics.revenue") && l.contains("view.measure")),
        "{p:?}"
    );
}

#[test]
fn a_metric_takes_exactly_one_of_sum_count_steps_or_measure() {
    let p = problems(&with_metrics(
        r#"metrics: { revenue: { sum: "sold", measure: sales.revenue } }"#,
    ));
    assert!(p.iter().any(|l| l.contains("exactly one")), "{p:?}");
}

#[test]
fn columns_without_a_measure_are_refused() {
    let p = problems(&with_metrics(
        r#"metrics: { revenue: { sum: "sold", columns: { amount: sold } } }"#,
    ));
    assert!(p.iter().any(|l| l.contains("columns")), "{p:?}");
}
