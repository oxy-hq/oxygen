//! Per-workspace context construction for the pre-aggregation cycle.
//!
//! `build_workspace_manager` moved to `oxy_config_loader::adapters::workspace::background`
//! in depth G4a (wave G); its one-release re-export here went in depth G5b,
//! when this crate stopped naming `oxy`. Its DB test stays here, since it
//! needs the runtime migrator and app-core's revision resolver, neither of
//! which `oxy` may name.

#[cfg(test)]
mod tests {
    //! DB-backed; skips when `OXY_DATABASE_URL` is unset (`test_support::test_db`).
    //! Every row it writes is keyed by a fresh workspace id, so it needs no lock.

    use entity::{revisions, workspace_compiled_configs, workspaces};
    use sea_orm::{ActiveModelTrait, DatabaseConnection, EntityTrait, Set};
    use uuid::Uuid;

    use oxy_config_loader::adapters::workspace::background::build_workspace_manager;
    use oxy_test_utils::db::SKIP_MSG;

    /// [`oxy_test_utils::db::test_db`] with the runtime migrator, as `oxy-app`'s
    /// `server::test_support::test_db` names it.
    async fn test_db() -> Option<DatabaseConnection> {
        oxy_test_utils::db::test_db::<agentic_runtime::migration::RuntimeMigrator>().await
    }

    /// A workspace whose `path` is a directory with no `config.yml` — a worker
    /// node, which has the column but not the checkout — and a promoted revision
    /// carrying a compiled config.
    async fn seed_promoted_workspace(db: &DatabaseConnection, path: &str) -> (Uuid, Uuid) {
        let now = chrono::Utc::now().fixed_offset();
        let workspace_id = Uuid::new_v4();
        workspaces::ActiveModel {
            id: Set(workspace_id),
            name: Set(format!("preagg-ws-{workspace_id}")),
            git_namespace_id: Set(None),
            git_remote_url: Set(None),
            created_at: Set(now),
            updated_at: Set(now),
            path: Set(Some(path.to_string())),
            last_opened_at: Set(None),
            created_by: Set(None),
            org_id: Set(None),
            status: Set(workspaces::WorkspaceStatus::Ready),
            error: Set(None),
            monthly_vlm_budget_micros: Set(None),
            current_revision_id: Set(None),
            default_branch: Set(None),
            repo_subdir: Set(None),
            default_branch_attempted_at: Set(None),
        }
        .insert(db)
        .await
        .expect("seed workspace");

        let revision_id = Uuid::new_v4();
        revisions::ActiveModel {
            revision_id: Set(revision_id),
            workspace_id: Set(workspace_id),
            git_sha: Set(format!("sha-{revision_id}")),
            branch: Set(Some("main".to_string())),
            schema_version: Set(1),
            status: Set("ready".to_string()),
            kind: Set("main".to_string()),
            owner_user_id: Set(None),
            compiler_version: Set("test".to_string()),
            started_at: Set(now),
            finished_at: Set(Some(now)),
            file_count_seen: Set(0),
            file_count_compiled: Set(0),
            file_count_failed: Set(0),
            error_summary: Set(None),
        }
        .insert(db)
        .await
        .expect("seed revision");

        workspace_compiled_configs::ActiveModel {
            revision_id: Set(revision_id),
            databases: Set(serde_json::json!([])),
            models: Set(Some(serde_json::json!([]))),
            integrations: Set(None),
            repositories: Set(None),
            builder_agent: Set(None),
            mcp: Set(None),
            other: Set(None),
        }
        .insert(db)
        .await
        .expect("seed compiled config");

        let mut ws: workspaces::ActiveModel = workspaces::Entity::find_by_id(workspace_id)
            .one(db)
            .await
            .expect("load workspace")
            .expect("workspace exists")
            .into();
        ws.current_revision_id = Set(Some(revision_id));
        ws.update(db).await.expect("promote revision");

        (workspace_id, revision_id)
    }

    /// Regression: the cycle built the workspace with no revision, so the
    /// builder read the (absent) working copy. On a worker the semantic scan
    /// then found nothing and enqueued a lazy self-heal compile — which, since
    /// it succeeds, re-ran on every preagg heartbeat and promoted a fresh
    /// `local-<uuid>` revision every ~5 minutes.
    #[tokio::test]
    async fn builds_from_the_promoted_revision_not_the_working_copy() {
        let Some(db) = test_db().await else {
            eprintln!("{SKIP_MSG}");
            return;
        };
        let no_checkout = tempfile::tempdir().expect("tempdir");
        let (workspace_id, revision_id) =
            seed_promoted_workspace(&db, no_checkout.path().to_str().unwrap()).await;

        let wm = build_workspace_manager(
            &db,
            workspace_id,
            &*oxy_compile_runtime::compiled_revisions(),
        )
        .await
        .expect("build workspace manager");

        assert_eq!(
            wm.config_manager.revision_id(),
            Some(revision_id),
            "preagg must read the promoted revision, not the working copy"
        );
    }
}
