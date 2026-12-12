//! Sentry classification pins for depth wave G (2026-11-30): the moves out of
//! `oxy` that write log lines, each at its old module path and its new one.
//! Beside `sentry_filter.rs` rather than inside it: that file is over its size
//! budget, and these tests read only its public API.
//!
//! - G0b: the servability check's validity cache, `oxy_config_loader::config::servability`
//!   → `oxy_compile::servability`;
//! - G0c: the workspace secret store and `SecretsManager`,
//!   `oxy::service::secret_manager` / `oxy_config_loader::adapters::secrets::*` →
//!   `oxy_platform::secrets::{secret_manager, store::*}`;
//! - G0d and G3: the GitHub client and a workspace's token, `oxy::github::*` →
//!   `oxy_git::github::*`, and a workspace's working copy for a branch,
//!   `oxy_config_loader::adapters::workspace` → `oxy_git::workspace_path`;
//! - G1: the config model's one logging module, `oxy_config_loader::config::auth` →
//!   `oxy_config::auth`; G3: the compile-time semantic gate,
//!   `oxy_config_loader::config::semantic_check` → `oxy_compile_runtime::semantic_check`,
//!   and the scan's reader-order helpers, `oxy_config_loader::config::scan` →
//!   `oxy_config::semantic_files`;
//! - G4a: the background workspace manager,
//!   `oxy_workspace_runtime::preagg_workspace` →
//!   `oxy_config_loader::adapters::workspace::background`, and the scan vocabulary and the
//!   artifact types, `oxy_config_loader::config::{scan, artifacts}` →
//!   `oxy_config::{scan_dir, artifacts}`. None of them logs today; they are
//!   pinned so one that starts to classifies as it would have at the old path.
//! - G5b: the session filters (which log), the header-value resolver and the
//!   local workspace lookup, `oxy_config_loader::adapters::{session_filters, header_value}`
//!   and `oxy_config_loader::config` → `oxy_config::{session_filters, header_value,
//!   local_workspace}`; and `ScanInputs`, `oxy_workspace_runtime::request::
//!   host_state` → `oxy_config_loader::adapters::workspace::extract`, beside the extractor it
//!   wraps.
//!
//! The fs-leak probe (`oxy_shared::workspace_fs_probe`, G0a) pins its target to
//! the old path explicitly, so it needs no pair here. `connection_string` (G1)
//! moved out from under the `oxy::connector` data-plane prefix but writes no
//! log line; it is pinned as not the data plane at its new path. The same holds
//! for the S3-mirror setup SQL (G5b), `oxy::connector::duckdb` →
//! `oxy_config::model`.

use tracing::Level;

use crate::sentry_filter::{Disposition, drop_log, is_data_plane_module, sentry_disposition};

const MOVED: &[(&str, &str)] = &[
    ("oxy::config::servability", "oxy_compile::servability"),
    (
        "oxy::service::secret_manager",
        "oxy_platform::secrets::secret_manager",
    ),
    (
        "oxy::adapters::secrets::manager",
        "oxy_platform::secrets::store::manager",
    ),
    (
        "oxy::adapters::secrets::database",
        "oxy_platform::secrets::store::database",
    ),
    ("oxy::github::client", "oxy_git::github::client"),
    ("oxy::github::app_auth", "oxy_git::github::app_auth"),
    ("oxy::github", "oxy_git::github::workspace_token"),
    ("oxy::adapters::workspace", "oxy_git::workspace_path"),
    ("oxy::config::auth", "oxy_config::auth"),
    (
        "oxy::config::semantic_check",
        "oxy_compile_runtime::semantic_check",
    ),
    ("oxy::config::scan", "oxy_config::semantic_files"),
    (
        "oxy_workspace_runtime::preagg_workspace",
        "oxy::adapters::workspace::background",
    ),
    ("oxy::config::scan", "oxy_config::scan_dir"),
    ("oxy::config::artifacts", "oxy_config::artifacts"),
    (
        "oxy::adapters::session_filters",
        "oxy_config::session_filters",
    ),
    ("oxy::adapters::header_value", "oxy_config::header_value"),
    ("oxy::config", "oxy_config::local_workspace"),
    (
        "oxy_workspace_runtime::request::host_state",
        "oxy::adapters::workspace::extract",
    ),
    // Domain S7-3a: the extractors' port twins, which the surfaces move onto
    // in S7-3b. Neither logs today; pinned so one that starts classifies as
    // the old path would.
    (
        "oxy::adapters::workspace::extract",
        "oxy_workspace_request::workspace_manager",
    ),
];

/// Kept at both paths (an `error` is an event, nothing is dropped) and not the
/// data plane.
#[test]
fn the_wave_g_modules_keep_their_sentry_lines_after_moving() {
    for (old, new) in MOVED {
        for module in [*old, *new] {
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
fn the_wave_g_modules_classify_alike_at_every_level() {
    for (old, new) in MOVED {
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

/// `connection_string` left the `oxy::connector` data-plane prefix; it logs
/// nothing, and at its new path it is not the data plane.
#[test]
fn the_moved_connection_string_parser_is_not_the_data_plane() {
    assert!(is_data_plane_module("oxy::connector::connection_string"));
    assert!(!is_data_plane_module("oxy_config::connection_string"));
}

/// The S3-mirror setup SQL left the `oxy::connector` data-plane prefix (G5b);
/// it logs nothing, and at its new path it is not the data plane.
#[test]
fn the_moved_s3_mirror_sql_is_not_the_data_plane() {
    assert!(is_data_plane_module("oxy::connector::duckdb"));
    assert!(!is_data_plane_module("oxy_config::model::duckdb"));
}
