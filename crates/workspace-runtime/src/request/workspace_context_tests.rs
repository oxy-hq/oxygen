use super::*;
use axum::extract::FromRequestParts;
use axum::http::StatusCode;
use axum::response::IntoResponse;
// The extractors are `oxy_workspace_request`'s (over the ports) since domain
// S7-3a, and the only ones since S7-5; their resolution tests stay here,
// beside the middleware that publishes the values they read.
use oxy_config_loader::adapters::workspace::builder::WorkspaceBuilder;
use oxy_workspace_request::workspace_manager::{
    WorkspaceManagerReadOnly, WorkspaceManagerWorkingCopy, WorkspaceSecretWriter,
};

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
        error: oxy_config::error::ConfigError::Runtime("refused".into()),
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
/// capabilities. `WorkspaceManagerReadOnly` reads its own — deliberately, so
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
/// `OpenedWorkspace::install` (`oxy_config_loader::adapters::workspace::source`), so that is
/// the source read for it, and the middleware must call it.
#[test]
fn every_context_middleware_publishes_both_managers() {
    let middleware = include_str!("workspace_context.rs");
    let middleware = &middleware[..middleware.find("#[cfg(test)]").unwrap_or(middleware.len())];
    assert!(
        middleware.contains("opened.install(request.extensions_mut())"),
        "workspace_context.rs must publish the managers through the opener's install"
    );
    // Since domain S7-3a both publishers go through one function,
    // `oxy_config_loader::adapters::workspace::publish_manager`: the opener's `install`
    // calls it with the process's file ownership, `local_context` with `true`
    // (local mode owns its files). What it publishes is driven at runtime by
    // `publish_manager_resolves_every_port_extractor`; this keeps both
    // callers on it, and its body publishing each port value.
    let source = include_str!("../../../core/src/adapters/workspace/source.rs");
    let source = &source[..source.find("#[cfg(test)]").unwrap_or(source.len())];
    let install = &source[source.find("fn install(").expect("the opener's install")..];
    let install = &install[..install.find("\n    }\n").unwrap_or(install.len())];
    assert!(
        install.contains("publish_manager("),
        "the opener's install must publish through `publish_manager`"
    );
    let local = include_str!("../../../server/src/router/middlewares/local_context.rs");
    let local = &local[..local.find("#[cfg(test)]").unwrap_or(local.len())];
    // Whitespace-insensitive: rustfmt wraps the call by the length of the path.
    let local_flat: String = local.split_whitespace().collect();
    assert!(
        local_flat.contains("publish_manager(request.extensions_mut(),workspace_manager,true"),
        "local_context.rs must publish through `publish_manager`, owning its files"
    );
    // `publish_manager` sits in `extract.rs`. Since domain S7-5 it publishes
    // the port values only (oxy's concrete twins and their private key are
    // gone); the keys are private to `oxy_config::workspace_request_values`,
    // so its three `publish_*` functions are the only way to publish one.
    let extract = include_str!("../../../core/src/adapters/workspace/extract.rs");
    let extract = &extract[..extract.find("#[cfg(test)]").unwrap_or(extract.len())];
    let publish = &extract[extract
        .find("pub fn publish_manager(")
        .expect("oxy's publish_manager")..];
    let publish = &publish[..publish.find("\n}\n").unwrap_or(publish.len())];
    for needle in [
        "into_read_only()",
        "publish_read_only(",
        "publish_working_copy(",
        "publish_secret_writes(",
        "if owns_files {",
    ] {
        assert!(
            publish.contains(needle),
            "`publish_manager` no longer contains `{needle}`. It must publish \
             the read-only source and the secret write port always, and the \
             working copy when the process owns its files, each as its port \
             value: the read-only extractor reads its OWN value rather than \
             downgrading the disk one, so a capability left unpublished 503s \
             every handler that takes it, from the first request."
        );
    }
}

/// Both publishers' one function, run: every extractor a handler can take
/// resolves from what it publishes (`oxy_workspace_request`'s, over the
/// ports; oxy's concrete family resolved here too until domain S7-5 deleted
/// it), and the working-copy extractor does not resolve on a process that does
/// not own its files.
#[tokio::test]
async fn publish_manager_resolves_every_port_extractor() {
    let dir = tempfile::tempdir().expect("tempdir");
    tokio::fs::write(dir.path().join("config.yml"), "models: []\ndatabases: []\n")
        .await
        .expect("write config");
    let workspace_id = Uuid::new_v4();
    let manager = WorkspaceBuilder::new(workspace_id)
        .with_working_copy(
            dir.path(),
            None,
            oxy_config_loader::config::OnMissing::Empty,
        )
        .await
        .expect("builder")
        .build()
        .await
        .expect("manager");
    let parts = |owns_files: bool| {
        let mut parts = axum::http::Request::builder()
            .body(())
            .expect("request")
            .into_parts()
            .0;
        oxy_config_loader::adapters::workspace::publish_manager(
            &mut parts.extensions,
            manager.clone(),
            owns_files,
        );
        parts
    };

    let mut ide = parts(true);
    let read_only = WorkspaceManagerReadOnly::from_request_parts(&mut ide, &())
        .await
        .ok()
        .expect("every process publishes the read-only port value");
    assert_eq!(read_only.0.workspace_id(), workspace_id);
    let working_copy = WorkspaceManagerWorkingCopy::from_request_parts(&mut ide, &IdeOnlyRoute)
        .await
        .ok()
        .expect("a process that owns its files publishes the working-copy port value");
    assert_eq!(working_copy.0.workspace_id(), workspace_id);

    // The secret write port (domain S7-3b(v)) goes out on both pods: writing a
    // secret needs no files.
    let writer = WorkspaceSecretWriter::from_request_parts(&mut ide, &())
        .await
        .ok()
        .expect("the secret write port is published with the read-only source");
    assert_eq!(writer.workspace_id, workspace_id);

    let mut replica = parts(false);
    assert!(
        WorkspaceSecretWriter::from_request_parts(&mut replica, &())
            .await
            .is_ok(),
        "a diskless replica still publishes the secret write port"
    );
    assert!(
        WorkspaceManagerReadOnly::from_request_parts(&mut replica, &())
            .await
            .is_ok()
    );
    assert!(
        WorkspaceManagerWorkingCopy::from_request_parts(&mut replica, &IdeOnlyRoute)
            .await
            .is_err(),
        "a diskless process must not hand out a working copy"
    );
}

/// The publish gate: `publish_manager` publishes the `WorkingCopy` manager
/// only when the process owns the files (`workspace_middleware` passes
/// `process_owns_workspace_files()`; oxy's
/// `install_publishes_the_working_copy_only_on_a_process_that_owns_files`
/// drives that through the real `install`).
///
/// Read through the extractors, as a handler asks: the keys are private to
/// `oxy_config::workspace_request_values`.
#[tokio::test]
async fn a_diskless_process_publishes_no_working_copy_extension() {
    let dir = tempfile::tempdir().expect("tempdir");
    tokio::fs::write(dir.path().join("config.yml"), "models: []\ndatabases: []\n")
        .await
        .expect("write config");
    let manager = WorkspaceBuilder::new(Uuid::new_v4())
        .with_working_copy(
            dir.path(),
            None,
            oxy_config_loader::config::OnMissing::Empty,
        )
        .await
        .expect("builder")
        .build()
        .await
        .expect("manager");
    let publish = |owns_files: bool| {
        let mut parts = axum::http::Request::builder()
            .body(())
            .expect("request")
            .into_parts()
            .0;
        oxy_config_loader::adapters::workspace::publish_manager(
            &mut parts.extensions,
            manager.clone(),
            owns_files,
        );
        parts
    };

    let mut ide = publish(true);
    assert!(
        WorkspaceManagerWorkingCopy::from_request_parts(&mut ide, &IdeOnlyRoute)
            .await
            .is_ok(),
        "the ide owns its files, so a handler that requires them gets them"
    );

    let mut replica = publish(false);
    assert!(
        WorkspaceManagerReadOnly::from_request_parts(&mut replica, &())
            .await
            .is_ok(),
        "a read-only handler keeps working — that is the whole point of the split"
    );
    assert!(
        WorkspaceManagerWorkingCopy::from_request_parts(&mut replica, &IdeOnlyRoute)
            .await
            .is_err(),
        "a handler that REQUIRES the files must be refused at the door, not \
         handed a manager rooted at a directory that is not here"
    );
}

/// The two extractors read two values, so a pod can publish the
/// capability-free source without publishing the disk one. Until that
/// split existed, `WorkspaceManagerReadOnly` downgraded from `WorkingCopy` and would
/// have died with it — taking every handler that never needed a disk.
#[tokio::test]
async fn read_only_resolves_without_the_disk_manager() {
    let dir = tempfile::tempdir().expect("tempdir");
    tokio::fs::write(dir.path().join("config.yml"), "models: []\ndatabases: []\n")
        .await
        .expect("write config");
    let manager = WorkspaceBuilder::new(Uuid::new_v4())
        .with_working_copy(
            dir.path(),
            None,
            oxy_config_loader::config::OnMissing::Empty,
        )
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
    oxy_config_loader::adapters::workspace::publish_manager(&mut parts.extensions, manager, false);

    assert!(
        WorkspaceManagerReadOnly::from_request_parts(&mut parts, &())
            .await
            .is_ok(),
        "the capability-free manager is all a read-only handler needs"
    );
    assert!(
        WorkspaceManagerWorkingCopy::from_request_parts(&mut parts, &IdeOnlyRoute,)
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

/// The state of a route declared `IdeOnly`: all the working-copy extractor asks
/// of its router is the kernel marker (`oxy-server`'s `IdeState` carries it in
/// the real router, since domain S1-6b out of this crate's reach).
struct IdeOnlyRoute;

impl oxy_shared::fleet_role::IdeRouterState for IdeOnlyRoute {}
