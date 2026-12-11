//! A react run's chart (`AnalyticsEvent::ResultChart`, the `chart` tool's
//! row) as the simplified echarts spec `chart_render::build_render_html`
//! draws, so a Slack answer on react uploads its chart as an FSM answer
//! uploads its `ChartRendered` one.
//!
//! The row carries its own points, `[x, series?, y…]` per result row as the
//! query returned them. The chart tool refused a repeated x (per series) for
//! every kind but scatter, so nothing here sums, groups or sorts: each point
//! is placed where its x falls.

use agentic_core::analytics_events::ChartKind;
use serde_json::{Value, json};

/// The fields of `AnalyticsEvent::ResultChart` a picture needs.
pub(crate) struct ResultChart {
    pub kind: ChartKind,
    pub title: Option<String>,
    pub x: String,
    pub series: Option<String>,
    pub y: Vec<String>,
    pub rows: Vec<Vec<Value>>,
}

/// One drawn series: the series column's value (when there is one) and which
/// y column.
type Group = (Option<String>, usize);

impl ResultChart {
    /// The spec, or `None` when there is no y column to draw (the chart tool
    /// refuses that, so it is payload drift; the caller posts a breadcrumb).
    pub(crate) fn to_echarts(&self) -> Option<Value> {
        if self.y.is_empty() {
            return None;
        }
        Some(match self.kind {
            ChartKind::Pie => self.pie(),
            ChartKind::Scatter => self.scatter(),
            ChartKind::Line | ChartKind::Bar => self.categorical(),
        })
    }

    /// Bars or lines over the x values in first-seen order. Each (series
    /// value, y column) is one series; an x it has no row for is a gap.
    fn categorical(&self) -> Value {
        let mut categories: Vec<String> = Vec::new();
        for row in &self.rows {
            let x = text(row.first());
            if !categories.contains(&x) {
                categories.push(x);
            }
        }
        let series: Vec<Value> = self
            .groups()
            .iter()
            .map(|group| {
                json!({
                    "name": self.series_name(group),
                    "type": self.kind.as_str(),
                    "data": self.aligned(group, &categories),
                })
            })
            .collect();
        json!({
            "title": self.title,
            "xAxis": {"type": "category", "name": self.x, "data": categories},
            "yAxis": {"type": "value", "name": self.y.join(", ")},
            "series": series,
        })
    }

    /// `group`'s y values, one per category (`null` where it has none).
    fn aligned(&self, group: &Group, categories: &[String]) -> Vec<Value> {
        let mut data = vec![Value::Null; categories.len()];
        for row in self.rows_of(group) {
            let x = text(row.first());
            if let Some(at) = categories.iter().position(|c| *c == x) {
                data[at] = cell(row, self.y_at() + group.1);
            }
        }
        data
    }

    /// `[x, y]` points on two value axes; a repeated x is allowed here.
    fn scatter(&self) -> Value {
        let series: Vec<Value> = self
            .groups()
            .iter()
            .map(|group| {
                let data: Vec<Value> = self
                    .rows_of(group)
                    .map(|row| json!([cell(row, 0), cell(row, self.y_at() + group.1)]))
                    .collect();
                json!({"name": self.series_name(group), "type": "scatter", "data": data})
            })
            .collect();
        json!({
            "title": self.title,
            "xAxis": {"type": "value", "name": self.x},
            "yAxis": {"type": "value", "name": self.y.join(", ")},
            "series": series,
        })
    }

    /// One slice per row: x names it, the first y sizes it.
    fn pie(&self) -> Value {
        let at = self.y_at();
        let data: Vec<Value> = self
            .rows
            .iter()
            .map(|row| json!({"name": text(row.first()), "value": cell(row, at)}))
            .collect();
        json!({
            "title": self.title,
            "series": [{"name": self.y[0], "type": "pie", "data": data}],
        })
    }

    /// Where a row's first y value sits: after x and the series value.
    fn y_at(&self) -> usize {
        1 + usize::from(self.series.is_some())
    }

    /// A row's series value, when the chart has a series column.
    fn label(&self, row: &[Value]) -> Option<String> {
        self.series.as_ref().map(|_| text(row.get(1)))
    }

    fn rows_of<'a>(&'a self, group: &'a Group) -> impl Iterator<Item = &'a Vec<Value>> + 'a {
        self.rows
            .iter()
            .filter(move |row| self.label(row) == group.0)
    }

    /// Every (series value, y column), in the order the rows first show them.
    fn groups(&self) -> Vec<Group> {
        let mut groups: Vec<Group> = Vec::new();
        for row in &self.rows {
            let label = self.label(row);
            for y in 0..self.y.len() {
                let group = (label.clone(), y);
                if !groups.contains(&group) {
                    groups.push(group);
                }
            }
        }
        groups
    }

    fn series_name(&self, (label, y): &Group) -> String {
        match (label, self.y.len()) {
            (Some(label), 1) => label.clone(),
            (Some(label), _) => format!("{label} · {}", self.y[*y]),
            (None, _) => self.y[*y].clone(),
        }
    }
}

fn cell(row: &[Value], i: usize) -> Value {
    row.get(i).cloned().unwrap_or(Value::Null)
}

/// A category label: strings as they are, `null` empty, anything else as JSON.
fn text(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.clone(),
        None | Some(Value::Null) => String::new(),
        Some(other) => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chart(kind: ChartKind, series: Option<&str>, y: &[&str], rows: Value) -> ResultChart {
        ResultChart {
            kind,
            title: Some("Revenue".into()),
            x: "month".into(),
            series: series.map(str::to_string),
            y: y.iter().map(|s| s.to_string()).collect(),
            rows: serde_json::from_value(rows).unwrap(),
        }
    }

    #[test]
    fn a_bar_chart_keeps_its_points_in_order() {
        let c = chart(
            ChartKind::Bar,
            None,
            &["revenue"],
            json!([["Jan", 100], ["Feb", -20.5]]),
        );
        let spec = c.to_echarts().unwrap();
        assert_eq!(spec["title"], json!("Revenue"));
        assert_eq!(spec["xAxis"]["type"], json!("category"));
        assert_eq!(spec["xAxis"]["data"], json!(["Jan", "Feb"]));
        assert_eq!(spec["yAxis"]["name"], json!("revenue"));
        assert_eq!(spec["series"][0]["type"], json!("bar"));
        assert_eq!(spec["series"][0]["name"], json!("revenue"));
        assert_eq!(
            spec["series"][0]["data"],
            json!([100, -20.5]),
            "negative and decimal values pass through"
        );
    }

    /// A series column splits the rows; each series is aligned to the x
    /// values, with a gap where it has no row.
    #[test]
    fn a_series_column_splits_lines_aligned_to_x() {
        let rows = json!([["Jan", "US", 100], ["Jan", "EU", 80], ["Feb", "US", 110]]);
        let c = chart(ChartKind::Line, Some("region"), &["revenue"], rows);
        let spec = c.to_echarts().unwrap();
        assert_eq!(spec["xAxis"]["data"], json!(["Jan", "Feb"]));
        let series = spec["series"].as_array().unwrap();
        assert_eq!(series.len(), 2);
        assert_eq!(series[0]["name"], json!("US"));
        assert_eq!(series[0]["type"], json!("line"));
        assert_eq!(series[0]["data"], json!([100, 110]));
        assert_eq!(series[1]["name"], json!("EU"));
        assert_eq!(series[1]["data"], json!([80, null]));
    }

    #[test]
    fn several_y_columns_are_several_series() {
        let rows = json!([["Jan", 1, 2], ["Feb", 3, 4]]);
        let c = chart(ChartKind::Bar, None, &["orders", "returns"], rows);
        let spec = c.to_echarts().unwrap();
        let series = spec["series"].as_array().unwrap();
        assert_eq!(series[0]["name"], json!("orders"));
        assert_eq!(series[0]["data"], json!([1, 3]));
        assert_eq!(series[1]["name"], json!("returns"));
        assert_eq!(series[1]["data"], json!([2, 4]));
        assert_eq!(spec["yAxis"]["name"], json!("orders, returns"));
    }

    #[test]
    fn a_pie_is_one_slice_per_row() {
        let c = chart(
            ChartKind::Pie,
            None,
            &["count"],
            json!([["A", 7], ["B", 3]]),
        );
        let spec = c.to_echarts().unwrap();
        assert!(spec.get("xAxis").is_none(), "pie has no axes");
        assert_eq!(spec["series"][0]["type"], json!("pie"));
        assert_eq!(
            spec["series"][0]["data"],
            json!([{"name": "A", "value": 7}, {"name": "B", "value": 3}])
        );
    }

    /// Scatter draws on two value axes and keeps a repeated x.
    #[test]
    fn a_scatter_keeps_repeated_x_as_points() {
        let rows = json!([[1, 10], [1, 12], [2.5, 7]]);
        let c = chart(ChartKind::Scatter, None, &["price"], rows);
        let spec = c.to_echarts().unwrap();
        assert_eq!(spec["xAxis"]["type"], json!("value"));
        assert!(spec["xAxis"].get("data").is_none());
        assert_eq!(spec["series"][0]["type"], json!("scatter"));
        assert_eq!(
            spec["series"][0]["data"],
            json!([[1, 10], [1, 12], [2.5, 7]])
        );
    }

    #[test]
    fn numeric_and_null_x_values_become_labels() {
        let rows = json!([[2024, 1], [null, 2]]);
        let c = chart(ChartKind::Bar, None, &["n"], rows);
        let spec = c.to_echarts().unwrap();
        assert_eq!(spec["xAxis"]["data"], json!(["2024", ""]));
    }

    #[test]
    fn no_y_column_draws_nothing() {
        let c = chart(ChartKind::Bar, None, &[], json!([["Jan"]]));
        assert!(c.to_echarts().is_none());
    }
}
