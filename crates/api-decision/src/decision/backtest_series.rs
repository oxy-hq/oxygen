//! A backtest series: one decision replayed over consecutive past windows, each window an
//! ordinary `backtest` run tagged with the series' id and its index (`request.series`), and
//! the windows' reports pooled when read. A replay is at most one horizon long (ruling
//! B11), so this is how a model is checked over a season rather than a week.
//!
//! The series counts once against the workspace's in-flight cap, however many windows it
//! has ([`super::start::count_in_flight`]): its windows are one request, and the cap is
//! there to keep one workspace from crowding the fleet with requests, not with windows.
//! A series is bounded by [`MAX_WINDOWS`] instead.

use std::collections::BTreeMap;

use chrono::Duration;
use entity::decision_runs;
use oxy_decision_wire::window::DecisionWindow;
use sea_orm::sea_query::Expr;
use sea_orm::{
    ColumnTrait, Condition, DatabaseConnection, DbErr, EntityTrait, QueryFilter, QueryOrder,
};
use serde_json::{Value, json};
use uuid::Uuid;

use super::backtest::compare::error_pct;
use super::payload::{Mode, SeriesTag};
use super::read::RunView;
use super::start::{StartError, StartRequest, prepare_run, queue_all};

/// The most windows one series replays: a year of weeks.
pub const MAX_WINDOWS: usize = 52;

/// `every` as a duration: a whole number of hours (`h`), days (`d`) or weeks (`w`).
fn step(every: &str) -> Result<Duration, String> {
    let bad = || {
        format!(
            "`every` is `{every}`; give a whole number of hours, days or weeks (`168h`, `7d`, `1w`)"
        )
    };
    let every = every.trim();
    let (n, unit) = every.split_at(every.len().saturating_sub(1));
    let n: i64 = n.parse().ok().filter(|n| *n > 0).ok_or_else(bad)?;
    // `try_*`: a count past what a duration holds is refused, never a panic (review F16).
    match unit {
        "h" => Duration::try_hours(n),
        "d" => Duration::try_days(n),
        "w" => Duration::try_weeks(n),
        _ => None,
    }
    .ok_or_else(bad)
}

/// `span` cut into back-to-back windows of `every`, the last cut at `span.end`. Each one is
/// checked as a window when its run starts (in the past, at most one horizon long).
pub fn windows(span: &DecisionWindow, every: &str) -> Result<Vec<DecisionWindow>, String> {
    let (start, end) = span.parse()?;
    let every = step(every)?;
    let count = (end - start).num_seconds().div_euclid(every.num_seconds())
        + i64::from((end - start).num_seconds() % every.num_seconds() != 0);
    if count as usize > MAX_WINDOWS {
        return Err(format!(
            "the span cut every {} hours is {count} windows; a series takes at most \
             {MAX_WINDOWS}. Widen `every` or shorten the span.",
            every.num_hours()
        ));
    }
    let fmt = |t: chrono::NaiveDateTime| t.format("%Y-%m-%dT%H:%M:%S").to_string();
    Ok((0..count as i32)
        .map(|k| {
            // `count` windows of `every` fit before `end`, so `from` is in range; `from +
            // every` may pass the last date there is, and is then cut at `end` (review F16).
            let from = start + every * k;
            let to = from.checked_add_signed(every).map_or(end, |t| t.min(end));
            DecisionWindow {
                start: fmt(from),
                end: fmt(to),
            }
        })
        .collect())
}

/// Start one `backtest` run of `base`'s decision per window of `span` cut every `every`. A
/// window refused (outside the history, longer than the horizon) refuses the series with
/// nothing queued: every window is checked before the first is queued (review F15).
pub async fn start(
    ports: &oxy_surface_core::decision_ports::DecisionPorts,
    db: &DatabaseConnection,
    base: StartRequest,
    span: &DecisionWindow,
    every: &str,
) -> Result<(Uuid, Vec<(DecisionWindow, Uuid)>), StartError> {
    let windows = windows(span, every).map_err(StartError::BadRequest)?;
    let id = Uuid::new_v4();
    let mut prepared = Vec::with_capacity(windows.len());
    for (index, window) in windows.into_iter().enumerate() {
        let req = StartRequest {
            mode: Mode::Backtest,
            window: Some(window.clone()),
            hold: vec![],
            comparison: None,
            series: Some(SeriesTag { id, index }),
            ..base.clone()
        };
        let run = prepare_run(ports.apps.as_ref(), db, req)
            .await
            .map_err(|e| match e {
                StartError::BadRequest(why) => StartError::BadRequest(format!(
                    "window {} to {}: {why}",
                    window.start, window.end
                )),
                e => e,
            })?;
        prepared.push((window, run));
    }
    let (windows, runs): (Vec<_>, Vec<_>) = prepared.into_iter().unzip();
    let ids = queue_all(ports.queue.as_ref(), db, runs).await?;
    Ok((id, windows.into_iter().zip(ids).collect()))
}

/// The series' runs in this workspace, window by window: by the indexed `series_id`, and
/// on a window an earlier deploy queued (no `series_id`) by its request, read only on those
/// rows (`idx_decision_runs_series_unstamped`; review F17). A lost window is closed first
/// ([`super::reconcile::closing_lost`]).
pub async fn load(
    db: &DatabaseConnection,
    workspace_id: Uuid,
    id: Uuid,
) -> Result<Vec<decision_runs::Model>, DbErr> {
    let find = || async move {
        let unstamped = Condition::all()
            .add(decision_runs::Column::SeriesId.is_null())
            .add(Expr::cust("jsonb_typeof(request -> 'series') = 'object'"))
            .add(Expr::cust_with_values(
                "(request -> 'series' ->> 'id') = $1",
                [id.to_string()],
            ));
        let mut runs = decision_runs::Entity::find()
            .filter(decision_runs::Column::WorkspaceId.eq(workspace_id))
            .filter(
                Condition::any()
                    .add(decision_runs::Column::SeriesId.eq(id))
                    .add(unstamped),
            )
            .order_by_asc(decision_runs::Column::QueuedAt)
            .all(db)
            .await?;
        runs.sort_by_key(index_of);
        Ok(runs)
    };
    super::reconcile::closing_lost(db, workspace_id, find().await?, find).await
}

fn index_of(run: &decision_runs::Model) -> u64 {
    (run.request.get("series"))
        .and_then(|s| s.get("index"))
        .and_then(Value::as_u64)
        .unwrap_or(u64::MAX)
}

fn rows<'a>(report: &'a Value, key: &str) -> impl Iterator<Item = &'a Value> {
    report
        .get(key)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
}

fn num(v: &Value, key: &str) -> f64 {
    v.get(key).and_then(Value::as_f64).unwrap_or(0.0)
}

fn text(v: &Value, key: &str) -> String {
    v.get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

/// `(simulated, actual)` summed, per key.
type Sums<K> = BTreeMap<K, (f64, f64)>;

fn add<K: Ord>(sums: &mut Sums<K>, key: K, row: &Value) {
    let s = sums.entry(key).or_default();
    (s.0, s.1) = (s.0 + num(row, "simulated"), s.1 + num(row, "actual"));
}

/// The windows' reports pooled: per output and per entity, simulated and actual summed over
/// the windows that reported, with the pooled error; per output, the mean of each window's
/// absolute error, which a pooled total hides when windows err in opposite directions; per
/// candidate and output, the paired difference summed over the windows that scored it. A
/// window still running, failed, or withheld from the caller adds nothing.
pub fn pool(views: &[&RunView]) -> Value {
    let reports: Vec<&Value> = views.iter().filter_map(|v| v.backtest.as_ref()).collect();
    let mut pooled = Pooled::default();
    for report in &reports {
        pooled.add(report);
    }
    pooled.into_json(reports.len())
}

/// The windows' reports summed so far.
#[derive(Default)]
struct Pooled {
    total: Sums<String>,
    per_entity: Sums<(String, String)>,
    window_errors: BTreeMap<String, Vec<f64>>,
    counterfactual: BTreeMap<(u64, String), (f64, u64)>,
}

impl Pooled {
    fn add(&mut self, report: &Value) {
        for row in rows(report, "total") {
            add(&mut self.total, text(row, "output"), row);
            if let Some(e) = row.get("error_pct").and_then(Value::as_f64) {
                (self.window_errors.entry(text(row, "output")))
                    .or_default()
                    .push(e.abs());
            }
        }
        for row in rows(report, "per_entity") {
            let key = (text(row, "entity"), text(row, "output"));
            add(&mut self.per_entity, key, row);
        }
        for c in rows(report, "counterfactual") {
            let candidate = c.get("candidate").and_then(Value::as_u64).unwrap_or(0);
            for row in rows(c, "total") {
                let d = (self.counterfactual.entry((candidate, text(row, "output")))).or_default();
                (d.0, d.1) = (d.0 + num(row, "diff"), d.1 + 1);
            }
        }
    }

    fn into_json(self, windows_reported: usize) -> Value {
        let Pooled {
            total,
            per_entity,
            window_errors,
            counterfactual,
        } = self;
        pooled_json(
            windows_reported,
            (total, per_entity),
            &window_errors,
            counterfactual,
        )
    }
}

fn pooled_json(
    windows_reported: usize,
    (total, per_entity): (Sums<String>, Sums<(String, String)>),
    window_errors: &BTreeMap<String, Vec<f64>>,
    counterfactual: BTreeMap<(u64, String), (f64, u64)>,
) -> Value {
    let total: Vec<Value> = (total.into_iter())
        .map(|(output, (s, a))| {
            let errs = window_errors.get(&output);
            let mean = errs.map(|e| e.iter().sum::<f64>() / e.len() as f64);
            json!({ "output": output, "simulated": s, "actual": a, "error_pct": error_pct(s, a),
                    "mean_abs_window_error_pct": mean })
        })
        .collect();
    let per_entity: Vec<Value> = (per_entity.into_iter())
        .map(|((entity, output), (s, a))| {
            json!({ "entity": entity, "output": output, "simulated": s, "actual": a,
                    "error_pct": error_pct(s, a) })
        })
        .collect();
    let counterfactual: Vec<Value> = (counterfactual.into_iter())
        .map(|((candidate, output), (diff, windows))| {
            json!({ "candidate": candidate, "output": output, "diff": diff, "windows": windows })
        })
        .collect();
    json!({
        "windows_reported": windows_reported,
        "total": total,
        "per_entity": per_entity,
        "counterfactual": counterfactual,
    })
}

#[cfg(test)]
#[path = "backtest_series_tests.rs"]
mod tests;
