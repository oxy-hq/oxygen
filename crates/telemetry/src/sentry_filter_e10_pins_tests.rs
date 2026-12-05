//! Sentry classification pins for depth E10, 2026-11-29: the write hold, the
//! statement classifier and the rollup short-circuit went from `oxy-surface-core`
//! to `oxy-workspace-runtime`, their only user below the `api-*` surfaces.
//! Beside `sentry_filter.rs` rather than inside it: that file is over its size
//! budget, and these tests read only its public API.
//!
//! None of the moved modules writes a log line today. The pins hold the
//! classification still for the day one does: platform code at both paths,
//! kept, and not the data plane. The holding connector forwards SQL, but no
//! data-plane prefix names its module at either path, so the move changes
//! nothing in either direction.
//!
//! Domain S3-7 (CA-b) moved the write hold and the classifier on, into
//! `agentic_connector`, where they are the data plane:
//! `sentry_filter_s3_cab_pins_tests` pins the new paths. The pins below keep
//! the E10 paths as they classified.

use tracing::Level;

use crate::sentry_filter::{Disposition, drop_log, is_data_plane_module, sentry_disposition};

/// The moved modules' old and new module paths.
fn moved_modules() -> [(&'static str, &'static str); 5] {
    [
        (
            "oxy_surface_core::write_hold",
            "oxy_workspace_runtime::write_hold",
        ),
        (
            "oxy_surface_core::write_hold::connector",
            "oxy_workspace_runtime::write_hold::connector",
        ),
        (
            "oxy_surface_core::write_hold::connector::pg",
            "oxy_workspace_runtime::write_hold::connector::pg",
        ),
        (
            "oxy_surface_core::sql_kind",
            "oxy_workspace_runtime::sql_kind",
        ),
        (
            "oxy_surface_core::preagg_context",
            "oxy_workspace_runtime::preagg_context",
        ),
    ]
}

/// Kept at both paths (an `error` is an event, nothing is dropped) and not the
/// data plane. Neither path carries the `custom_apps` marker.
#[test]
fn the_e10_modules_keep_their_sentry_lines_after_moving() {
    for (old, new) in moved_modules() {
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
fn the_e10_modules_classify_alike_at_every_level() {
    for (old, new) in moved_modules() {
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

/// E10 (4/N): the agentic pipeline's pre-built Airhouse connector left
/// `oxy_workspace_runtime::connector` for its `pre_built` submodule. It logs a
/// failed build at `warn`; the move must not change how that line is
/// classified, at any surface.
#[test]
fn the_pre_built_connector_classifies_alike_after_moving() {
    let (old, new) = (
        "oxy_workspace_runtime::connector",
        "oxy_workspace_runtime::connector::pre_built",
    );
    assert_eq!(is_data_plane_module(old), is_data_plane_module(new));
    assert_eq!(drop_log(Some(old)), drop_log(Some(new)));
    assert!(!drop_log(Some(new)), "{new}");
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
