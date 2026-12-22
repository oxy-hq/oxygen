//! What the pre-aggregation cycle (`oxy-preagg`) reads about its deployment.
//!
//! * `OXY_PREAGG_LEFTOVER_SWEEP`: `1`/`true` turns on the leftover-table sweep
//!   (`oxy_preagg::leftover_tables`), which drops rollup tables earlier builds
//!   left in an Airhouse warehouse. **Off by default**, turned on per
//!   deployment, dev first: the first version overloaded staging's Airhouse
//!   (2026-12-01), and the module doc of `leftover_tables` says what bounds it
//!   now. It must be set on the process that runs the cycle (the worker). The
//!   per-build drop (`oxy_preagg::built_table`) does not read it and always
//!   runs.
//!
//! Permissive: nothing here refuses a boot. Any other value is off.
//!
//! * `AIRHOUSE_CATALOG`: the name of the tenants' DuckLake catalog, which the
//!   sweep lists from; unset or empty means Airhouse's default, `lake`.

/// Parse whether the leftover-table sweep runs, from `var`, a lookup over
/// variable names.
pub fn parse_leftover_sweep(var: &dyn Fn(&str) -> Option<String>) -> bool {
    var("OXY_PREAGG_LEFTOVER_SWEEP").is_some_and(|v| {
        let v = v.trim();
        v == "1" || v.eq_ignore_ascii_case("true")
    })
}

/// The DuckLake catalog the sweep lists from, out of `var`.
pub fn parse_ducklake_catalog(var: &dyn Fn(&str) -> Option<String>) -> String {
    var("AIRHOUSE_CATALOG")
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "lake".to_string())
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

    #[test]
    fn the_catalog_is_the_configured_one_or_lake() {
        let parse = |value: Option<&str>| {
            super::parse_ducklake_catalog(&|name| {
                assert_eq!(name, "AIRHOUSE_CATALOG");
                value.map(str::to_string)
            })
        };
        assert_eq!(parse(None), "lake");
        assert_eq!(parse(Some("  ")), "lake");
        assert_eq!(parse(Some(" wh ")), "wh");
    }
}
