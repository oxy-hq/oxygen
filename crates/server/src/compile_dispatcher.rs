//! Host impl of [`agentic_pipeline::platform::CompileDispatcher`].
//!
//! Owns the bridge between the runtime executor's `compile` route (which lives
//! in agentic-pipeline, no entity dep) and the actual compile worker (which
//! lives in the host, calls `oxy_compile::*` + `entity`). The route hands over
//! the task; the payload is decoded here, as `oxy-compile-runtime`'s
//! [`CompileTask`] (domain AC0a part 2).
//!
//! The worker resolves the workspace path from the DB rather than from the
//! pipeline's bound `PlatformContext`: compile tasks are claimed `Global` by
//! any worker, so the bound platform's workspace would silently override the
//! compile's intended target.

use std::sync::Arc;

use agentic_core::airconductor::ExecutingTask;
use agentic_pipeline::platform::CompileDispatcher;
use agentic_runtime::compile_dispatch::TaskAssignment;
use async_trait::async_trait;
use sea_orm::DatabaseConnection;
use uuid::Uuid;

use oxy_compile_runtime::ports::{CompiledConfigReader, PreviewChangeCheck};
use oxy_compile_runtime::task::CompileTask;
use oxy_compile_runtime::task_queue::CompileQueue;
use oxy_compile_runtime::worker as compile_worker;

/// The compile worker's [`PreviewChangeCheck`]: after a `Ready` staging
/// compile, queue the revision's Airway change check in the previews' rows
/// when staff preview the branch at that commit.
pub struct OxyPreviewChangeCheck {
    /// The runtime's `RunQueue` adapter (domain R7), over the dispatcher's
    /// task queue. Built here, not taken from `runtime_host`:
    /// `oxy-api-previews`' tests include this file.
    pub runs: agentic_runtime::run_queue::DurableRunQueue,
}

#[async_trait]
impl PreviewChangeCheck for OxyPreviewChangeCheck {
    async fn after_staging_compile(
        &self,
        db: &DatabaseConnection,
        workspace_id: Uuid,
        branch: Option<&str>,
        git_sha: Option<&str>,
        revision_id: Uuid,
    ) {
        oxy_previews::queue::analyze::enqueue_after_staging_compile(
            db,
            &self.runs,
            oxy_previews::queue::analyze::StagingCompile {
                workspace_id,
                branch,
                git_sha,
                revision_id,
            },
        )
        .await;
    }
}

/// The compile worker's [`CompiledConfigReader`], over
/// `oxy_compile_runtime::compiled_reader`: the post-promote health and pre-aggregation
/// reconciles read the promoted revision's compiled config through it. The
/// compile worker takes it from [`OxyCompileDispatcher`], and `oxy-server`'s
/// periodic reconcile driver passes it too.
pub struct OxyCompiledConfigReader;

#[async_trait]
impl CompiledConfigReader for OxyCompiledConfigReader {
    async fn resolve_request_revision(
        &self,
        workspace_id: Uuid,
        branch_hint: Option<&str>,
    ) -> Option<Uuid> {
        oxy_compile_runtime::compiled_reader::resolve_request_revision(workspace_id, branch_hint)
            .await
    }

    async fn resolve_workspace_config_at(
        &self,
        revision_id: Uuid,
    ) -> Result<Option<serde_json::Value>, sea_orm::DbErr> {
        oxy_compile_runtime::compiled_reader::resolve_workspace_config_at(revision_id).await
    }

    async fn resolve_reconcile_config_at(
        &self,
        revision_id: Uuid,
    ) -> Result<Option<serde_json::Value>, sea_orm::DbErr> {
        oxy_compile_runtime::compiled_reader::resolve_reconcile_config_at(revision_id).await
    }

    async fn resolve_workspace_config(
        &self,
        workspace_id: Uuid,
        branch_hint: Option<&str>,
    ) -> Result<Option<serde_json::Value>, sea_orm::DbErr> {
        oxy_compile_runtime::compiled_reader::resolve_workspace_config(workspace_id, branch_hint)
            .await
    }
}

/// The [`agentic_runtime::compile_dispatch::CompileDispatcherFactory`] the
/// composition root wires into every [`oxy_workspace_runtime::runtime_host::RuntimeHost`]: an
/// [`OxyCompileDispatcher`] over the context's database.
pub struct OxyCompileDispatcherFactory {
    /// The queue each worker's post-promote rollup cycle goes on.
    pub queue: CompileQueue,
}

impl agentic_runtime::compile_dispatch::CompileDispatcherFactory for OxyCompileDispatcherFactory {
    fn for_db(&self, db: Arc<DatabaseConnection>) -> Arc<dyn CompileDispatcher> {
        Arc::new(OxyCompileDispatcher::new(db, self.queue.clone()))
    }
}

pub struct OxyCompileDispatcher {
    db: Arc<DatabaseConnection>,
    queue: CompileQueue,
}

impl OxyCompileDispatcher {
    pub fn new(db: Arc<DatabaseConnection>, queue: CompileQueue) -> Self {
        Self { db, queue }
    }

    /// A compile worker over this dispatcher's database, with its adapters.
    fn worker(&self) -> compile_worker::CompileWorker {
        compile_worker::CompileWorker::new(
            self.db.clone(),
            self.queue.clone(),
            Arc::new(OxyPreviewChangeCheck {
                runs: agentic_runtime::run_queue::DurableRunQueue::new(self.queue.clone()),
            }),
            Arc::new(OxyCompiledConfigReader),
            crate::workspace_ports::feature_flags(),
        )
    }

    /// The worktree path of `branch` (subdirectory-aware, via
    /// `effective_workspace_path`). Errors when the branch has no worktree:
    /// `effective_workspace_path` falls back to the main working copy there,
    /// which would compile main's content under the branch's SHA.
    async fn branch_worktree(
        &self,
        workspace_id: Uuid,
        branch: &str,
    ) -> Result<std::path::PathBuf, String> {
        use oxy_git::GitClient;
        use sea_orm::EntityTrait;
        let row = entity::workspaces::Entity::find_by_id(workspace_id)
            .one(self.db.as_ref())
            .await
            .map_err(|e| format!("compile: {e}"))?
            .ok_or_else(|| format!("compile: workspace {workspace_id} not found"))?;
        let root = row
            .path
            .as_deref()
            .map(std::path::PathBuf::from)
            .unwrap_or_default();
        let git = oxy_git::cli::CliGitClient::new();
        if branch != git.get_default_branch(&root).await
            && git.get_worktree_path(&root, branch).is_none()
        {
            return Err(format!(
                "compile: branch {branch:?} has no worktree on this node — re-run the staging compile"
            ));
        }
        oxy_git::workspace_path::effective_workspace_path(&row, Some(branch))
            .await
            .map_err(|e| format!("compile: {e}"))
    }
}

#[async_trait]
impl CompileDispatcher for OxyCompileDispatcher {
    async fn dispatch(&self, assignment: &TaskAssignment) -> Result<ExecutingTask, String> {
        // A task that is not a compile's stored form fails here, with the
        // reason, before anything is resolved.
        let task = CompileTask::from_spec(&assignment.spec).map_err(|e| format!("compile: {e}"))?;
        let workspace_id = task.workspace_id;
        if task.from_git {
            // A commit compile reads no working copy, so none of the checks
            // below apply: there is no path to resolve and no directory that
            // has to be on this node. The worker fetches the commit itself,
            // once the task is executing and can be heartbeated and cancelled.
            let spec = task.worker_spec(std::path::PathBuf::new())?;
            let spec = compile_worker::CompileSpec {
                asked_at: compile_worker::asked_at(&self.db, &assignment.task_id).await,
                ..spec
            };
            return Ok(self.worker().execute(spec));
        }
        let workspace_path = oxy_compile::resolve_workspace_path(&self.db, workspace_id)
            .await
            .map_err(|e| format!("compile: {e}"))?;
        // A staging compile reads the BRANCH's worktree, not the main working
        // copy. The enqueue route (`compile_staging`) already created it and
        // checked it is clean; resolve it the way the IDE does.
        let workspace_path = match (task.kind.as_deref(), task.branch.as_deref()) {
            (Some("staging"), Some(b)) => self.branch_worktree(workspace_id, b).await?,
            _ => workspace_path,
        };
        if !workspace_path.is_dir() {
            return Err(format!(
                "compile: workspace {workspace_id} path {} does not exist on this worker — \
                 a working-copy compile runs only on a node that already holds the files \
                 (the IDE/build singleton with OXY_INPROC_GLOBAL_WORKER=1). A pod without \
                 them can compile a pushed commit instead (a `compile_git` task; see \
                 internal-docs/factory-retirement.md).",
                workspace_path.display()
            ));
        }

        Ok(self.worker().execute(task.worker_spec(workspace_path)?))
    }
}
