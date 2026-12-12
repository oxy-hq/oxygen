//! What a server-side in-process DuckDB may use (`oxy_duckdb_limits`): its
//! `memory_limit` (per instance, one for long-lived instances and one for
//! transient ones), threads and spill directory. Each is derived from the
//! container when unset; these variables override. The type is the kernel
//! crate's, handed to it at boot ([`oxy_duckdb_limits::configure`]); the parse
//! stays here, in the central config module.

use std::path::PathBuf;

pub use oxy_duckdb_limits::Overrides as DuckDbConfig;

/// Parse [`DuckDbConfig`] from `var`, a lookup over variable names. A value
/// that is not a positive number is as if unset: the limit is derived.
pub fn parse(var: &dyn Fn(&str) -> Option<String>) -> DuckDbConfig {
    DuckDbConfig {
        memory_limit_mb: positive_mb(var("OXY_DUCKDB_MEMORY_LIMIT_MB")),
        transient_memory_limit_mb: positive_mb(var("OXY_DUCKDB_TRANSIENT_MEMORY_LIMIT_MB")),
        threads: var("OXY_DUCKDB_THREADS")
            .and_then(|v| v.trim().parse::<usize>().ok())
            .filter(|n| *n > 0),
        temp_directory: var("OXY_DUCKDB_TEMP_DIR")
            .map(|v| v.trim().to_owned())
            .filter(|v| !v.is_empty())
            .map(PathBuf::from),
    }
}

/// A positive number of MiB, or `None`.
fn positive_mb(value: Option<String>) -> Option<u64> {
    value
        .and_then(|v| v.trim().parse::<u64>().ok())
        .filter(|mb| *mb > 0)
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::path::PathBuf;

    use super::DuckDbConfig;

    fn parse(pairs: &[(&str, &str)]) -> DuckDbConfig {
        let map: HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        super::parse(&|name| map.get(name).cloned())
    }

    #[test]
    fn unset_derives_every_limit() {
        assert_eq!(parse(&[]), DuckDbConfig::default());
    }

    #[test]
    fn set_values_override_and_unusable_ones_are_unset() {
        let set = parse(&[
            ("OXY_DUCKDB_MEMORY_LIMIT_MB", " 512 "),
            ("OXY_DUCKDB_TRANSIENT_MEMORY_LIMIT_MB", "128"),
            ("OXY_DUCKDB_THREADS", "2"),
            ("OXY_DUCKDB_TEMP_DIR", "/scratch/duckdb"),
        ]);
        assert_eq!(set.memory_limit_mb, Some(512));
        assert_eq!(set.transient_memory_limit_mb, Some(128));
        assert_eq!(set.threads, Some(2));
        assert_eq!(set.temp_directory, Some(PathBuf::from("/scratch/duckdb")));
        let bad = parse(&[
            ("OXY_DUCKDB_MEMORY_LIMIT_MB", "0"),
            ("OXY_DUCKDB_TRANSIENT_MEMORY_LIMIT_MB", "-5"),
            ("OXY_DUCKDB_THREADS", "many"),
            ("OXY_DUCKDB_TEMP_DIR", " "),
        ]);
        assert_eq!(bad, DuckDbConfig::default());
    }
}
