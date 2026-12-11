//! `ProjectFunctionHost`'s decision ops, out of `host.rs`: `ctx.math` (`math_op`) and the
//! read-only host a decision model's loaders get.

use super::{HostError, HostOp, ProjectFunctionHost, math_op};
use oxy_custom_apps_runtime::function_host::MathHost;

impl ProjectFunctionHost {
    /// This host, sending only reads to the app's OLTP store in every
    /// environment, production included: a decision model's loaders
    /// (`decision::app_host`, review I2).
    pub(crate) fn reading_only(mut self) -> Self {
        self.reads_only = true;
        self
    }

    /// `ctx.math.{simulate,optimize,run}` — the app's decision runs
    /// (`host/math_op`). The capability gate is the broker's; the app, the
    /// workspace and the org are the host's, never the function's.
    pub(super) async fn serve_math(
        &self,
        op: String,
        payload: serde_json::Value,
    ) -> Result<serde_json::Value, HostError> {
        let scope = math_op::MathScope {
            workspace_id: self.project_id,
            org_id: self.org_id,
            app_slug: self.identity.app_slug.clone(),
            environment: math_op::run_environment(self.policy.environment()),
        };
        // A production-admitted run found reading a branch (a context at a
        // `staging` revision) must not start a production run, as for Airway
        // (previews S9, I9); a pin in scope the broker already refused.
        let start = match op.as_str() {
            "simulate" => Some((HostOp::MathSimulate, "RUN")),
            "optimize" => Some((HostOp::MathOptimize, "RUN")),
            "setLiveParameters" => Some((HostOp::MathSetLiveParameters, "WRITE")),
            _ => None,
        };
        if let Some((start, verb)) = start {
            let revision = self.proj_ctx.workspace().revision_id();
            let pin = self.policy.semantic_pin();
            if let Some(reason) =
                super::super::staged_invocation::staged_reason(&self.db, pin, revision).await
            {
                (self.admit_on_branch(start, ("math", "", verb, ""), &reason)).await?;
            }
        }
        math_op::serve(self.proj_ctx.as_ref(), &self.db, &scope, &op, payload).await
    }
}

#[async_trait::async_trait]
impl MathHost for ProjectFunctionHost {
    async fn math(
        &self,
        op: String,
        payload: serde_json::Value,
    ) -> Result<serde_json::Value, HostError> {
        self.serve_math(op, payload).await
    }
}
