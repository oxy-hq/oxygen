//! The line a scan leaves on its run row.

use crate::service::ScanResult;

impl ScanResult {
    /// The line a scan's run row keeps. With any failure it carries the first
    /// one's error: the row is where a failing scan is looked up, and counts
    /// alone cannot tell a missing model from a refused warehouse.
    pub fn summary(&self, persisted: usize) -> String {
        const ERROR_MAX_CHARS: usize = 300;
        let counts = format!(
            "scanned={} failed={} persisted={persisted}",
            self.outcomes.len(),
            self.failures.len(),
        );
        let Some(first) = self.failures.first() else {
            return counts;
        };
        let error = first.error.to_string();
        let error: String = error.chars().take(ERROR_MAX_CHARS).collect();
        format!("{counts}; {}: {error}", first.entry.measure)
    }
}

#[cfg(test)]
mod tests {
    use oxy_airlayer_compat::MetricTreeRunnerError;

    use super::*;
    use crate::config::MonitorEntry;
    use crate::service::MonitorFailure;

    const MONITOR: &str = "measure: orders.count\ntime_dimension: orders.day\ngranularity: day\n";

    #[test]
    fn a_failed_scan_says_why() {
        let mut result = ScanResult::default();
        assert_eq!(result.summary(2), "scanned=0 failed=0 persisted=2");

        let entry: MonitorEntry = serde_yaml::from_str(MONITOR).expect("a monitor");
        let error = MetricTreeRunnerError::LayerLoad("no model here".into()).into();
        result.failures.push(MonitorFailure { entry, error });
        let summary = result.summary(0);
        let expected = "scanned=0 failed=1 persisted=0; orders.count: ";
        assert!(summary.starts_with(expected), "{summary}");
        assert!(summary.contains("no model here"), "{summary}");
    }
}
