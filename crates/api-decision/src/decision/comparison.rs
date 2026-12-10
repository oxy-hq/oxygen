//! A comparison (design §3, "With and without the dependency"): one decision optimized
//! several times at once, each side holding a different set of levers at live, so each
//! app can show its levers searched alone beside the joint search.
//!
//! Each side is an ordinary `optimize` run tagged with the comparison's id and its side
//! name (`request.comparison`). Every side draws the same scenarios from the same seed and
//! tests its suggestion against the same live baseline on the same holdout scenarios
//! (`S..2S`), so the sides' paired differences against live share their scenarios: the
//! gap between two sides' mean differences is exactly the mean of their paired
//! difference (a mean is linear). Its interval is not reported, since the per-scenario
//! totals are not stored.
//!
//! The first side is the reference, conventionally the joint search (nothing held).

use std::collections::BTreeSet;

use entity::decision_runs;
use sea_orm::sea_query::Expr;
use sea_orm::{ColumnTrait, DatabaseConnection, DbErr, EntityTrait, QueryFilter, QueryOrder};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

use super::payload::{ComparisonTag, Mode};
use super::read::RunView;
use super::start::{StartError, StartRequest, prepare_run, queue_all};

/// The most sides one comparison starts: joint and three single sides.
pub const MAX_SIDES: usize = 4;

/// One side: its name and the levers it holds at live.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Side {
    pub name: String,
    #[serde(default)]
    pub hold: Vec<String>,
}

/// Two to [`MAX_SIDES`] sides, each named once and non-empty.
pub fn check_sides(sides: &[Side]) -> Result<(), String> {
    if sides.len() < 2 || sides.len() > MAX_SIDES {
        return Err(format!(
            "a comparison takes 2 to {MAX_SIDES} sides, got {}",
            sides.len()
        ));
    }
    let mut seen = BTreeSet::new();
    for s in sides {
        if s.name.trim().is_empty() {
            return Err("every side needs a `name`".into());
        }
        if !seen.insert(&s.name) {
            return Err(format!("side `{}` is named twice", s.name));
        }
    }
    Ok(())
}

/// Start every side as its own `optimize` run of `base`'s decision. A side refused (its
/// hold names no parameter) refuses the comparison with nothing queued: every side is
/// checked first, then all are queued in one transaction holding one slot of the in-flight
/// cap, as a backtest series' windows are (DE-13).
pub async fn start(
    ports: &oxy_surface_core::decision_ports::DecisionPorts,
    db: &DatabaseConnection,
    base: StartRequest,
    sides: &[Side],
) -> Result<(Uuid, Vec<(String, Uuid)>), StartError> {
    check_sides(sides).map_err(StartError::BadRequest)?;
    let id = Uuid::new_v4();
    let mut prepared = Vec::with_capacity(sides.len());
    for s in sides {
        let req = StartRequest {
            mode: Mode::Optimize,
            candidates: vec![],
            window: None,
            parameters: None,
            hold: s.hold.clone(),
            comparison: Some(ComparisonTag {
                id,
                side: s.name.clone(),
            }),
            series: None,
            ..base.clone()
        };
        prepared.push(prepare_run(ports.apps.as_ref(), db, req).await?);
    }
    let ids = queue_all(ports.queue.as_ref(), db, prepared).await?;
    let names = sides.iter().map(|s| s.name.clone());
    Ok((id, names.zip(ids).collect()))
}

/// The comparison's runs in this workspace, in the order they were queued, a lost side
/// closed first ([`super::reconcile::closing_lost`]).
pub async fn load(
    db: &DatabaseConnection,
    workspace_id: Uuid,
    id: Uuid,
) -> Result<Vec<decision_runs::Model>, DbErr> {
    let find = || {
        decision_runs::Entity::find()
            .filter(decision_runs::Column::WorkspaceId.eq(workspace_id))
            .filter(Expr::cust_with_values(
                "(request -> 'comparison' ->> 'id') = $1",
                [id.to_string()],
            ))
            .order_by_asc(decision_runs::Column::QueuedAt)
            .all(db)
    };
    super::reconcile::closing_lost(db, workspace_id, find().await?, find).await
}

/// A run's side name, from its request.
pub fn side_of(run: &decision_runs::Model) -> Option<String> {
    (run.request.get("comparison"))
        .and_then(|c| c.get("side"))
        .and_then(Value::as_str)
        .map(str::to_string)
}

/// A side's suggestion against live on the holdout: the per-entity search's when it ran,
/// else the best candidate's. `None` while running, or when withheld from the caller.
fn suggestion_vs_live(view: &RunView) -> Option<&Vec<Value>> {
    let per_entity = (view.sensitivity.as_ref())
        .and_then(|s| s.get("per_entity"))
        .and_then(|p| p.get("vs_baseline"))
        .and_then(Value::as_array);
    per_entity.or_else(|| {
        (view.candidates.iter())
            .find(|c| c.role.as_deref() == Some("top") && c.ordinal == Some(1))
            .and_then(|c| c.vs_baseline.as_ref())
            .and_then(Value::as_array)
    })
}

fn mean_diff(list: &[Value], metric: &str) -> Option<f64> {
    (list.iter())
        .find(|d| d.get("metric").and_then(Value::as_str) == Some(metric))
        .and_then(|d| d.get("mean_diff"))
        .and_then(Value::as_f64)
}

/// Per later side and metric, the first side's mean difference against live minus this
/// side's: what acting on the levers this side held is worth, on the shared holdout. A
/// metric either side lacks (still running, withheld, not tested) is left out.
pub fn gaps(sides: &[(String, &RunView)]) -> Vec<Value> {
    let Some(((reference, first), rest)) = sides
        .split_first()
        .and_then(|(f, rest)| suggestion_vs_live(f.1).map(|list| ((&f.0, list), rest)))
    else {
        return vec![];
    };
    let mut out = vec![];
    for (name, view) in rest {
        let Some(theirs) = suggestion_vs_live(view) else {
            continue;
        };
        for d in first {
            let Some(metric) = d.get("metric").and_then(Value::as_str) else {
                continue;
            };
            if let (Some(a), Some(b)) = (mean_diff(first, metric), mean_diff(theirs, metric)) {
                out.push(json!({
                    "side": name, "against": reference, "metric": metric, "gap": a - b,
                }));
            }
        }
    }
    out
}

#[cfg(test)]
#[path = "comparison_tests.rs"]
mod tests;
