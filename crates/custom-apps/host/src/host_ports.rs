//! [`HostPorts`]: the ports every function host carries.

use std::sync::Arc;

use sea_orm::DatabaseConnection;
use uuid::Uuid;

/// The ports a function host reaches beyond its invocation, each the one
/// adapter `oxy-server` wires. They travel together from the composition
/// root to every host: a route call's, a queued run's, a callee's and a
/// decision module's.
#[derive(Clone)]
pub struct HostPorts {
    /// Where the custom-app usage facts are read back from
    /// (`ctx.platform.facts`' page views, domain CA8).
    pub usage_sink: Arc<dyn oxy_custom_apps::usage_airhouse::UsageSink>,
    /// App events: a publish's relay, a table write's nudge and
    /// `ctx.tables.changes` (custom-apps split C5-prep).
    pub app_events: Arc<dyn oxy_custom_apps_data::ports::AppEventsHost>,
    /// Where a sandbox's own OLTP branch is read from (C6-prep).
    pub env_homes: Arc<dyn oxy_custom_apps_runtime::env_policy::EnvBranchHomes>,
    /// Notifications: `ctx.notify`'s send and an app's audience
    /// (`oxy_notifications_contracts::app::AppNotifications`).
    pub notifications:
        Arc<dyn oxy_notifications_contracts::app::AppNotifications<DatabaseConnection>>,
    /// The workspace's registered QuickBooks sandbox companies, which a
    /// provider-sandbox `ctx.fetch` may reach ([`SandboxCompanies`]).
    pub sandbox_companies: Arc<dyn SandboxCompanies>,
    /// The workspace's own model, for `ctx.llm.complete` ([`FunctionLlm`]).
    pub llm: Arc<dyn FunctionLlm>,
    /// The call gate every model call passes, for `ctx.llm.complete`
    /// ([`LlmCallGates`]).
    pub llm_gates: Arc<dyn LlmCallGates>,
}

/// The model-call gate (`agentic_core::llm::LlmCallGate`) over a host's own
/// database handle. The gate's port names no database library, and a host is
/// handed its connection per invocation, so `oxy-server` wires this and the
/// host asks it for the gate over the connection it holds.
pub trait LlmCallGates: Send + Sync {
    fn over(&self, db: &DatabaseConnection) -> Arc<dyn agentic_core::llm::LlmCallGate>;
}

/// Model calls on a workspace's own model, made by the platform: the
/// functions host names no model client, `oxy-server` implements this.
#[async_trait::async_trait]
pub trait FunctionLlm: Send + Sync {
    /// Get ready to call `workspace_id`'s model. The host opens one session
    /// per invocation, on the first call that reaches the port, and reuses it,
    /// so what is costly to build is built once.
    async fn open(
        &self,
        db: &DatabaseConnection,
        workspace_id: Uuid,
    ) -> Result<Arc<dyn LlmSession>, LlmFailure>;
}

/// One invocation's way to the workspace's model, from [`FunctionLlm::open`].
#[async_trait::async_trait]
pub trait LlmSession: Send + Sync {
    /// Ask the model once. The prompt and the answer are the caller's data:
    /// an implementation records neither.
    async fn complete(&self, call: LlmCall) -> Result<LlmAnswer, LlmFailure>;
}

/// What one `ctx.llm.complete` asks, already validated by the host.
pub struct LlmCall {
    /// A model name from the workspace's config; `None` is its default model.
    pub model: Option<String>,
    pub system: String,
    /// The text blocks joined with a blank line between them.
    pub text: String,
    pub schema: Option<serde_json::Value>,
    pub max_tokens: u32,
    /// Who called, for the inference span.
    pub agent_name: String,
}

/// What the model answered, and what it cost in tokens.
pub struct LlmAnswer {
    pub text: String,
    pub model: String,
    pub stop_reason: &'static str,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
}

/// Why a call has no answer.
pub enum LlmFailure {
    /// The workspace has no such model. The words are safe to show.
    ModelNotFound(String),
    /// The platform could not get to the model just now (the workspace's
    /// context would not build): its fault, not the caller's.
    Unavailable,
    /// The call failed; `class` is the inference span's error class.
    Failed { class: &'static str },
}

/// The QuickBooks sandbox companies a workspace has registered, by realm id:
/// the only companies a provider-sandbox `ctx.fetch` outside production may
/// reach. The registry is the previews domain's, so `oxy-server` implements
/// this over it and the functions surface names no previews code.
#[async_trait::async_trait]
pub trait SandboxCompanies: Send + Sync {
    /// The realm ids `workspace_id` has registered a sandbox for, read from
    /// `db`. `Err` is the read that failed, as text: the caller logs it and
    /// holds the call, so it is never a credential.
    async fn registered(
        &self,
        db: &DatabaseConnection,
        workspace_id: Uuid,
    ) -> Result<Vec<String>, String>;
}
