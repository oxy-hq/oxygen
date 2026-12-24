//! Resumes a run paused on the old analytics engine, only while the org's
//! `react_runtime` flag is off: with it off a start still runs that engine, so
//! its question, or the automation it waits on, must be able to continue. With
//! the flag on such a run ends (`react_resume::end_old_run`). Goes with the
//! engine and the flag.

use std::path::Path;

use agentic_analytics::config::AgentConfig;
use agentic_core::human_input::SuspendedRunData;
use agentic_core::llm::ResolvedModelInfo;
use sea_orm::DatabaseConnection;

use crate::{
    ErasedHandle, PipelineBuilder, PipelineError, StartedPipeline, platform, run_llm,
    thread_history,
};

/// The paused run, and what its resume already read.
pub(crate) struct Paused<'a> {
    pub run_id: &'a str,
    pub agent_id: &'a str,
    pub base_dir: &'a Path,
    pub config: AgentConfig,
    pub domain_docs: Option<Vec<String>>,
    pub project_model: Option<ResolvedModelInfo>,
    pub data: SuspendedRunData,
    pub answer: String,
}

impl PipelineBuilder {
    pub(crate) async fn resume_fsm(
        self,
        db: &DatabaseConnection,
        paused: Paused<'_>,
    ) -> Result<StartedPipeline, PipelineError> {
        let config = paused.config;
        let (effective_databases, connectors) =
            platform::fsm_connectors(&*self.platform, &config, paused.base_dir).await;

        // Automation runner.
        //
        // Only injected when the agent's `context:` glob actually
        // resolves to automation files. Without an explicit declaration
        // we don't hand the FSM a SubrunRunner at all — an empty list
        // would cause `OxyAutomationRunner::search()` to fall back to
        // `workspace.list_automation_files()` (every automation in the
        // project), and a misparsed/empty agent would then chain
        // `search_automations` → arbitrary automation → another agent
        // step → another empty agent → recursion. The previous
        // behavior was "always inject and let the runner fall back"
        // — unwound here so an agent only sees automations it asked for.
        // Never on a workspace-preview platform — see the gate.
        let subrun_runner = config
            .resolve_context(paused.base_dir)
            .ok()
            .and_then(|ctx| {
                platform::preview::automation_subrun_runner(&self.platform, ctx.automation_files)
            });

        let history = thread_history::fsm_history(db, self.thread_id).await;

        let params = agentic_analytics::PipelineParams {
            domain_docs: paused.domain_docs,
            config,
            base_dir: paused.base_dir.to_path_buf(),
            agent_id: paused.agent_id.to_string(),
            connectors,
            default_connector: effective_databases.first().cloned(),
            question: self.question,
            history,
            prior_spec_hint: None,
            project_model: paused.project_model,
            timezone: self.platform.timezone(),
            use_extended_thinking: self.thinking_mode.is_extended(),
            subrun_runner,
            metric_tree_runner: self.platform.metric_tree_runner(),
            anomaly_store: self.platform.anomaly_store(),
            workspace_id: self.workspace_id,
            metric_sink: self.platform.metric_sink(),
            human_input: self.human_input.clone(),
            sql_generation_mode: self.analytics_sql_mode,
            // The kernel chat factory (domain R7): this facade wires the
            // adapter, behind the platform's call gate (G3).
            llm: run_llm::shared_factory(&self.platform),
            // Forward the platform's preagg wiring so the analytics
            // Specifying stage can short-circuit to local Parquet.
            preagg: crate::rollup_reads::rollups(self.platform.preagg_context()),
        };

        let handle = agentic_analytics::resume_pipeline(params, paused.data, paused.answer)
            .await
            .map_err(|e| PipelineError::Build(format!("{e}")))?;

        Ok(StartedPipeline {
            run_id: paused.run_id.to_string(),
            source_type: "analytics".to_string(),
            inner: ErasedHandle::Analytics(handle),
            starting_driver: None,
        })
    }
}
