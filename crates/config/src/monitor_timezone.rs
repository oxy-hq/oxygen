//! The workspace's default bucketing timezone: the file-level `timezone` of
//! `.monitor.yml`, read from the compiled row.
//!
//! One reader for every metric-tree read that buckets by time: the runner's
//! explain, scan and `run_time_series` (`oxy_workspace_runtime::metric_tree_runner`), and the
//! scenario projection, whose two surfaces pass it to
//! `oxy_metric_monitoring::metric_tree_projection_run::monitor_settings_lossy`.
//! So the two always bucket in the same zone (depth E9b).
//!
//! **Compiled row first** (`ConfigManager::monitor_config`), working copy only
//! as that resolution's own fallback. The runner used to read the working copy
//! alone, so a stateless replica (which has none) bucketed explain and scan in
//! UTC while an IDE node bucketed in the declared zone.
//!
//! **Lenient on purpose:** it reads only `timezone` and ignores every other
//! key. A `.monitor.yml` with an unknown key or a bad monitor entry still
//! supplies its declared zone; the scan path is where such a file is reported
//! as an error. Anything else (no file, an unreadable config, a non-string
//! `timezone`, or a name that is not an IANA zone) is `None`, which means UTC.
//! The last check is the one the strict loader's `finish` makes: an unknown
//! name such as `America/LosAngeles` must never reach the warehouse, where it
//! would fail every query instead of bucketing in UTC.
//!
//! Here, beside the [`CompiledDefinitions`] port it reads, since domain S3 B2
//! (out of `oxy_workspace_runtime::monitor_timezone`, which re-exports it), so
//! the two projection surfaces read it without naming the workspace runtime.

use crate::workspace_source::CompiledDefinitions;
use serde::Deserialize;

/// Only the key this reader owns. No `deny_unknown_fields`: that is the
/// leniency.
#[derive(Deserialize)]
struct FileTimezone {
    #[serde(default)]
    timezone: Option<String>,
}

/// The declared timezone in an already-read `monitor_config()` result.
pub fn monitor_timezone_of<E: std::fmt::Debug>(
    compiled: &Result<Option<serde_json::Value>, E>,
) -> Option<String> {
    match compiled {
        Ok(Some(definition)) => serde_json::from_value::<FileTimezone>(definition.clone())
            .map_err(|e| {
                tracing::debug!(
                    target: "metric_monitoring",
                    error = %e,
                    "`.monitor.yml` declares no readable timezone; bucketing in UTC"
                );
            })
            .ok()
            .and_then(|f| f.timezone)
            .filter(|name| {
                let known = name.parse::<chrono_tz::Tz>().is_ok();
                if !known {
                    tracing::debug!(
                        target: "metric_monitoring",
                        timezone = %name,
                        "`.monitor.yml` names an unknown timezone; bucketing in UTC"
                    );
                }
                known
            }),
        Ok(None) => None,
        Err(e) => {
            tracing::debug!(
                target: "metric_monitoring",
                error = ?e,
                "could not read `.monitor.yml` for its timezone; bucketing in UTC"
            );
            None
        }
    }
}

/// The workspace's declared timezone, read through the compile boundary.
pub async fn monitor_timezone(workspace_manager: &dyn CompiledDefinitions) -> Option<String> {
    monitor_timezone_of(&workspace_manager.monitor_config().await)
}

#[cfg(test)]
mod tests {
    use super::monitor_timezone_of;
    use serde_json::json;

    fn of(v: serde_json::Value) -> Option<String> {
        monitor_timezone_of::<String>(&Ok(Some(v)))
    }

    #[test]
    fn a_declared_zone_is_read() {
        assert_eq!(
            of(json!({ "timezone": "America/Los_Angeles", "monitors": [] })),
            Some("America/Los_Angeles".to_string())
        );
    }

    #[test]
    fn no_zone_no_file_or_no_config_is_utc() {
        assert_eq!(of(json!({ "monitors": [] })), None);
        assert_eq!(of(serde_json::Value::Null), None);
        assert_eq!(monitor_timezone_of::<String>(&Ok(None)), None);
        assert_eq!(monitor_timezone_of(&Err("unreadable".to_string())), None);
    }

    #[test]
    fn a_non_string_zone_is_utc() {
        assert_eq!(of(json!({ "timezone": ["not", "a", "string"] })), None);
    }

    #[test]
    fn an_unknown_zone_name_is_utc() {
        assert_eq!(of(json!({ "timezone": "America/LosAngeles" })), None);
    }

    #[test]
    fn other_keys_do_not_cost_the_zone() {
        assert_eq!(
            of(json!({ "timezone": "Europe/Amsterdam", "not_a_key": 1 })),
            Some("Europe/Amsterdam".to_string())
        );
    }
}
