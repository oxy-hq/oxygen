//! A captured `ctx.log` / `console.*` line from a function run (custom-apps
//! split B5: down from `oxy_api_custom_apps::custom_apps_functions`, so the
//! live tail's producer, [`crate::tail::producer`], reads the run's buffer
//! without naming the function host).

/// A captured `ctx.log` / `console.*` line from a function run, surfaced back to
/// the app (as SSE `log` frames) so a developer sees output without opening the
/// oxy server logs. Un-gated, so the handler can hold the buffer regardless of
/// the `custom-app-functions` feature.
#[derive(Clone, serde::Serialize)]
pub struct LogLine {
    pub level: String,
    pub message: String,
}
