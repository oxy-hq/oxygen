//! Just enough of the Prometheus text format to read a data-plane pod's
//! `/metrics`: the values `/api/stats` does not carry (the write lock's wait
//! histogram, warm instances, queries per tenant).

use std::collections::BTreeMap;

/// One sample line: `name{label="value",...} 12.5`.
#[derive(Debug, Clone, PartialEq)]
pub struct Sample {
    pub name: String,
    pub labels: Vec<(String, String)>,
    pub value: f64,
}

impl Sample {
    fn label(&self, key: &str) -> Option<&str> {
        self.labels
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }
}

/// Every sample in `text`. Comment lines and lines that do not parse are skipped.
pub fn parse(text: &str) -> Vec<Sample> {
    text.lines().filter_map(parse_line).collect()
}

fn parse_line(line: &str) -> Option<Sample> {
    let line = line.trim();
    if line.is_empty() || line.starts_with('#') {
        return None;
    }
    let (series, rest) = match line.find('{') {
        Some(open) => {
            let close = line.rfind('}')?;
            let labels = parse_labels(&line[open + 1..close]);
            ((line[..open].to_string(), labels), &line[close + 1..])
        }
        None => {
            let (name, rest) = line.split_once(char::is_whitespace)?;
            ((name.to_string(), Vec::new()), rest)
        }
    };
    // A timestamp may follow the value; the value is the first token.
    let value = rest.split_whitespace().next()?.parse::<f64>().ok()?;
    Some(Sample {
        name: series.0,
        labels: series.1,
        value,
    })
}

/// `a="x",b="y"`. A value ends at the first quote that is not escaped.
fn parse_labels(body: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut rest = body;
    while let Some((key, after)) = rest.split_once("=\"") {
        let Some(end) = closing_quote(after) else {
            break;
        };
        let key = key.trim_start_matches(',').trim();
        out.push((key.to_string(), after[..end].replace("\\\"", "\"")));
        rest = &after[end + 1..];
    }
    out
}

fn closing_quote(s: &str) -> Option<usize> {
    let bytes = s.as_bytes();
    (0..bytes.len()).find(|&i| bytes[i] == b'"' && (i == 0 || bytes[i - 1] != b'\\'))
}

/// The value of a series with no labels, when the text has one.
pub fn value(samples: &[Sample], name: &str) -> Option<f64> {
    samples
        .iter()
        .find(|s| s.name == name && s.labels.is_empty())
        .map(|s| s.value)
}

/// A labelled series as `label value -> sample value`.
pub fn by_label(samples: &[Sample], name: &str, label: &str) -> BTreeMap<String, f64> {
    samples
        .iter()
        .filter(|s| s.name == name)
        .filter_map(|s| Some((s.label(label)?.to_string(), s.value)))
        .collect()
}

/// How many observations of a histogram there were, and how many were above a bound.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tail {
    pub count: u64,
    pub over: u64,
}

/// Observations of histogram `name` above `bound_secs`, which must be one of its
/// bucket bounds. `None` when the histogram, or that bucket, is absent: an
/// Airhouse without the metric must read as "not measured", not as zero.
pub fn histogram_over(samples: &[Sample], name: &str, bound_secs: f64) -> Option<Tail> {
    let count = value(samples, &format!("{name}_count"))?;
    let bucket = format!("{name}_bucket");
    let at_or_under = samples
        .iter()
        .filter(|s| s.name == bucket)
        .find(|s| {
            s.label("le")
                .and_then(|le| le.parse::<f64>().ok())
                .is_some_and(|le| (le - bound_secs).abs() < 1e-9)
        })?
        .value;
    Some(Tail {
        count: count as u64,
        over: (count - at_or_under).max(0.0) as u64,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = "\
# HELP airhouse_connections_active Active connections
# TYPE airhouse_connections_active gauge
airhouse_connections_active 48
airhouse_tenant_queries_total{tenant_id=\"pokehouse\"} 957
airhouse_tenant_queries_total{tenant_id=\"oxy-ws-1\"} 24
airhouse_write_gate_wait_seconds_bucket{le=\"30\"} 90
airhouse_write_gate_wait_seconds_bucket{le=\"60\"} 96
airhouse_write_gate_wait_seconds_bucket{le=\"+Inf\"} 100
airhouse_write_gate_wait_seconds_sum 812.5
airhouse_write_gate_wait_seconds_count 100
not a metric line
";

    #[test]
    fn reads_plain_and_labelled_samples() {
        let samples = parse(TEXT);
        assert_eq!(value(&samples, "airhouse_connections_active"), Some(48.0));
        let per_tenant = by_label(&samples, "airhouse_tenant_queries_total", "tenant_id");
        assert_eq!(per_tenant.get("pokehouse"), Some(&957.0));
        assert_eq!(per_tenant.get("oxy-ws-1"), Some(&24.0));
    }

    #[test]
    fn counts_the_observations_above_a_bucket_bound() {
        let samples = parse(TEXT);
        let tail = histogram_over(&samples, "airhouse_write_gate_wait_seconds", 60.0);
        assert_eq!(
            tail,
            Some(Tail {
                count: 100,
                over: 4
            })
        );
    }

    /// An Airhouse older than the metric must not read as "no waits".
    #[test]
    fn a_missing_histogram_is_absent_not_zero() {
        let samples = parse("airhouse_connections_active 1\n");
        assert_eq!(
            histogram_over(&samples, "airhouse_write_gate_wait_seconds", 60.0),
            None
        );
        assert_eq!(value(&samples, "airhouse_queries_active"), None);
    }

    #[test]
    fn a_label_value_may_hold_a_comma_and_an_escaped_quote() {
        let samples = parse("m{a=\"x,y\",b=\"say \\\"hi\\\"\"} 3 1700000000\n");
        assert_eq!(
            samples[0].labels,
            vec![
                ("a".to_string(), "x,y".to_string()),
                ("b".to_string(), "say \"hi\"".to_string())
            ]
        );
        assert_eq!(samples[0].value, 3.0);
    }
}
