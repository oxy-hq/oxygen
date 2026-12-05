//! Sentry classification pins for domain G-root-a (2026-12-01), which moved
//! the bodies of `oxy-server`'s long-running work that need no `AppState` into
//! `oxy-commands`: the global driver's loops (`drivers::recovery`), the drive
//! policy, the run retention sweep and the preview step, the local-mode seed
//! (`commands::local_seed`) and the demo seed (`dev::seed`); part 2 (audit B7)
//! the `oxy serve` and `oxy worker` bodies and the worker's health listener. Beside
//! `sentry_filter.rs` rather than inside it: that file is over its size
//! budget, and these tests read only its public API.
//!
//! The recovery lines set `target: "recovery"` (and `scheduler`,
//! `metric_monitoring`, `health_eval`, `preagg`, `preview`) by hand, so they
//! did not move; the lines that log at their module path did. Every moved
//! module is listed, old path and new, and each must classify the same at
//! both. `drivers::host` is new and logs nothing; it is pinned as platform
//! code so a line added there classifies like the rest.

use tracing::Level;

use crate::sentry_filter::{Disposition, drop_log, is_data_plane_module, sentry_disposition};

/// `(old path in oxy-server, new path in oxy-commands)`.
const PAIRS: &[(&str, &str)] = &[
    (
        "oxy_server::drivers::recovery",
        "oxy_commands::drivers::recovery",
    ),
    (
        "oxy_server::drivers::drive_policy",
        "oxy_commands::drivers::drive_policy",
    ),
    (
        "oxy_server::drivers::run_retention",
        "oxy_commands::drivers::run_retention",
    ),
    (
        "oxy_server::drivers::preview_tick",
        "oxy_commands::drivers::preview_tick",
    ),
    ("oxy_server::drivers", "oxy_commands::drivers::host"),
    (
        "oxy_server::commands::local_seed",
        "oxy_commands::local_seed",
    ),
    ("oxy_server::dev::seed", "oxy_commands::dev::seed"),
    (
        "oxy_server::dev::seed::seed",
        "oxy_commands::dev::seed::seed",
    ),
    (
        "oxy_server::dev::seed::retire_workspaces",
        "oxy_commands::dev::seed::retire_workspaces",
    ),
    (
        "oxy_server::dev::seed::seed_airhouse",
        "oxy_commands::dev::seed::seed_airhouse",
    ),
    (
        "oxy_server::dev::seed::seed_compile",
        "oxy_commands::dev::seed::seed_compile",
    ),
    (
        "oxy_server::dev::seed::seed_llm_keys",
        "oxy_commands::dev::seed::seed_llm_keys",
    ),
    (
        "oxy_server::dev::seed::seed_org_workspace",
        "oxy_commands::dev::seed::seed_org_workspace",
    ),
    (
        "oxy_server::dev::seed::seed_partners",
        "oxy_commands::dev::seed::seed_partners",
    ),
    (
        "oxy_server::dev::seed::seed_platform_grants",
        "oxy_commands::dev::seed::seed_platform_grants",
    ),
    (
        "oxy_server::dev::seed::seed_threads",
        "oxy_commands::dev::seed::seed_threads",
    ),
    // Part 2 (audit B7): the serve and worker bodies, the serve listeners, the
    // shared boot steps (new; pinned as platform code beside the bodies they
    // came out of) and the worker's health listener.
    ("oxy_server::commands::serve", "oxy_commands::serve"),
    ("oxy_server::commands::serve", "oxy_commands::serve::listen"),
    ("oxy_server::commands::serve", "oxy_commands::boot"),
    ("oxy_server::commands::worker", "oxy_commands::worker"),
    ("oxy_server::worker_health", "oxy_commands::worker::health"),
];

/// Every level classifies the same at the new path as at the old one, and the
/// data-plane and log rules agree too.
#[test]
fn the_g_root_a_modules_classify_alike_after_the_move() {
    for (old, new) in PAIRS {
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
        assert_eq!(drop_log(Some(*old)), drop_log(Some(*new)), "{old} -> {new}");
        assert_eq!(
            is_data_plane_module(old),
            is_data_plane_module(new),
            "{old} -> {new}"
        );
    }
}

/// Platform code, at both paths: an `error` is an event, no line is dropped,
/// and none of it is the data plane. No moved path carries the `custom_apps`
/// marker, and none falls under a `DATA_PLANE_MODULE_PREFIXES` entry.
#[test]
fn the_g_root_a_modules_keep_their_sentry_lines_after_the_move() {
    for (old, new) in PAIRS {
        for path in [*old, *new] {
            assert_eq!(
                sentry_disposition(path, &Level::ERROR),
                Disposition::Event,
                "{path}"
            );
            assert!(!drop_log(Some(path)), "{path}");
            assert!(!is_data_plane_module(path), "{path}");
            assert!(!path.contains("custom_apps"), "{path}");
        }
    }
}
