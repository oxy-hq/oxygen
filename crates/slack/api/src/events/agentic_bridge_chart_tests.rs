use super::*;
use serde_json::json;

fn cfg(chart_type: &str) -> ChartConfig {
    ChartConfig {
        chart_type: chart_type.to_string(),
        x: None,
        y: None,
        series: None,
        name: None,
        value: None,
        title: None,
        x_axis_label: None,
        y_axis_label: None,
    }
}

#[test]
fn bar_chart_basic_translation() {
    let mut config = cfg("bar_chart");
    config.x = Some("month".into());
    config.y = Some("revenue".into());
    config.title = Some("Q1".into());

    let columns = vec!["month".to_string(), "revenue".to_string()];
    let rows = vec![
        vec![json!("Jan"), json!(100)],
        vec![json!("Feb"), json!(150)],
    ];

    let spec = chart_config_to_echarts(&config, &columns, &rows).unwrap();
    assert_eq!(spec["title"], json!("Q1"));
    assert_eq!(spec["xAxis"]["type"], json!("category"));
    assert_eq!(spec["xAxis"]["data"], json!(["Jan", "Feb"]));
    assert_eq!(spec["yAxis"]["type"], json!("value"));
    let series = spec["series"].as_array().unwrap();
    assert_eq!(series.len(), 1);
    assert_eq!(series[0]["type"], json!("bar"));
    assert_eq!(series[0]["data"], json!([100, 150]));
}

#[test]
fn line_chart_uses_line_series_type() {
    let mut config = cfg("line_chart");
    config.x = Some("day".into());
    config.y = Some("count".into());

    let columns = vec!["day".to_string(), "count".to_string()];
    let rows = vec![vec![json!(1), json!(5)]];

    let spec = chart_config_to_echarts(&config, &columns, &rows).unwrap();
    // x values get stringified even when the source column is numeric —
    // echarts category axis expects strings, not numbers.
    assert_eq!(spec["xAxis"]["data"], json!(["1"]));
    assert_eq!(spec["series"][0]["type"], json!("line"));
}

#[test]
fn series_column_splits_into_multiple_series_preserving_order() {
    let mut config = cfg("bar_chart");
    config.x = Some("month".into());
    config.y = Some("revenue".into());
    config.series = Some("region".into());

    let columns = vec![
        "month".to_string(),
        "region".to_string(),
        "revenue".to_string(),
    ];
    let rows = vec![
        vec![json!("Jan"), json!("US"), json!(100)],
        vec![json!("Jan"), json!("EU"), json!(80)],
        vec![json!("Feb"), json!("US"), json!(110)],
        vec![json!("Feb"), json!("EU"), json!(85)],
    ];

    let spec = chart_config_to_echarts(&config, &columns, &rows).unwrap();
    let series = spec["series"].as_array().unwrap();
    assert_eq!(series.len(), 2);
    // First-seen label leads (US in this fixture).
    assert_eq!(series[0]["name"], json!("US"));
    assert_eq!(series[0]["data"], json!([100, 110]));
    assert_eq!(series[1]["name"], json!("EU"));
    assert_eq!(series[1]["data"], json!([80, 85]));
}

#[test]
fn pie_chart_maps_name_value_columns() {
    let mut config = cfg("pie_chart");
    config.name = Some("category".into());
    config.value = Some("count".into());
    config.title = Some("Categories".into());

    let columns = vec!["category".to_string(), "count".to_string()];
    let rows = vec![vec![json!("A"), json!(7)], vec![json!("B"), json!(3)]];

    let spec = chart_config_to_echarts(&config, &columns, &rows).unwrap();
    assert_eq!(spec["title"], json!("Categories"));
    assert!(spec.get("xAxis").is_none(), "pie has no xAxis");
    assert_eq!(spec["series"][0]["type"], json!("pie"));
    let data = spec["series"][0]["data"].as_array().unwrap();
    assert_eq!(data.len(), 2);
    assert_eq!(data[0]["name"], json!("A"));
    assert_eq!(data[0]["value"], json!(7));
}

#[test]
fn missing_x_y_for_bar_chart_returns_none() {
    let mut config = cfg("bar_chart");
    config.x = Some("month".into());
    // y is missing
    let spec = chart_config_to_echarts(&config, &[], &[]);
    assert!(spec.is_none());
}

#[test]
fn missing_column_returns_none() {
    let mut config = cfg("bar_chart");
    config.x = Some("missing".into());
    config.y = Some("revenue".into());
    let columns = vec!["month".to_string(), "revenue".to_string()];
    let spec = chart_config_to_echarts(&config, &columns, &[]);
    assert!(spec.is_none());
}

#[test]
fn unsupported_chart_type_returns_none() {
    let config = cfg("table");
    let spec = chart_config_to_echarts(&config, &[], &[]);
    assert!(spec.is_none());
}

#[test]
fn empty_rows_produces_empty_series_data() {
    let mut config = cfg("bar_chart");
    config.x = Some("month".into());
    config.y = Some("revenue".into());
    let columns = vec!["month".to_string(), "revenue".to_string()];
    let spec = chart_config_to_echarts(&config, &columns, &[]).unwrap();
    assert_eq!(spec["xAxis"]["data"], json!([]));
    assert_eq!(spec["series"][0]["data"], json!([]));
}

#[test]
fn x_axis_label_overrides_x_column_name() {
    let mut config = cfg("bar_chart");
    config.x = Some("month".into());
    config.y = Some("revenue".into());
    config.x_axis_label = Some("Time".into());
    config.y_axis_label = Some("Revenue ($)".into());
    let columns = vec!["month".to_string(), "revenue".to_string()];
    let spec = chart_config_to_echarts(&config, &columns, &[]).unwrap();
    assert_eq!(spec["xAxis"]["name"], json!("Time"));
    assert_eq!(spec["yAxis"]["name"], json!("Revenue ($)"));
}

#[test]
fn filename_is_stable_across_calls() {
    let spec = json!({"a": 1, "b": [1, 2]});
    let a = chart_filename_from_spec(&spec);
    let b = chart_filename_from_spec(&spec);
    assert_eq!(a, b);
    assert!(a.starts_with("agentic_"));
    assert!(a.ends_with(".json"));
}

#[test]
fn filename_differs_for_different_specs() {
    let a = chart_filename_from_spec(&json!({"a": 1}));
    let b = chart_filename_from_spec(&json!({"a": 2}));
    assert_ne!(a, b);
}
