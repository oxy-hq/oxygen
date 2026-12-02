//! Database helpers for the agentic HTTP module.
//!
//! Pure re-exports from `agentic_runtime::crud` (domain-agnostic). The
//! analytics run records (`analytics_run_extensions`) are read and written
//! through the analytics driver port (`agentic_runtime::drivers::AnalyticsRuns`)
//! since depth agentic-4 B5, so nothing here names `agentic-pipeline`.

pub use agentic_runtime::crud::{
    AirwayTableSummary, AutomationStepSummary, EventRow, LlmTokenSummary, LlmTokenSummaryByRun,
    QueueStats, QueueTaskRow, ScheduleDurationBaseline, TimedEventRow, ToolExchangeRow,
    airway_table_summary_for_run, automation_step_summary_for_run, batch_insert_events,
    cleanup_stale_runs, delete_events_from_seq, fetch_duration_baselines, get_all_events,
    get_all_events_for_runs, get_effective_run_state, get_events_after, get_max_seq,
    get_outcomes_for_parent, get_queue_stats, get_run, get_run_by_thread, get_runs_by_thread,
    get_suspension, get_thread_history_with_events, insert_event, list_active_runs,
    list_recent_runs, list_runs_filtered, llm_usage_for_run, llm_usage_for_runs, load_task_tree,
    load_task_tree_in_workspace, runs_in_workspace, transition_run, update_run_failed,
    update_run_running, update_run_suspended, update_run_terminal_from_events, upsert_suspension,
    user_facing_status,
};
