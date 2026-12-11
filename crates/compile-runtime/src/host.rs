//! This crate's side of the [`oxy_compile::CompileHost`]: the adapter behind
//! [`oxy_compile::CompileCommands`], the compiles a surface asks for.
//!
//! Each method delegates to the function it is named after, so a route that
//! asks through the port runs exactly what it ran when it called this crate
//! directly. `oxy-server` builds it into the host it hands `AppState`
//! ([`crate::reconcile::enqueue::compile_host`]); the `oxy-api-*` surfaces
//! take that host and name only `oxy-compile` (domain wave S6: this crate is
//! the compile domain's adapter, one tier above the surfaces' T1 deps).

use async_trait::async_trait;
use oxy_compile::compile_status::CompileState;
use oxy_compile::push::{Handled, PushEvent};
use oxy_compile::request::{CommitCompile, CommitRefusal, MainSource, Refusal, Target};
use oxy_compile::{CompileCommands, RevisionKind};
use sea_orm::{DatabaseConnection, DbErr};
use uuid::Uuid;

use crate::task_queue::{CompileQueue, OnQueue};

/// The production [`CompileCommands`]: `request`, `git` and `reconcile`, over
/// the queue `oxy-server` hands in ([`crate::task_queue`]).
pub struct CompileRuntimeCommands {
    pub queue: CompileQueue,
}

impl CompileRuntimeCommands {
    /// The database `db` and this host's queue, as the functions take them.
    fn on<'a>(&'a self, db: &'a DatabaseConnection) -> OnQueue<'a> {
        OnQueue {
            db,
            queue: self.queue.as_ref(),
        }
    }
}

#[async_trait]
impl CompileCommands for CompileRuntimeCommands {
    async fn compile(
        &self,
        db: &DatabaseConnection,
        workspace: &entity::workspaces::Model,
        target: Target<'_>,
        kind: RevisionKind,
    ) -> Result<CompileState, Refusal> {
        crate::request::compile(self.on(db), workspace, target, kind).await
    }

    async fn main_source(
        &self,
        workspace: &entity::workspaces::Model,
        branch: Option<&str>,
        owns_working_copy: bool,
    ) -> Result<MainSource, Refusal> {
        crate::request::main_source(workspace, branch, owns_working_copy).await
    }

    async fn validate_commit_compile(
        &self,
        db: &DatabaseConnection,
        workspace_id: Uuid,
        git_sha: Option<&str>,
    ) -> Result<String, CommitRefusal> {
        crate::git::validate_request(db, workspace_id, git_sha)
            .await
            .map_err(|e| CommitRefusal {
                code: e.code(),
                message: e.to_string(),
            })
    }

    async fn enqueue_commit_compile(
        &self,
        db: &DatabaseConnection,
        workspace_id: Uuid,
        commit: CommitCompile<'_>,
    ) -> Result<String, DbErr> {
        crate::git::enqueue(self.on(db), workspace_id, commit).await
    }

    async fn enqueue_import_compile(
        &self,
        db: &DatabaseConnection,
        workspace_id: Uuid,
        git_sha: String,
        branch: String,
    ) {
        crate::reconcile::enqueue::enqueue_import_compile(
            self.on(db),
            workspace_id,
            git_sha,
            branch,
        )
        .await;
    }

    async fn handle_push(
        &self,
        db: &DatabaseConnection,
        push: &PushEvent,
    ) -> Result<Handled, DbErr> {
        crate::reconcile::push::handle(self.on(db), push).await
    }
}
