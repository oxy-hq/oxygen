//! The scenario projection, end to end: validate, scope, query, fit.
//!
//! What the IDE handler (`oxy-api-metric-monitoring`) and its customer-app
//! twin (`oxy-api-custom-apps`) both run, so the SDK's curves cannot drift
//! from the canvas's. It lived in `oxy-workspace-runtime`'s `metric_tree_exec`
//! until depth E9c, which moved it here so the runtime no longer reaches into
//! this domain for it.
//!
//! The two things only the platform can do arrive as required parameters,
//! filled by the callers from `oxy-workspace-runtime`:
//! - `scope` turns the request's instance into engine filters. It is the one
//!   instance-scope rule, `metric_tree_exec::baseline_scope_core`, which stays
//!   beside `instance_scope_filters` in the runtime.
//! - `make_executor` builds the warehouse executor from the layer, on the
//!   blocking thread the query runs on. `oxy-server`'s
//!   `WorkspaceMetricExecutors` adapter builds it from Oxy's connector pool.
//!
//! The pure halves (wire shapes, validation, seasonality, the per-view read
//! and the fit) are [`crate::metric_tree_projection`].

use std::collections::HashMap;

use chrono::NaiveDate;
use oxy_airlayer_compat::SemanticLayer;
use oxy_airlayer_compat::engine::metric_tree::MetricTree;
use oxy_airlayer_compat::engine::metric_tree_ops::QueryExecutor;
use oxy_airlayer_compat::engine::query::QueryFilter;
use uuid::Uuid;

use crate::metric_tree_baseline::{
    BASELINE_TIMEOUT, PartialSplitExecutor, baseline_query_deadline, forward_reachable,
};
use crate::metric_tree_projection::{
    MonitorSettings, ProjectionRefusal, ProjectionRequest, ProjectionResponse, SeriesByMeasure,
    parse_monitor_settings, project_one, projection_note, read_series, seasonality_for, validate,
};
use crate::metric_tree_series::build_time_series_query_request;

/// Why a projection produced no answer, in this crate's currency.
///
/// Each surface maps it onto its own envelope: the IDE answers through
/// `MetricTreeError`, the customer-app surface through `{ message, code }`.
/// A test in each pins the status codes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProjectionError {
    /// An unknown lever, or an instance the semantic model cannot scope to.
    NotFound(String),
    /// The request is out of range: a caller error, fixed by changing it.
    BadRequest(String),
    /// The warehouse or the runtime failed: a timeout, a panicked task, or an
    /// executor that could not be built.
    Op(String),
}

impl From<ProjectionRefusal> for ProjectionError {
    fn from(r: ProjectionRefusal) -> Self {
        match r {
            ProjectionRefusal::UnknownMeasure(m) => ProjectionError::NotFound(m),
            ProjectionRefusal::BadRequest(m) => ProjectionError::BadRequest(m),
        }
    }
}

/// A projection, plus whether the warehouse refused any part of it.
///
/// The flag is separate from the response because it is not a fact about the
/// workspace: a caller that caches must not remember a warehouse that happened
/// to be down. The refusals still *ship* — each one is on its own measure, and
/// a panel drawing three working curves must say why the fourth is missing.
pub struct ProjectionOutcome {
    pub response: ProjectionResponse,
    pub query_failed: bool,
}

/// What the projection reads, gathered by the caller.
pub struct ProjectionRun {
    /// The metric tree of `layer` (`oxy_airlayer_compat::metric_tree::build`).
    pub tree: MetricTree,
    pub layer: SemanticLayer,
    pub req: ProjectionRequest,
    /// The workspace's `.monitor.yml` settings ([`monitor_settings_lossy`]).
    pub settings: MonitorSettings,
}

/// The instance-scope rule: the request's `(entity, key)`, if any, as engine
/// filters, or the message for an instance that cannot be scoped.
pub type ScopeFn = fn(&SemanticLayer, Option<(&str, &str)>) -> Result<Vec<QueryFilter>, String>;

/// Builds the warehouse executor for a layer. Called once, on the blocking
/// thread that runs the query; an `Err` is the executor's own failure.
pub type ExecutorFactory =
    Box<dyn FnOnce(&SemanticLayer) -> Result<Box<QueryExecutor>, String> + Send>;

/// The workspace's monitor settings: the monitor entries from `compiled`, and
/// the platform's reading of the file-level `timezone`.
///
/// `compiled` is `ConfigManager::monitor_config()`: compiled row first, so the
/// resolution works on a stateless replica, with the working copy as the
/// fallback for a workspace that has not been promoted yet. The entries are
/// read lossily: a malformed `.monitor.yml` is the scan path's error to
/// report, and must not cost an unrelated projection its curves, so it costs
/// only the granularity-default seasonality.
///
/// `timezone` is required, and is `oxy_workspace_runtime::monitor_timezone`'s
/// lenient reading of the same row: the reader the metric-tree runner buckets
/// explain and scan with. Taking it here rather than from the strict parse is
/// what keeps the projection and the runner in one zone (depth E9b). A file
/// that fails the strict parse still supplies its declared zone.
pub fn monitor_settings_lossy<E: std::fmt::Debug>(
    workspace_id: Uuid,
    compiled: Result<Option<serde_json::Value>, E>,
    timezone: Option<String>,
) -> MonitorSettings {
    let monitors = match compiled {
        Ok(Some(definition)) => match parse_monitor_settings(definition) {
            Ok(settings) => settings.monitors,
            Err(e) => {
                tracing::debug!(
                    target: "metric_monitoring",
                    workspace_id = %workspace_id,
                    error = ?e,
                    "projection: monitor config did not deserialise; falling back to the \
                     granularity-default seasonality"
                );
                Vec::new()
            }
        },
        Ok(None) => Vec::new(),
        Err(e) => {
            tracing::debug!(
                target: "metric_monitoring",
                workspace_id = %workspace_id,
                error = ?e,
                "projection: could not read .monitor.yml; falling back to the \
                 granularity-default seasonality"
            );
            Vec::new()
        }
    };
    MonitorSettings { timezone, monitors }
}

/// Validate, query, fit — the whole projection, independent of which surface
/// asked for it.
pub async fn run_projection(
    run: ProjectionRun,
    scope: ScopeFn,
    make_executor: ExecutorFactory,
) -> Result<ProjectionOutcome, ProjectionError> {
    let ProjectionRun {
        tree,
        layer,
        req,
        settings: MonitorSettings { timezone, monitors },
    } = run;
    validate(&tree, &req)?;
    let instance = req
        .instance
        .as_ref()
        .map(|i| (i.entity.as_str(), i.key.as_str()));
    let filters = scope(&layer, instance).map_err(ProjectionError::NotFound)?;
    let measures = forward_reachable(&tree, &req.roots);

    let query = SeriesQuery {
        req: &req,
        filters,
        measures: &measures,
        timezone,
    };
    let (history, failures) = run_projection_query(layer, query, make_executor).await?;

    // Fitting is CPU work and there is one fit per measure, so it goes off the
    // async runtime and across cores. An MSTL fit is ~5 ms, which is tolerable
    // inline for one measure and is not for twenty on a blocked runtime thread
    // against a 30-second request budget. Independent per measure, so the
    // parallelism is free.
    let fit_inputs: Vec<(String, Vec<(NaiveDate, f64)>, Option<String>, Vec<usize>)> = measures
        .iter()
        .map(|measure| {
            (
                measure.clone(),
                history.get(measure).cloned().unwrap_or_default(),
                failures.get(measure).cloned(),
                seasonality_for(&req, &monitors, measure),
            )
        })
        .collect();
    let granularity = req.granularity;
    let horizon = req.horizon;
    let series = tokio::task::spawn_blocking(move || {
        use rayon::prelude::*;
        fit_inputs
            .into_par_iter()
            .map(|(measure, series, failure, seasonality)| {
                project_one(
                    &measure,
                    &series,
                    failure.as_deref(),
                    granularity,
                    horizon,
                    seasonality,
                )
            })
            .collect::<Vec<_>>()
    })
    .await
    .map_err(|e| ProjectionError::BadRequest(format!("projection fit panicked: {e}")))?;

    Ok(ProjectionOutcome {
        query_failed: !failures.is_empty(),
        response: ProjectionResponse {
            granularity: req.granularity.airlayer_str().to_string(),
            resolved_period: req.period,
            horizon: req.horizon,
            series,
            projection_note: projection_note(&history, &failures, &measures),
        },
    })
}

/// The bucketed query's inputs, grouped so its runner stays narrow.
struct SeriesQuery<'a> {
    req: &'a ProjectionRequest,
    filters: Vec<QueryFilter>,
    measures: &'a [String],
    timezone: Option<String>,
}

/// Build the executor and run the bucketed query, off the async runtime.
///
/// Mirrors the baseline's `run_baseline_query`, including the split-retry
/// wrapper: this request carries a time dimension, so a tree mixing additive
/// and non-additive measures from one view hits the same fan-out refusal the
/// baseline does, and for the same reason must be retried as unmixed halves
/// rather than surfaced.
///
/// Returns the series it got and, separately, the measures it could not fetch
/// and why. Two maps rather than one result, because a projection is a panel of
/// independent curves: one measure the warehouse refuses must cost that
/// measure its curve and nothing else.
async fn run_projection_query(
    layer: SemanticLayer,
    query: SeriesQuery<'_>,
    make_executor: ExecutorFactory,
) -> Result<(SeriesByMeasure, HashMap<String, String>), ProjectionError> {
    let SeriesQuery {
        req,
        filters,
        measures,
        timezone,
    } = query;
    let granularity = req.granularity.airlayer_str().to_string();
    let (request, trim) = build_time_series_query_request(
        measures,
        &req.time_dimension,
        &granularity,
        filters,
        &req.period,
        timezone,
    );
    let dim_alias = format!("{}.{granularity}", req.time_dimension).replace('.', "__");
    let measures = measures.to_vec();

    tokio::time::timeout(
        BASELINE_TIMEOUT,
        tokio::task::spawn_blocking(move || {
            let executor = make_executor(&layer)?;
            // ONE deadline shared by the batched query, the split's groups and
            // `read_series`'s own per-view retries — see
            // `PartialSplitExecutor::out_of_budget`. Taken from
            // `baseline_query_deadline` rather than recomputed here, so the
            // two surfaces cannot drift the moment either is tuned.
            let deadline = baseline_query_deadline();
            let executor = PartialSplitExecutor::new(layer, executor, deadline);
            Ok(read_series(
                &executor, &request, &measures, &dim_alias, trim,
            ))
        }),
    )
    .await
    .map_err(|_| {
        ProjectionError::Op(format!(
            "projection timed out after {}s — consider a shorter period or a coarser granularity",
            BASELINE_TIMEOUT.as_secs()
        ))
    })?
    .map_err(|e| ProjectionError::Op(format!("projection task panicked: {e}")))?
    .map_err(ProjectionError::Op)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refusals_keep_their_class() {
        assert_eq!(
            ProjectionError::from(ProjectionRefusal::UnknownMeasure("m".into())),
            ProjectionError::NotFound("m".into())
        );
        assert_eq!(
            ProjectionError::from(ProjectionRefusal::BadRequest("b".into())),
            ProjectionError::BadRequest("b".into())
        );
    }

    #[test]
    fn missing_or_unreadable_settings_have_no_entries() {
        let ws = Uuid::nil();
        assert!(
            monitor_settings_lossy::<String>(ws, Ok(None), None)
                .monitors
                .is_empty()
        );
        assert!(
            monitor_settings_lossy(ws, Err("io".to_string()), None)
                .monitors
                .is_empty()
        );
        let bad = monitor_settings_lossy::<String>(
            ws,
            Ok(Some(
                serde_json::json!({ "timezone": ["not", "a", "string"] }),
            )),
            None,
        );
        assert!(bad.timezone.is_none() && bad.monitors.is_empty());
    }

    #[test]
    fn the_timezone_is_the_one_passed_in() {
        // A file the strict parse refuses (an unknown key) keeps the zone the
        // platform read; only its entries are lost.
        let s = monitor_settings_lossy::<String>(
            Uuid::nil(),
            Ok(Some(
                serde_json::json!({ "timezone": "Europe/Amsterdam", "not_a_key": 1 }),
            )),
            Some("Europe/Amsterdam".to_string()),
        );
        assert_eq!(s.timezone.as_deref(), Some("Europe/Amsterdam"));
        assert!(s.monitors.is_empty());
    }
}
