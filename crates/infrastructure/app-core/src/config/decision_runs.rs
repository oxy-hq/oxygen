//! How a worker runs decision runs: each in a process of its own, with a memory limit, out
//! of a pool the worker lends them (`oxy_api_decision::decision::isolation`).
//!
//! Permissive, like metering: an unparseable number is unset (the derived default), and
//! only the exact word `inline` turns isolation off, so a typo keeps the worker protected.

/// What the deployment says about decision runs' processes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DecisionRunsConfig {
    /// `OXY_DECISION_ISOLATION=inline`: run decision runs in the worker's own process, as
    /// before isolation. Anything else (or unset) runs each in its own process.
    pub inline: bool,
    /// `OXY_DECISION_RUN_MEMORY_MB`: the most resident memory one run's process may use.
    /// Unset: half the container's memory limit, else 4096.
    pub run_memory_mb: Option<u64>,
    /// `OXY_DECISION_RUNS_MEMORY_MB`: what all of a worker's runs' processes may hold
    /// between them. Unset: three quarters of the container's limit, else no pool.
    pub pool_memory_mb: Option<u64>,
}

impl DecisionRunsConfig {
    pub fn parse(var: &dyn Fn(&str) -> Option<String>) -> Self {
        let mb = |name: &str| {
            var(name)
                .and_then(|v| v.trim().parse::<u64>().ok())
                .filter(|&n| n > 0)
        };
        Self {
            inline: var("OXY_DECISION_ISOLATION")
                .is_some_and(|v| v.trim().eq_ignore_ascii_case("inline")),
            run_memory_mb: mb("OXY_DECISION_RUN_MEMORY_MB"),
            pool_memory_mb: mb("OXY_DECISION_RUNS_MEMORY_MB"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::DecisionRunsConfig;

    fn parse(pairs: &[(&str, &str)]) -> DecisionRunsConfig {
        DecisionRunsConfig::parse(&|name| {
            (pairs.iter())
                .find(|(k, _)| *k == name)
                .map(|(_, v)| v.to_string())
        })
    }

    #[test]
    fn unset_isolates_with_derived_limits() {
        let c = parse(&[]);
        assert!(!c.inline);
        assert_eq!((c.run_memory_mb, c.pool_memory_mb), (None, None));
    }

    #[test]
    fn only_the_word_inline_turns_isolation_off() {
        assert!(parse(&[("OXY_DECISION_ISOLATION", " Inline ")]).inline);
        assert!(!parse(&[("OXY_DECISION_ISOLATION", "inlin")]).inline);
        assert!(!parse(&[("OXY_DECISION_ISOLATION", "process")]).inline);
    }

    #[test]
    fn limits_are_positive_whole_mb_or_unset() {
        let c = parse(&[
            ("OXY_DECISION_RUN_MEMORY_MB", "512"),
            ("OXY_DECISION_RUNS_MEMORY_MB", "0"),
        ]);
        assert_eq!(c.run_memory_mb, Some(512));
        assert_eq!(c.pool_memory_mb, None);
        let c = parse(&[("OXY_DECISION_RUN_MEMORY_MB", "lots")]);
        assert_eq!(c.run_memory_mb, None);
    }
}
