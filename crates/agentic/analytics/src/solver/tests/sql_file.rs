use super::*;

#[tokio::test]
async fn specifying_handler_short_circuits_for_sql_file_with_oxy_block() {
    let sql_content = "/*\n  oxy:\n    description: \"Daily revenue\"\n*/\nSELECT 1;";
    let file_path = write_temp_sql("daily_revenue.sql", sql_content);

    let intent = AnalyticsIntent {
        selected_automation: Some(file_path.clone()),
        ..make_intent()
    };

    let mut solver = make_solver();
    let handlers = build_analytics_handlers();
    let execute_fn = std::sync::Arc::clone(
        &handlers
            .get("specifying")
            .expect("specifying handler must exist")
            .execute,
    );
    let run_ctx = make_run_ctx();
    let memory = agentic_core::orchestrator::SessionMemory::new(0);

    let result = execute_fn(
        &mut solver,
        ProblemState::Specifying(intent),
        &None,
        &run_ctx,
        &memory,
    )
    .await;

    match result.state_data {
        ProblemState::Executing(solution) => {
            assert_eq!(
                solution.solution_source,
                SolutionSource::SqlFile {
                    file_path: file_path.clone()
                },
                "must carry SolutionSource::SqlFile",
            );
            assert!(
                matches!(&solution.payload, SolutionPayload::Sql(s) if s == sql_content),
                "must carry the file contents as precomputed SQL",
            );
            assert_eq!(
                solution.connector_name, "default",
                "must fall back to the default connector when no `database:` annotation is set",
            );
        }
        other => panic!(
            "expected ProblemState::Executing, got: {:?}",
            std::mem::discriminant(&other)
        ),
    }

    let _ = std::fs::remove_dir_all(file_path.parent().unwrap());
}

#[tokio::test]
async fn specifying_handler_returns_file_read_error_for_missing_sql_file() {
    let file_path = std::path::PathBuf::from("/nonexistent/path/missing_query.sql");
    let intent = AnalyticsIntent {
        selected_automation: Some(file_path.clone()),
        ..make_intent()
    };

    let mut solver = make_solver();
    let handlers = build_analytics_handlers();
    let execute_fn = std::sync::Arc::clone(
        &handlers
            .get("specifying")
            .expect("specifying handler must exist")
            .execute,
    );
    let run_ctx = make_run_ctx();
    let memory = agentic_core::orchestrator::SessionMemory::new(0);

    let result = execute_fn(
        &mut solver,
        ProblemState::Specifying(intent),
        &None,
        &run_ctx,
        &memory,
    )
    .await;

    match result.state_data {
        ProblemState::Diagnosing { error, back } => {
            assert!(
                matches!(&error, AnalyticsError::FileReadError { file_path: fp, .. }
                    if fp.contains("missing_query.sql")),
                "expected FileReadError for missing SQL file, got: {error:?}",
            );
            assert!(
                matches!(back, BackTarget::Clarify(_, _)),
                "must hand the back-edge to Clarify so the LLM can recover",
            );
        }
        other => panic!(
            "expected ProblemState::Diagnosing, got: {:?}",
            std::mem::discriminant(&other)
        ),
    }
}

#[tokio::test]
async fn specifying_handler_routes_sql_file_to_database_from_oxy_annotation() {
    let sql_content = "/*\n  oxy:\n    database: analytics_db\n*/\nSELECT 1;";
    let file_path = write_temp_sql("by_db.sql", sql_content);

    let intent = AnalyticsIntent {
        selected_automation: Some(file_path.clone()),
        ..make_intent()
    };

    let mut solver = make_solver_with_named_connector("analytics_db");
    let handlers = build_analytics_handlers();
    let execute_fn = std::sync::Arc::clone(
        &handlers
            .get("specifying")
            .expect("specifying handler must exist")
            .execute,
    );
    let run_ctx = make_run_ctx();
    let memory = agentic_core::orchestrator::SessionMemory::new(0);

    let result = execute_fn(
        &mut solver,
        ProblemState::Specifying(intent),
        &None,
        &run_ctx,
        &memory,
    )
    .await;

    match result.state_data {
        ProblemState::Executing(solution) => {
            assert_eq!(
                solution.connector_name, "analytics_db",
                "must honor `database:` annotation when the named connector exists",
            );
        }
        other => panic!(
            "expected ProblemState::Executing, got: {:?}",
            std::mem::discriminant(&other)
        ),
    }

    let _ = std::fs::remove_dir_all(file_path.parent().unwrap());
}

#[tokio::test]
async fn a_verified_querys_unregistered_database_survives_to_the_routing_guard() {
    let sql_content = "/*\n  oxy:\n    database: not_registered\n*/\nSELECT 1;";
    let file_path = write_temp_sql("unknown_db.sql", sql_content);

    let intent = AnalyticsIntent {
        selected_automation: Some(file_path.clone()),
        ..make_intent()
    };

    let mut solver = make_solver();
    let handlers = build_analytics_handlers();
    let execute_fn = std::sync::Arc::clone(
        &handlers
            .get("specifying")
            .expect("specifying handler must exist")
            .execute,
    );
    let run_ctx = make_run_ctx();
    let memory = agentic_core::orchestrator::SessionMemory::new(0);

    let result = execute_fn(
        &mut solver,
        ProblemState::Specifying(intent),
        &None,
        &run_ctx,
        &memory,
    )
    .await;

    match result.state_data {
        ProblemState::Executing(solution) => {
            // NOT "default". Substituting it here would launder the misroute
            // past `resolve_solution_connector`, which only sees what this
            // stage puts in `connector_name` -- and a Verified Query is
            // hand-written SQL bound to one dialect, so running it elsewhere
            // is the failure this whole change exists to stop.
            assert_eq!(
                solution.connector_name, "not_registered",
                "the annotated database must reach execute so the routing guard can reject it",
            );
        }
        other => panic!(
            "expected ProblemState::Executing, got: {:?}",
            std::mem::discriminant(&other)
        ),
    }

    let _ = std::fs::remove_dir_all(file_path.parent().unwrap());
}

// ── workspace-relative SQL file path resolution ───────────────────────────

/// A relative `selected_automation` path must be joined against `workspace_path`
/// and read successfully, matching the behaviour of `search_automations` which
/// returns workspace-relative paths.
#[tokio::test]
async fn specifying_handler_resolves_relative_sql_path_against_workspace() {
    let sql_content =
        "/*\n  oxy:\n    description: \"Store count\"\n*/\nSELECT COUNT(*) FROM stores;";
    // Write to a temp workspace dir, keeping a relative name.
    let workspace = std::env::temp_dir().join(format!(
        "oxy_ws_test_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(workspace.join("example_sql")).unwrap();
    std::fs::write(
        workspace.join("example_sql/total_number_of_store.sql"),
        sql_content,
    )
    .unwrap();

    // Supply only the relative path — as search_automations would return it.
    let rel_path = std::path::PathBuf::from("example_sql/total_number_of_store.sql");
    let intent = AnalyticsIntent {
        selected_automation: Some(rel_path.clone()),
        ..make_intent()
    };

    let mut solver = make_solver().with_workspace_path(workspace.clone());
    let handlers = build_analytics_handlers();
    let execute_fn = std::sync::Arc::clone(
        &handlers
            .get("specifying")
            .expect("specifying handler must exist")
            .execute,
    );
    let run_ctx = make_run_ctx();
    let memory = agentic_core::orchestrator::SessionMemory::new(0);

    let result = execute_fn(
        &mut solver,
        ProblemState::Specifying(intent),
        &None,
        &run_ctx,
        &memory,
    )
    .await;

    match result.state_data {
        ProblemState::Executing(solution) => {
            assert!(
                matches!(
                    &solution.solution_source,
                    SolutionSource::SqlFile { file_path: fp } if *fp == rel_path
                ),
                "must carry the original relative path in SolutionSource",
            );
            assert!(
                matches!(&solution.payload, SolutionPayload::Sql(sql) if !sql.is_empty()),
                "SQL payload must be non-empty",
            );
        }
        other => panic!(
            "expected ProblemState::Executing, got: {:?}",
            std::mem::discriminant(&other)
        ),
    }

    let _ = std::fs::remove_dir_all(&workspace);
}

/// Without `workspace_path` configured, a bare relative path fails to read
/// (resolves against CWD, which won't have the file), confirming the fix is
/// load-bearing.
#[tokio::test]
async fn specifying_handler_relative_sql_path_fails_without_workspace_path() {
    let rel_path = std::path::PathBuf::from("example_sql/this_file_does_not_exist_in_cwd.sql");
    let intent = AnalyticsIntent {
        selected_automation: Some(rel_path.clone()),
        ..make_intent()
    };

    // No with_workspace_path — solver has workspace_path: None.
    let mut solver = make_solver();
    let handlers = build_analytics_handlers();
    let execute_fn = std::sync::Arc::clone(
        &handlers
            .get("specifying")
            .expect("specifying handler must exist")
            .execute,
    );
    let run_ctx = make_run_ctx();
    let memory = agentic_core::orchestrator::SessionMemory::new(0);

    let result = execute_fn(
        &mut solver,
        ProblemState::Specifying(intent),
        &None,
        &run_ctx,
        &memory,
    )
    .await;

    assert!(
        matches!(
            result.state_data,
            ProblemState::Diagnosing {
                error: AnalyticsError::FileReadError { .. },
                ..
            }
        ),
        "relative path without workspace_path must produce FileReadError",
    );
}

/// A path containing `..` that would escape the workspace root must be
/// rejected with a FileReadError, not silently read.
#[tokio::test]
async fn specifying_handler_rejects_traversal_path() {
    let workspace = std::env::temp_dir().join(format!(
        "oxy_traversal_test_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&workspace).unwrap();

    // A traversal path that escapes the workspace. The `.sql`
    // extension is load-bearing: the containment guard lives inside
    // the SQL-file short-circuit in `build_specifying_handler`'s
    // step-0 branch, which only fires for `.sql` paths.
    let traversal = std::path::PathBuf::from("../../etc/passwd.sql");
    let intent = AnalyticsIntent {
        selected_automation: Some(traversal),
        ..make_intent()
    };

    let mut solver = make_solver().with_workspace_path(workspace.clone());
    let handlers = build_analytics_handlers();
    let execute_fn = std::sync::Arc::clone(
        &handlers
            .get("specifying")
            .expect("specifying handler must exist")
            .execute,
    );
    let run_ctx = make_run_ctx();
    let memory = agentic_core::orchestrator::SessionMemory::new(0);

    let result = execute_fn(
        &mut solver,
        ProblemState::Specifying(intent),
        &None,
        &run_ctx,
        &memory,
    )
    .await;

    assert!(
        matches!(
            result.state_data,
            ProblemState::Diagnosing {
                error: AnalyticsError::FileReadError { ref message, .. },
                ..
            } if message.contains("escapes workspace root")
        ),
        "traversal path must be rejected with a containment error",
    );

    let _ = std::fs::remove_dir_all(&workspace);
}

// ── SQL file failure routing through the Executing handler ────────────────

#[tokio::test]
async fn execute_handler_routes_sql_file_failure_to_clarify_not_specify() {
    use agentic_core::{RunContext, SessionMemory};

    let mut solver = make_solver();
    let file_path = std::path::PathBuf::from("queries/broken.sql");
    let solution = AnalyticsSolution {
        payload: SolutionPayload::Sql("SELECT * FROM nope".to_string()),
        solution_source: SolutionSource::SqlFile {
            file_path: file_path.clone(),
        },
        connector_name: "default".to_string(),
        semantic_query: None,
    };

    let handlers = build_analytics_handlers();
    let execute_fn = std::sync::Arc::clone(
        &handlers
            .get("executing")
            .expect("executing handler must exist")
            .execute,
    );
    let run_ctx = RunContext {
        intent: Some(make_intent()),
        spec: Some(make_spec()),
        retry_ctx: None,
    };
    let memory = SessionMemory::new(0);

    let result = execute_fn(
        &mut solver,
        ProblemState::Executing(solution),
        &None,
        &run_ctx,
        &memory,
    )
    .await;

    match result.state_data {
        ProblemState::Diagnosing { back, .. } => {
            assert!(
                matches!(back, BackTarget::Clarify(_, _)),
                "SqlFile failures must route to Clarify (not Specify) so the LLM \
                 can pick a different path instead of looping on the same file",
            );
        }
        other => panic!(
            "expected ProblemState::Diagnosing, got: {:?}",
            std::mem::discriminant(&other)
        ),
    }
}

// ── FileReadError surfaces as fatal in diagnose ───────────────────────────

#[tokio::test]
async fn diagnose_file_read_error_is_fatal() {
    let mut s = make_solver();
    let err = AnalyticsError::FileReadError {
        file_path: "queries/missing.sql".to_string(),
        message: "No such file or directory".to_string(),
    };
    assert!(matches!(
        s.diagnose(
            err,
            BackTarget::Clarify(make_intent(), Default::default()),
            &make_run_ctx()
        )
        .await,
        Err(AnalyticsError::FileReadError { .. })
    ));
}

// ── execution_type_for tags SqlFile as verified ───────────────────────────

#[test]
fn execution_type_for_sql_file_is_verified() {
    use crate::solver::executing::execution_type_for;
    let (kind, is_verified) = execution_type_for(&SolutionSource::SqlFile {
        file_path: std::path::PathBuf::from("queries/q.sql"),
    });
    assert_eq!(kind, "verified_sql");
    assert!(is_verified);
}
