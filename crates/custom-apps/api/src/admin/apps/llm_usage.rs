//! A custom app's model calls, for its console: what its functions asked of
//! the workspace's model with `ctx.llm.complete`, and the switch that stops
//! them.
//!
//! `GET /api/customer-apps/{id}/llm-usage?days=30` rolls the app's
//! `app_llm_usage_daily` rows up by function, model and day. Counts and names
//! only: the table never held a prompt or an answer. `PUT
//! /api/customer-apps/{id}/llm-access` sets `apps.llm_paused`, which the host
//! reads on every call.
//!
//! Both sit behind the console nest's staff layers and read or write Oxy's
//! Postgres alone (FleetOk). The PUT refuses a sandbox agent token
//! ([`RefuseSandboxAgent`]) and a publish token, as the promotion rule does,
//! writes one audit row, `app.llm_access_changed`, with the value before and
//! after, and writes nothing when the value is unchanged.

use std::collections::BTreeMap;

use axum::extract::{Path, Query};
use axum::http::StatusCode;
use axum::{Extension, Json};
use chrono::{DateTime, Duration, NaiveDate, SecondsFormat, Utc};
use entity::prelude::{AppLlmUsageDaily, Apps};
use entity::{app_llm_usage_daily, apps};
use oxy_authn::types::AppPublishTokenAuth;
use oxy_platform::db::establish_connection;
use oxy_shared::llm_usage::price;
use oxy_surface_core::agent_refusal::RefuseSandboxAgent;
use oxy_surface_core::audit::{self, AuditEntry, RequestActor};
use sea_orm::{
    ActiveModelTrait, ActiveValue, ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use super::dto::ApiErr;
use super::ops::{api_err, internal};

/// The audit action of a change to the switch.
pub const ACCESS_CHANGED: &str = "app.llm_access_changed";

const DEFAULT_DAYS: u32 = 30;
const MAX_DAYS: u32 = 90;

#[derive(Debug, Deserialize)]
pub struct UsageQuery {
    pub days: Option<u32>,
}

#[derive(Debug, Deserialize)]
pub struct AccessRequest {
    pub paused: bool,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct AccessResponse {
    pub paused: bool,
}

/// One stored row, as the roll-up reads it.
#[derive(Clone, Debug)]
pub struct UsageRow {
    pub function_name: String,
    pub environment: String,
    pub model: String,
    pub day: NaiveDate,
    pub calls: i64,
    pub failed_calls: i64,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cache_read_tokens: i64,
    pub cache_write_tokens: i64,
    pub last_called_at: DateTime<Utc>,
}

impl From<app_llm_usage_daily::Model> for UsageRow {
    fn from(m: app_llm_usage_daily::Model) -> Self {
        Self {
            function_name: m.function_name,
            environment: m.environment,
            model: m.model,
            day: m.day,
            calls: m.calls,
            failed_calls: m.failed_calls,
            input_tokens: m.input_tokens,
            output_tokens: m.output_tokens,
            cache_read_tokens: m.cache_read_tokens,
            cache_write_tokens: m.cache_write_tokens,
            last_called_at: m.last_called_at.with_timezone(&Utc),
        }
    }
}

#[derive(Debug, Serialize, PartialEq)]
pub struct Total {
    pub calls: i64,
    pub failed_calls: i64,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cache_read_tokens: i64,
    pub cache_write_tokens: i64,
    pub cost_usd: Option<f64>,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct ByFunction {
    pub function_name: String,
    pub environment: String,
    pub calls: i64,
    pub failed_calls: i64,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cost_usd: Option<f64>,
    /// RFC 3339, UTC.
    pub last_called_at: String,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct ByModel {
    pub model: String,
    pub calls: i64,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cost_usd: Option<f64>,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct ByDay {
    pub day: String,
    pub calls: i64,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cost_usd: Option<f64>,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct LlmUsageResponse {
    pub days: u32,
    pub paused: bool,
    pub total: Total,
    pub by_function: Vec<ByFunction>,
    pub by_model: Vec<ByModel>,
    pub by_day: Vec<ByDay>,
}

/// A running dollar sum: unknown as soon as one priced row is.
#[derive(Clone, Copy)]
struct Cost(Option<f64>);

impl Cost {
    const ZERO: Self = Self(Some(0.0));

    fn add(&mut self, other: Option<f64>) {
        self.0 = self.0.zip(other).map(|(a, b)| a + b);
    }
}

/// What one row cost. A row with no tokens (a call that failed) cost nothing,
/// whatever its model is called: only tokens an unknown model spent are
/// unknown.
fn row_cost(row: &UsageRow) -> Option<f64> {
    let tokens =
        row.input_tokens + row.output_tokens + row.cache_read_tokens + row.cache_write_tokens;
    if tokens == 0 {
        return Some(0.0);
    }
    price(
        &Some(row.model.clone()),
        row.input_tokens,
        row.output_tokens,
        row.cache_write_tokens,
        row.cache_read_tokens,
    )
}

/// The sums every grouping shares.
#[derive(Clone, Copy)]
struct Sums {
    calls: i64,
    failed: i64,
    input: i64,
    output: i64,
    cache_read: i64,
    cache_write: i64,
    cost: Cost,
}

impl Sums {
    const ZERO: Self = Self {
        calls: 0,
        failed: 0,
        input: 0,
        output: 0,
        cache_read: 0,
        cache_write: 0,
        cost: Cost::ZERO,
    };

    fn add(&mut self, row: &UsageRow) {
        self.calls += row.calls;
        self.failed += row.failed_calls;
        self.input += row.input_tokens;
        self.output += row.output_tokens;
        self.cache_read += row.cache_read_tokens;
        self.cache_write += row.cache_write_tokens;
        self.cost.add(row_cost(row));
    }
}

/// Sums of `rows` grouped by `key`, in key order.
fn group<K: Ord>(
    rows: &[UsageRow],
    key: impl Fn(&UsageRow) -> K,
) -> BTreeMap<K, (Sums, DateTime<Utc>)> {
    let mut groups: BTreeMap<K, (Sums, DateTime<Utc>)> = BTreeMap::new();
    for row in rows {
        let entry = groups
            .entry(key(row))
            .or_insert((Sums::ZERO, DateTime::<Utc>::MIN_UTC));
        entry.0.add(row);
        entry.1 = entry.1.max(row.last_called_at);
    }
    groups
}

/// The response for `rows`: totals, then the three groupings. `by_function`
/// and `by_model` come most-called first (the console shows them as sent),
/// `by_day` oldest first and only for days that have rows.
pub fn roll_up(rows: Vec<UsageRow>, paused: bool, days: u32) -> LlmUsageResponse {
    let mut all = Sums::ZERO;
    rows.iter().for_each(|row| all.add(row));
    let total = Total {
        calls: all.calls,
        failed_calls: all.failed,
        input_tokens: all.input,
        output_tokens: all.output,
        cache_read_tokens: all.cache_read,
        cache_write_tokens: all.cache_write,
        cost_usd: all.cost.0,
    };
    let mut by_function: Vec<ByFunction> =
        group(&rows, |r| (r.function_name.clone(), r.environment.clone()))
            .into_iter()
            .map(|((function_name, environment), (s, last))| ByFunction {
                function_name,
                environment,
                calls: s.calls,
                failed_calls: s.failed,
                input_tokens: s.input,
                output_tokens: s.output,
                cost_usd: s.cost.0,
                last_called_at: last.to_rfc3339_opts(SecondsFormat::Secs, true),
            })
            .collect();
    by_function.sort_by_key(|f| std::cmp::Reverse(f.calls));
    let mut by_model: Vec<ByModel> = group(&rows, |r| r.model.clone())
        .into_iter()
        .map(|(model, (s, _))| ByModel {
            model,
            calls: s.calls,
            input_tokens: s.input,
            output_tokens: s.output,
            cost_usd: s.cost.0,
        })
        .collect();
    by_model.sort_by_key(|m| std::cmp::Reverse(m.calls));
    let by_day = group(&rows, |r| r.day)
        .into_iter()
        .map(|(day, (s, _))| ByDay {
            day: day.to_string(),
            calls: s.calls,
            input_tokens: s.input,
            output_tokens: s.output,
            cost_usd: s.cost.0,
        })
        .collect();
    LlmUsageResponse {
        days,
        paused,
        total,
        by_function,
        by_model,
        by_day,
    }
}

/// The first UTC day `days` days ending `today` cover.
fn first_day(today: NaiveDate, days: u32) -> NaiveDate {
    today - Duration::days(i64::from(days) - 1)
}

async fn app_of(db: &DatabaseConnection, id: Uuid) -> Result<apps::Model, ApiErr> {
    Apps::find_by_id(id)
        .one(db)
        .await
        .map_err(internal)?
        .ok_or_else(|| api_err(StatusCode::NOT_FOUND, "App not found."))
}

/// `GET /api/customer-apps/{id}/llm-usage?days=30`.
pub async fn get_llm_usage(
    Path(id): Path<Uuid>,
    Query(q): Query<UsageQuery>,
) -> Result<Json<LlmUsageResponse>, ApiErr> {
    let days = q.days.unwrap_or(DEFAULT_DAYS);
    if !(1..=MAX_DAYS).contains(&days) {
        return Err(api_err(
            StatusCode::BAD_REQUEST,
            format!("`days` must be from 1 to {MAX_DAYS}."),
        ));
    }
    let db = establish_connection().await.map_err(internal)?;
    let app = app_of(&db, id).await?;
    let since = first_day(Utc::now().date_naive(), days);
    let rows = AppLlmUsageDaily::find()
        .filter(app_llm_usage_daily::Column::AppId.eq(id))
        .filter(app_llm_usage_daily::Column::Day.gte(since))
        .all(&db)
        .await
        .map_err(internal)?;
    let rows = rows.into_iter().map(UsageRow::from).collect();
    Ok(Json(roll_up(rows, app.llm_paused, days)))
}

/// `PUT /api/customer-apps/{id}/llm-access`: the switch as it now is.
pub async fn set_llm_access(
    _: RefuseSandboxAgent,
    actor: RequestActor,
    marker: Option<Extension<AppPublishTokenAuth>>,
    Path(id): Path<Uuid>,
    Json(req): Json<AccessRequest>,
) -> Result<Json<AccessResponse>, ApiErr> {
    if marker.is_some() {
        return Err(api_err(
            StatusCode::FORBIDDEN,
            "a publish token cannot pause or resume model calls: sign in as a person",
        ));
    }
    let db = establish_connection().await.map_err(internal)?;
    let paused = set_paused(&db, &actor, id, req.paused).await?;
    Ok(Json(AccessResponse { paused }))
}

/// Set the switch to `paused` and audit the change; nothing when it already
/// is.
async fn set_paused(
    db: &DatabaseConnection,
    actor: &RequestActor,
    id: Uuid,
    paused: bool,
) -> Result<bool, ApiErr> {
    let app = app_of(db, id).await?;
    let before = app.llm_paused;
    if before == paused {
        return Ok(paused);
    }
    let (org_id, label) = (app.org_id, format!("{} ({})", app.name, app.slug));
    let mut active: apps::ActiveModel = app.into();
    active.llm_paused = ActiveValue::Set(paused);
    active.updated_at = ActiveValue::Set(Utc::now().fixed_offset());
    active.update(db).await.map_err(|e| {
        tracing::error!("llm switch of app {id} not saved: {e}");
        internal(e)
    })?;
    crate::custom_apps_cache::invalidate_app_resolution_cache_for_app(id);
    audit::record_best_effort(
        db,
        AuditEntry::for_request(actor, ACCESS_CHANGED)
            .org(org_id)
            .target("app", id.to_string(), label)
            .change(json!({ "paused": before }), json!({ "paused": paused })),
    )
    .await;
    Ok(paused)
}

#[cfg(test)]
#[path = "llm_usage_tests.rs"]
mod tests;
