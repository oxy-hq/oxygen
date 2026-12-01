//! What the pre-aggregation cycle (`oxy-preagg`) reads about its deployment.
//!
//! * `OXY_PREAGG_LEFTOVER_SWEEP`: `1`/`true` turns on the leftover-table sweep
//!   (`oxy_preagg::leftover_tables`), which drops rollup tables earlier builds
//!   left in an Airhouse warehouse. **Off by default.** On staging (2026-12-01)
//!   its `information_schema.tables` listing ran about 350 s on a 20,000-table
//!   tenant and the shared Airhouse analytics data plane was OOM-killed twice
//!   during sweep activity, so it stays off until it is reworked. It must be
//!   set on the process that runs the cycle (the worker). The per-build drop
//!   (`oxy_preagg::built_table`) does not read it and always runs.
//!
//! Permissive: nothing here refuses a boot. Any other value is off.

/// Parse whether the leftover-table sweep runs, from `var`, a lookup over
/// variable names.
pub fn parse_leftover_sweep(var: &dyn Fn(&str) -> Option<String>) -> bool {
    var("OXY_PREAGG_LEFTOVER_SWEEP").is_some_and(|v| {
        let v = v.trim();
        v == "1" || v.eq_ignore_ascii_case("true")
    })
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    fn parse(pairs: &[(&str, &str)]) -> bool {
        let map: HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        super::parse_leftover_sweep(&|name| map.get(name).cloned())
    }

    #[test]
    fn the_sweep_is_off_when_unset() {
        assert!(!parse(&[]));
    }

    #[test]
    fn only_one_or_true_turns_the_sweep_on() {
        for on in ["1", "true", "TRUE", " true "] {
            assert!(parse(&[("OXY_PREAGG_LEFTOVER_SWEEP", on)]), "{on:?}");
        }
        for off in ["", "0", "false", "yes", "on"] {
            assert!(!parse(&[("OXY_PREAGG_LEFTOVER_SWEEP", off)]), "{off:?}");
        }
    }
}
