use super::*;
use axum::extract::FromRequestParts;
use axum::http::StatusCode;
use axum::response::IntoResponse;
// The extractors moved to `oxy` in depth G4b; their resolution tests stay here,
// beside the middleware that publishes the extensions they read.
use oxy::adapters::workspace::builder::WorkspaceBuilder;
use oxy::adapters::workspace::extract::{WorkspaceManagerReadOnly, WorkspaceManagerWorkingCopy};
use oxy::adapters::workspace::manager::WorkspaceManager;
use oxy::config::{ReadOnly, WorkingCopy};

/// A stale label is a conflict with the workspace's state; a value that is not
/// a label at all is still a bad request. (Moved from
/// `api::workspaces::detached_tests` with the function, 2026-11-16.) Since
/// domain S3 B1 the label's shape is read by the opener behind
/// `WorkspaceOpener::working_copy_path`, whose refusal says so: `oxy`'s
/// `only_a_well_formed_label_names_the_detached_head` drives the values, and
/// this the status each refusal answers.
#[test]
fn only_a_well_formed_label_is_a_conflict() {
    let refusal = |names_detached_head| WorkingCopyPathError {
        names_detached_head,
        error: oxy_shared::errors::OxyError::RuntimeError("refused".into()),
    };
    assert_eq!(
        unresolved_branch_status(&refusal(true)),
        StatusCode::CONFLICT
    );
    assert_eq!(
        unresolved_branch_status(&refusal(false)),
        StatusCode::BAD_REQUEST
    );
}

/// EVERY middleware that publishes a workspace manager must publish BOTH
/// extensions. `WorkspaceManagerReadOnly` reads its own — deliberately, so
/// a pod can stop publishing the disk one — which means a middleware that
/// inserts only `WorkingCopy` leaves every read-only handler with nothing
/// to find, and its extractor answers a missing extension with 503.
///
/// `local_context` did exactly that, and nothing in the type system or the
/// suite noticed: `--local` is the mode the agentic browser flows boot, so
/// the first sign was four of them failing in CI with 503s from the moment
/// the server came up. A source scan is crude, but it is the only thing
/// here that can see "this file publishes one and not the other".
///
/// Since depth G5b `workspace_middleware` publishes through the opener's
/// `OpenedWorkspace::install` (`oxy::adapters::workspace::source`), so that is
/// the source read for it, and the middleware must call it.
#[test]
fn every_context_middleware_publishes_both_managers() {
    let middleware = include_str!("workspace_context.rs");
    let middleware = &middleware[..middleware.find("#[cfg(test)]").unwrap_or(middleware.len())];
    assert!(
        middleware.contains("opened.install(request.extensions_mut())"),
        "workspace_context.rs must publish the managers through the opener's install"
    );
    for (name, src) in [
        (
            "oxy::adapters::workspace::source (the opener's install)",
            include_str!("../../../core/src/adapters/workspace/source.rs"),
        ),
        (
            "local_context.rs",
            include_str!("../../../server/src/router/middlewares/local_context.rs"),
        ),
    ] {
        let body = &src[..src.find("#[cfg(test)]").unwrap_or(src.len())];
        // The install body only, for the opener: its file also downgrades a
        // manager elsewhere (`WorkingCopySource::into_read_only`).
        let body = body.find("fn install(").map_or(body, |at| &body[at..]);
        assert!(
            body.contains(".insert(workspace_manager)") || body.contains(".insert(manager)"),
            "{name} should publish the WorkingCopy manager"
        );
        assert!(
            body.contains("into_read_only()"),
            "{name} publishes a `WorkspaceManager<WorkingCopy>` but no \
             `ReadOnly` one. The read-only extractor reads its OWN \
             extension rather than downgrading the disk one, so every \
             handler taking `WorkspaceManagerReadOnly` gets a 503 on this \
             surface — from the first request, with nothing in the type \
             system to say so."
        );
    }
}

/// The publish gate, which is the one change in this area that no compiler
/// checks: `workspace_middleware` inserts the `WorkingCopy` extension only
/// on a process that owns the files.
///
/// Asserted on the extension map rather than through the extractor, because
/// the map IS the mechanism — `WorkspaceManagerWorkingCopy` ignores the
/// state it is handed and reads this one type. That the extractor rejects a
/// missing extension is covered by
/// `read_only_resolves_without_the_disk_manager` beside it.
#[tokio::test]
async fn a_diskless_process_publishes_no_working_copy_extension() {
    let dir = tempfile::tempdir().expect("tempdir");
    tokio::fs::write(dir.path().join("config.yml"), "models: []\ndatabases: []\n")
        .await
        .expect("write config");
    let manager = WorkspaceBuilder::new(Uuid::new_v4())
        .with_working_copy(dir.path(), None, oxy::config::OnMissing::Empty)
        .await
        .expect("builder")
        .build()
        .await
        .expect("manager");

    // Exactly what the middleware does, both ways round.
    let publish = |owns_files: bool| {
        let mut ext = axum::http::Extensions::new();
        ext.insert(manager.clone().into_read_only());
        if owns_files {
            ext.insert(manager.clone());
        }
        ext
    };

    let ide = publish(true);
    assert!(
        ide.get::<WorkspaceManager<WorkingCopy>>().is_some(),
        "the ide owns its files, so a handler that requires them gets them"
    );

    let replica = publish(false);
    assert!(
        replica.get::<WorkspaceManager<ReadOnly>>().is_some(),
        "a read-only handler keeps working — that is the whole point of the split"
    );
    assert!(
        replica.get::<WorkspaceManager<WorkingCopy>>().is_none(),
        "a handler that REQUIRES the files must be refused at the door, not \
         handed a manager rooted at a directory that is not here"
    );
}

/// The two extractors read two extensions, so a pod can publish the
/// capability-free manager without publishing the disk one. Until that
/// split existed, `WorkspaceManagerReadOnly` downgraded from `WorkingCopy` and would
/// have died with it — taking every handler that never needed a disk.
#[tokio::test]
async fn read_only_resolves_without_the_disk_manager() {
    let dir = tempfile::tempdir().expect("tempdir");
    tokio::fs::write(dir.path().join("config.yml"), "models: []\ndatabases: []\n")
        .await
        .expect("write config");
    let manager = WorkspaceBuilder::new(Uuid::new_v4())
        .with_working_copy(dir.path(), None, oxy::config::OnMissing::Empty)
        .await
        .expect("builder")
        .build()
        .await
        .expect("manager");

    let mut parts = axum::http::Request::builder()
        .body(())
        .expect("request")
        .into_parts()
        .0;
    parts.extensions.insert(manager.into_read_only());

    assert!(
        WorkspaceManagerReadOnly::from_request_parts(&mut parts, &())
            .await
            .is_ok(),
        "the capability-free manager is all a read-only handler needs"
    );
    assert!(
        WorkspaceManagerWorkingCopy::from_request_parts(
            &mut parts,
            &oxy_app_core::pods::IdeState(oxy_app_core::app_state::bare_app_state(
                oxy_app_core::app_state::BareAppStateParts {
                    authz: oxy_server_authz::enforcer(),
                    compile_host: oxy_compile_runtime::reconcile::enqueue::compile_host(),
                    compile_dispatcher: crate::no_compiles::factory(),
                    monitoring: crate::no_monitoring::adapters(),
                    compiled_revisions: oxy_app_core::app_state::compiled_revisions(),
                    workspace_opener: crate::workspace_ports::workspace_opener(),
                    local_duckdb: crate::workspace_ports::local_duckdb(),
                    feature_flags: crate::workspace_ports::feature_flags(),
                    metric_usage: crate::workspace_ports::metric_usage(),
                    tenancy: crate::workspace_ports::tenancy_membership(),
                    platform_db: crate::workspace_ports::platform_db(),
                }
            )),
        )
        .await
        .is_err(),
        "a handler asking for a disk must be told there isn't one, not handed an empty one"
    );
}

/// An ordinary status denial stays opaque — same bytes as before this
/// type existed, so nothing that mapped a bare code changes shape.
#[test]
fn access_error_status_passes_through_unchanged() {
    let response = WorkspaceAccessError::Status(StatusCode::NOT_FOUND).into_response();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    assert!(
        response.headers().get("x-oxy-assume-required").is_none(),
        "a plain status denial must not advertise assume-role"
    );
}

/// The staff denial explains itself. This is the contract the FE keys off
/// to swap a dead 403 for the assume-role dialog — the header carries the
/// org that must be assumed, so the dialog opens pre-scoped.
#[test]
fn access_error_assume_required_advertises_org_to_assume() {
    let workspace_id = Uuid::new_v4();
    let org_id = Uuid::new_v4();
    let response = WorkspaceAccessError::AssumeRequired {
        workspace_id,
        org_id,
        org_name: Some("Pokehouse".to_string()),
    }
    .into_response();

    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    let header = response
        .headers()
        .get("x-oxy-assume-required")
        .expect("assume-required denial must carry the org header")
        .to_str()
        .expect("header is ascii");
    assert_eq!(
        header,
        org_id.to_string(),
        "header must name the org to assume, not the workspace"
    );
}

/// Collapse whitespace, and close the gap after an opening paren, so an
/// assertion about a call site reads the same however rustfmt broke it.
fn one_line(src: &str) -> String {
    src.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .replace("( ", "(")
}

/// Each handler family must keep naming the source that matches how it
/// resolves its scan root.
///
/// `get_or_load`'s first argument is one autocomplete away from wrong at
/// every call site, and wrong there re-opens the collision the key closed —
/// *silently*, because the layer still loads; it is just the other root's.
/// So assert at the call site: a file-wide check could not tell "keyed
/// correctly" from "nobody mentioned it".
#[test]
fn layer_sources_match_the_handler_family() {
    // The boundary readers key on the revision their resolver reports.
    // A literal at one of their call sites cannot track the fallback arms
    // (`materialise_semantic_entity` returning None for an unpromoted file,
    // a `scan_dir` error), each of which yields a working-copy path while
    // the manager is still pinned to a revision.
    //
    // The world-model family is one of them now: it scanned
    // `semantics_scan_path()` unconditionally and so passed `None`, until
    // its routes became `FleetOk` and its scan moved to
    // `graph::source` (now `oxy-api-world-model`'s).
    for (name, src) in [
        // The semantic explorer and the pre-aggregation status and
        // rebuild, lifted into `oxy-api-semantic` (2026-11-16).
        (
            "oxy-api-semantic semantic.rs",
            include_str!("../../../api-semantic/src/semantic.rs"),
        ),
        (
            "oxy-api-semantic preagg.rs",
            include_str!("../../../api-semantic/src/preagg.rs"),
        ),
        // The IDE handlers, lifted into `oxy-api-world-model`.
        (
            "oxy-api-world-model graph/handlers.rs",
            include_str!("../../../api-world-model/src/graph/handlers.rs"),
        ),
        // The graph cores, lowered into `oxy-world-model`: the IDE
        // handlers above hand them the engine they keyed.
        (
            "oxy-world-model graph/query.rs",
            include_str!("../../../world-model/src/graph/query.rs"),
        ),
        (
            "oxy-world-model graph/instances.rs",
            include_str!("../../../world-model/src/graph/instances.rs"),
        ),
        (
            "oxy-world-model graph/breakdown.rs",
            include_str!("../../../world-model/src/graph/breakdown.rs"),
        ),
        (
            "oxy-api-world-model graph/source.rs",
            include_str!("../../../api-world-model/src/graph/source.rs"),
        ),
    ] {
        let flat = one_line(src);
        assert!(
            !flat.contains("get_or_load(None,"),
            "{name} resolves its scan root through the compile boundary, so it must key \
             on what its resolver reports (scan_source_revision / \
             QueryScanSource::source_revision), not a literal"
        );
    }
}
