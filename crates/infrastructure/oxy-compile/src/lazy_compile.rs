//! The lazy-compile port: how a reader that found nothing compiled asks for a
//! compile, without depending on the crate that runs one.
//!
//! A request (or a background context build) that misses the compile boundary
//! answers *retryable* and asks for a deduped, backed-off compile so the next
//! try succeeds. The asking happens in `oxy-workspace-runtime`; the compile
//! (self-heal, dedupe, throttle, reconcile check) is `oxy-compile-runtime`'s
//! `reconcile::enqueue::enqueue_lazy_compile`. The workspace runtime and the
//! compile runtime are siblings, so the runtime names this port and
//! `oxy-server` hands it the compile runtime's implementation (depth E3).
//!
//! A missing wire is a compile error: [`CompileHost`] has no default and no
//! no-op constructor, and every holder takes it as a required value.

use std::sync::Arc;

use async_trait::async_trait;
use sea_orm::DatabaseConnection;
use uuid::Uuid;

use crate::request::CompileCommands;

/// Seconds a lazy compile backs off after one ran (the throttle window the
/// compile runtime applies, and the success cooldown the workspace runtime's
/// `request_compile` applies before asking again).
pub const LAZY_COMPILE_BACKOFF_SECS: i64 = 300;

/// Ask for a deduped, backed-off compile of a workspace that has nothing
/// compiled to serve.
///
/// Best-effort and infallible by contract: the caller has already decided its
/// answer (a retryable refusal, a `503` with `x-oxy-needs-recompile`), and that
/// answer must not change with whether the ask went through.
#[async_trait]
pub trait LazyCompile: Send + Sync {
    async fn request_lazy_compile(&self, db: &DatabaseConnection, workspace_id: Uuid);
}

/// The compile ports a workspace runtime and a surface hold, as one required
/// value: the lazy-compile ask, and the compiles a surface asks for
/// ([`CompileCommands`]).
///
/// A struct, not the bare trait objects, so `AppState` and the runtime carry
/// one field that later compile ports can join. `oxy-api-*` surfaces take it
/// from `AppState` (`State<CompileHost>`), so none of them names
/// `oxy-compile-runtime` (domain wave S6).
#[derive(Clone)]
pub struct CompileHost {
    lazy: Arc<dyn LazyCompile>,
    commands: Arc<dyn CompileCommands>,
}

impl CompileHost {
    pub fn new(lazy: Arc<dyn LazyCompile>, commands: Arc<dyn CompileCommands>) -> Self {
        Self { lazy, commands }
    }

    /// Ask for a lazy compile of `workspace_id` (see [`LazyCompile`]).
    pub async fn request_lazy_compile(&self, db: &DatabaseConnection, workspace_id: Uuid) {
        self.lazy.request_lazy_compile(db, workspace_id).await;
    }

    /// The compiles a surface asks for (see [`CompileCommands`]).
    pub fn commands(&self) -> &dyn CompileCommands {
        self.commands.as_ref()
    }
}

impl std::fmt::Debug for CompileHost {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CompileHost").finish_non_exhaustive()
    }
}
