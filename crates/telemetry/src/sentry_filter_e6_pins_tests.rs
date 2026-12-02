//! Sentry classification pins for depth E6 (4/5), 2026-11-29: the queue
//! executors for a queued chat run and a served chat's memory merge went up
//! from `oxy-workspace-runtime` into `oxy-api-threads`, and the
//! `FunctionProjectContext` impl into `oxy-api-custom-apps` as a newtype.
//! Beside `sentry_filter.rs` rather than inside it: that file is over its size
//! budget, and these tests read only its public API.

use tracing::Level;

use crate::sentry_filter::{Disposition, drop_log, is_data_plane_module, sentry_disposition};

/// The executors' old and new module paths. Both log (`warn!` on a failed
/// pipeline start, `info!` on a merge), under the module path.
fn moved_executors() -> [(&'static str, &'static str); 2] {
    [
        (
            "oxy_workspace_runtime::queued_analytics::chat",
            "oxy_api_threads::chat_run",
        ),
        (
            "oxy_workspace_runtime::memory_merge_executor",
            "oxy_api_threads::memory_merge",
        ),
    ]
}

/// Platform code at both paths: kept (an `error` is an event, nothing is
/// dropped) and not the data plane. Neither path carries the `custom_apps`
/// marker, so the move changes nothing in either direction.
#[test]
fn the_e6_executors_keep_their_sentry_lines_after_moving_up() {
    for (old, new) in moved_executors() {
        for module in [old, new] {
            assert_eq!(
                sentry_disposition(module, &Level::ERROR),
                Disposition::Event,
                "{module}"
            );
            assert!(!drop_log(Some(module)), "{module}");
            assert!(!is_data_plane_module(module), "{module}");
        }
    }
}

/// Every level classifies the same at the new path as at the old one.
#[test]
fn the_e6_executors_classify_alike_at_every_level() {
    for (old, new) in moved_executors() {
        for level in [
            Level::ERROR,
            Level::WARN,
            Level::INFO,
            Level::DEBUG,
            Level::TRACE,
        ] {
            assert_eq!(
                sentry_disposition(old, &level),
                sentry_disposition(new, &level),
                "{old} -> {new} at {level}"
            );
        }
    }
}

/// The function seam's impl is the one move that changes a classification:
/// kept at `oxy_workspace_runtime::project_ctx::function_context`, dropped at
/// `oxy_api_custom_apps::data_plane::function_context`, and at
/// `oxy_api_custom_apps::functions::function_context` since domain CA3 (it
/// stayed with the functions when the data plane's routes left), which the
/// `custom_apps` marker covers. It writes no log line at either path, so
/// nothing is lost; `writes_no_log_lines` in that module keeps it so, and a
/// line it ever needs belongs in a kept module or in
/// `CUSTOM_APPS_MARKER_EXEMPT`.
#[test]
fn the_function_seam_impl_is_dropped_at_its_new_path() {
    let old = "oxy_workspace_runtime::project_ctx::function_context";
    let new = "oxy_api_custom_apps::functions::function_context";
    assert_eq!(sentry_disposition(old, &Level::ERROR), Disposition::Event);
    assert!(!drop_log(Some(old)));
    assert_eq!(sentry_disposition(new, &Level::ERROR), Disposition::Drop);
    assert!(drop_log(Some(new)));
}

/// E6 (5/5), the same shape as the function seam above: the custom-app ask's
/// recovery resolver went up from `oxy_workspace_runtime::queued_analytics::caller`
/// to `oxy_api_custom_apps::agent_ask::caller` (the agent piece,
/// `oxy_api_custom_apps_agent::agent_ask::caller`, since domain CA3), which the
/// `custom_apps` marker
/// covers. It writes no log line at either path (`writes_no_log_lines` in that
/// module keeps it so), so nothing is lost. The preview resolver's move
/// (`oxy_api_previews::preview_runtime`) changes nothing: its pair is in
/// `sentry_filter_w5_pins_tests`.
#[test]
fn the_caller_resolver_is_dropped_at_its_new_path() {
    let old = "oxy_workspace_runtime::queued_analytics::caller";
    let new = "oxy_api_custom_apps_agent::agent_ask::caller";
    assert_eq!(sentry_disposition(old, &Level::ERROR), Disposition::Event);
    assert!(!drop_log(Some(old)));
    assert_eq!(sentry_disposition(new, &Level::ERROR), Disposition::Drop);
    assert!(drop_log(Some(new)));
}
