//! The host ports a workspace runtime context carries, as one required value.
//!
//! The runtime sits below the crates that implement these ports (today the
//! compile runtime's lazy compile, depth E3), so it names each through a port
//! and the composition root, `oxy-server`, hands it the implementations. The
//! API crates take theirs from `AppState` (`compile_host`) and pass it in; the
//! runtime itself never reads `AppState` for it.
//!
//! One struct so a port that joins later is a field here and an argument of
//! [`RuntimeHost::new`], not a new parameter on every context constructor.
//! There is no `Default` and no no-op constructor: a missing wire is a compile
//! error.

/// Re-exported so a surface that hands a reader the compile ports names them
/// through the runtime, without its own `oxy-compile` dependency.
pub use oxy_compile::CompileHost;

/// What a [`crate::project_ctx::OxyProjectContext`] and the runtime's
/// free-standing readers need from the host.
#[derive(Clone, Debug)]
pub struct RuntimeHost {
    compile: CompileHost,
}

impl RuntimeHost {
    pub fn new(compile: CompileHost) -> Self {
        Self { compile }
    }

    /// The compile ports: how a reader that found nothing compiled asks for a
    /// lazy compile.
    pub fn compile(&self) -> &CompileHost {
        &self.compile
    }

    /// Ask for a lazy compile of `workspace_id` ([`CompileHost`]).
    pub async fn request_lazy_compile(
        &self,
        db: &sea_orm::DatabaseConnection,
        workspace_id: uuid::Uuid,
    ) {
        self.compile.request_lazy_compile(db, workspace_id).await;
    }
}
