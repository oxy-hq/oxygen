//! What `ctx.llm.complete` keeps about a call, and the switch that stops it.
//!
//! One additive upsert per call into `app_llm_usage_daily`: the app, the
//! function, the environment, the model and the UTC day, with counts. **Never
//! a prompt or an answer.** The pause is `apps.llm_paused`, one read by
//! primary key on every call. Both sit behind [`LlmLedger`] so the host's
//! tests need no database; [`DbLedger`] is the one production implementation.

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

/// The counts of one call.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Usage {
    /// The model that answered; for a failed call the name asked for, or
    /// `default`.
    pub model: String,
    pub failed: bool,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cache_read_tokens: i64,
    pub cache_write_tokens: i64,
}

fn count(n: u64) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

impl Usage {
    /// The counts of a call that reached the port: what answered, or what was
    /// asked for when nothing did.
    pub fn of(requested: Option<&str>, outcome: &Result<LlmAnswer, LlmFailure>) -> Self {
        match outcome {
            Ok(answer) => Self {
                model: answer.model.clone(),
                failed: false,
                input_tokens: count(answer.input_tokens),
                output_tokens: count(answer.output_tokens),
                cache_read_tokens: count(answer.cache_read_tokens),
                cache_write_tokens: count(answer.cache_write_tokens),
            },
            Err(_) => Self {
                model: requested.unwrap_or("default").to_string(),
                failed: true,
                input_tokens: 0,
                output_tokens: 0,
                cache_read_tokens: 0,
                cache_write_tokens: 0,
            },
        }
    }
}

/// The pause read and the usage write, as the host needs them.
#[async_trait::async_trait]
pub trait LlmLedger: Send + Sync {
    /// Whether an admin has paused the app's model calls.
    async fn is_paused(&self, app_id: Uuid) -> Result<bool, DbErr>;
    /// Add one call to its day's row.
    async fn record(&self, key: &UsageKey, usage: &Usage, at: DateTime<Utc>) -> Result<(), DbErr>;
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
pub fn upsert_statement(key: &UsageKey, usage: &Usage, at: DateTime<Utc>) -> Statement {
    let values: Vec<Value> = vec![
        key.app_id.into(),
        key.function_name.clone().into(),
        key.environment.clone().into(),
        usage.model.clone().into(),
        at.date_naive().into(),
        i64::from(usage.failed).into(),
        usage.input_tokens.into(),
        usage.output_tokens.into(),
        usage.cache_read_tokens.into(),
        usage.cache_write_tokens.into(),
        at.into(),
    ];
    Statement::from_sql_and_values(DatabaseBackend::Postgres, UPSERT, values)
}

/// Oxy's Postgres, the ledger in production.
pub struct DbLedger<'a>(pub &'a DatabaseConnection);

#[async_trait::async_trait]
impl LlmLedger for DbLedger<'_> {
    async fn is_paused(&self, app_id: Uuid) -> Result<bool, DbErr> {
        let paused = Apps::find_by_id(app_id)
            .select_only()
            .column(apps::Column::LlmPaused)
            .into_tuple::<bool>()
            .one(self.0)
            .await?;
        Ok(paused.unwrap_or(false))
    }

    async fn record(&self, key: &UsageKey, usage: &Usage, at: DateTime<Utc>) -> Result<(), DbErr> {
        self.0
            .execute_raw(upsert_statement(key, usage, at))
            .await
            .map(|_| ())
    }
}

#[cfg(test)]
#[path = "llm_usage_tests.rs"]
mod tests;
