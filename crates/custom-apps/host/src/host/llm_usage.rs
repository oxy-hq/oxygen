//! What `ctx.llm.complete` keeps about a call, and the switch that stops it.
//!
//! One additive upsert per call into `app_llm_usage_daily`: the app, the
//! function, the environment, the model and the UTC day, with counts. **Never
//! a prompt or an answer.** The pause is `apps.llm_paused`, one read by
//! primary key on every call.
//!
//! The host reaches both through the kernel's call gate
//! (`agentic_core::llm::LlmCallGate`, which every model caller passes), so
//! its tests need no database. This file is the SQL the gate's one
//! production implementation (`oxy-server`'s `PgLlmCallGate`) runs for a call
//! made by an app: [`standing`] and [`record`].

use agentic_core::llm::LlmCallUsage;
use chrono::{DateTime, Utc};
use entity::apps;
use entity::prelude::Apps;
use sea_orm::{
    ConnectionTrait, DatabaseBackend, DatabaseConnection, DbErr, EntityTrait, QuerySelect,
    Statement, Value,
};
use uuid::Uuid;

use super::{LlmAnswer, LlmFailure};

/// Whose call it was: the row's key beside the model and the day.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UsageKey {
    pub app_id: Uuid,
    pub function_name: String,
    pub environment: String,
}

fn count(n: u64) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

/// The counts of a call that reached the port: under the model that answered,
/// or, when nothing did, under the name asked for (`default` for none) with no
/// tokens.
pub fn usage_of(requested: Option<&str>, outcome: &Result<LlmAnswer, LlmFailure>) -> LlmCallUsage {
    match outcome {
        Ok(answer) => LlmCallUsage {
            model: answer.model.clone(),
            failed: false,
            input_tokens: answer.input_tokens,
            output_tokens: answer.output_tokens,
            cache_read_tokens: answer.cache_read_tokens,
            cache_write_tokens: answer.cache_write_tokens,
        },
        Err(_) => LlmCallUsage::failed(requested.unwrap_or("default")),
    }
}

/// Additive, so concurrent pods sum. The row's `last_called_at` only moves
/// forward.
const UPSERT: &str = r#"
INSERT INTO app_llm_usage_daily (
    app_id, function_name, environment, model, day,
    calls, failed_calls, input_tokens, output_tokens,
    cache_read_tokens, cache_write_tokens, last_called_at
) VALUES ($1, $2, $3, $4, $5, 1, $6, $7, $8, $9, $10, $11)
ON CONFLICT (app_id, function_name, environment, model, day) DO UPDATE SET
    calls = app_llm_usage_daily.calls + EXCLUDED.calls,
    failed_calls = app_llm_usage_daily.failed_calls + EXCLUDED.failed_calls,
    input_tokens = app_llm_usage_daily.input_tokens + EXCLUDED.input_tokens,
    output_tokens = app_llm_usage_daily.output_tokens + EXCLUDED.output_tokens,
    cache_read_tokens = app_llm_usage_daily.cache_read_tokens + EXCLUDED.cache_read_tokens,
    cache_write_tokens = app_llm_usage_daily.cache_write_tokens + EXCLUDED.cache_write_tokens,
    last_called_at = GREATEST(app_llm_usage_daily.last_called_at, EXCLUDED.last_called_at)
"#;

/// The upsert for one call at `at`; its day is `at`'s UTC date.
pub fn upsert_statement(key: &UsageKey, usage: &LlmCallUsage, at: DateTime<Utc>) -> Statement {
    let values: Vec<Value> = vec![
        key.app_id.into(),
        key.function_name.clone().into(),
        key.environment.clone().into(),
        usage.model.clone().into(),
        at.date_naive().into(),
        i64::from(usage.failed).into(),
        count(usage.input_tokens).into(),
        count(usage.output_tokens).into(),
        count(usage.cache_read_tokens).into(),
        count(usage.cache_write_tokens).into(),
        at.into(),
    ];
    Statement::from_sql_and_values(DatabaseBackend::Postgres, UPSERT, values)
}

/// What the gate admits an app's call on, from one read: the app's own pause
/// and the org whose kill switch (`pause_llm_calls`) also applies.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AppLlmStanding {
    pub paused: bool,
    pub org_id: Uuid,
}

/// The app's [`AppLlmStanding`], or `None` for an app that is not there.
pub async fn standing(
    db: &DatabaseConnection,
    app_id: Uuid,
) -> Result<Option<AppLlmStanding>, DbErr> {
    let row = Apps::find_by_id(app_id)
        .select_only()
        .column(apps::Column::LlmPaused)
        .column(apps::Column::OrgId)
        .into_tuple::<(bool, Uuid)>()
        .one(db)
        .await?;
    Ok(row.map(|(paused, org_id)| AppLlmStanding { paused, org_id }))
}

/// Whether an admin has paused the app's model calls. An app that is not
/// there is not paused.
pub async fn is_paused(db: &DatabaseConnection, app_id: Uuid) -> Result<bool, DbErr> {
    Ok(standing(db, app_id).await?.is_some_and(|s| s.paused))
}

/// Add one call to its day's row.
pub async fn record(
    db: &DatabaseConnection,
    key: &UsageKey,
    usage: &LlmCallUsage,
    at: DateTime<Utc>,
) -> Result<(), DbErr> {
    db.execute_raw(upsert_statement(key, usage, at))
        .await
        .map(|_| ())
}

#[cfg(test)]
#[path = "llm_usage_tests.rs"]
mod tests;
