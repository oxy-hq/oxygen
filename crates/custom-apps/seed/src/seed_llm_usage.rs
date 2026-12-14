//! Seed the app console's Model calls panel (`app_llm_usage_daily`), so it has
//! something to show on a fresh clone or box.
//!
//! The panel reads counts and names only (a function, an environment, a model, a
//! UTC day, token sums), so it needs no model key: nothing here calls a model.
//!
//! ## Which apps, which names
//!
//! Only apps this seed created: the example apps ([`seeded_apps`]). Not the
//! `pulse-demo` fixture: none of its functions declares the `llm` capability, and
//! the console flow `custom-app-console-health` holds its Functions page to
//! showing no Model calls panel. The example app ships no functions, so the names
//! are the two questions its page asks of the model. The model is read from the
//! seeded workspace's config (its default agent's `llm.ref`, resolved to the
//! model's `model_ref`), never written down here; no model, nothing seeded.
//!
//! ## Deterministic, and a re-seed sets, never adds
//!
//! Every number derives from a hash of the app, function, environment and day,
//! like `seed_storage`: two runs write the same values. The real writer adds one
//! call at a time (`calls = calls + excluded.calls`); this one sets each row to
//! its seeded value (`ON CONFLICT ... DO UPDATE SET calls = excluded.calls`), so
//! re-running the seed leaves the table as it was.

use std::path::Path;

use chrono::{DateTime, Duration, NaiveDate, Utc};
use entity::app_llm_usage_daily::{ActiveModel, Column};
use entity::prelude::AppLlmUsageDaily;
use oxy_shared::errors::OxyError;
use oxy_shared::theme::StyledText;
use sea_orm::ActiveValue::Set;
use sea_orm::sea_query::OnConflict;
use sea_orm::{DatabaseConnection, EntityTrait};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::seed_apps::seeded_apps;

/// UTC days seeded per function and environment: the last 14, ending yesterday.
pub const DAYS: i64 = 14;

/// Both environments a function runs in, so the panel's environment filter has
/// something to filter.
pub const ENVIRONMENTS: [&str; 2] = ["staging", "production"];

/// What the example app's page asks of the model: its two suggested questions.
const EXAMPLE_FUNCTIONS: &[&str] = &["explain-top-stores", "explain-holiday-weeks"];

/// The counts of one function, environment and day.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DayUsage {
    pub calls: i64,
    pub failed_calls: i64,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cache_read_tokens: i64,
    pub cache_write_tokens: i64,
    pub last_called_at: DateTime<Utc>,
}

/// A number from the app, function, environment, day and a label: the first
/// eight bytes of a SHA-256, so the same inputs give the same number on every
/// machine and no generator is involved.
fn word(key: (Uuid, &str, &str, NaiveDate), label: &str) -> u64 {
    let (app_id, function, environment, day) = key;
    let mut hasher = Sha256::new();
    hasher.update(format!("{app_id}|{function}|{environment}|{day}|{label}"));
    let digest = hasher.finalize();
    let mut first = [0u8; 8];
    first.copy_from_slice(&digest[..8]);
    u64::from_be_bytes(first)
}

/// `word` as a signed count to scale by.
fn count(key: (Uuid, &str, &str, NaiveDate), label: &str, modulus: u64) -> i64 {
    i64::try_from(word(key, label) % modulus).unwrap_or(0)
}

/// What `function` did in `environment` on `day`: production busier than
/// staging, a failed call now and then (a failed call spends no tokens, as the
/// real writer records it), and a cache read on most days.
pub fn day_usage(app_id: Uuid, function: &str, environment: &str, day: NaiveDate) -> DayUsage {
    let key = (app_id, function, environment, day);
    let calls = if environment == "production" {
        8 + count(key, "calls", 23)
    } else {
        2 + count(key, "calls", 7)
    };
    let failed_calls = if word(key, "fails") % 4 == 0 {
        (1 + count(key, "failed", 3)).min(calls - 1)
    } else {
        0
    };
    let answered = calls - failed_calls;
    let cache_read_tokens = if word(key, "cache") % 3 == 0 {
        0
    } else {
        answered * (300 + count(key, "cache-read", 900))
    };
    let cache_write_tokens = if cache_read_tokens > 0 && word(key, "cache-write") % 2 == 0 {
        500 + count(key, "cache-write-size", 1500)
    } else {
        0
    };
    let hour = 8 + u32::try_from(word(key, "hour") % 10).unwrap_or(0);
    let minute = u32::try_from(word(key, "minute") % 60).unwrap_or(0);
    let last_called_at = day
        .and_hms_opt(hour, minute, 0)
        .map_or_else(Utc::now, |t| t.and_utc());
    DayUsage {
        calls,
        failed_calls,
        input_tokens: answered * (800 + count(key, "input", 1600)),
        output_tokens: answered * (120 + count(key, "output", 480)),
        cache_read_tokens,
        cache_write_tokens,
        last_called_at,
    }
}

/// The days seeded when "now" is `now`: [`DAYS`] UTC days ending yesterday,
/// oldest first.
pub fn seeded_days(now: DateTime<Utc>) -> Vec<NaiveDate> {
    let yesterday = now.date_naive() - Duration::days(1);
    (0..DAYS)
        .rev()
        .map(|back| yesterday - Duration::days(back))
        .collect()
}

/// Every row one app is seeded with.
pub fn rows_for(
    app_id: Uuid,
    functions: &[&str],
    model: &str,
    now: DateTime<Utc>,
) -> Vec<ActiveModel> {
    let days = seeded_days(now);
    let mut rows = Vec::with_capacity(functions.len() * ENVIRONMENTS.len() * days.len());
    for function in functions {
        for environment in ENVIRONMENTS {
            for day in &days {
                let usage = day_usage(app_id, function, environment, *day);
                rows.push(ActiveModel {
                    app_id: Set(app_id),
                    function_name: Set((*function).to_string()),
                    environment: Set(environment.to_string()),
                    model: Set(model.to_string()),
                    day: Set(*day),
                    calls: Set(usage.calls),
                    failed_calls: Set(usage.failed_calls),
                    input_tokens: Set(usage.input_tokens),
                    output_tokens: Set(usage.output_tokens),
                    cache_read_tokens: Set(usage.cache_read_tokens),
                    cache_write_tokens: Set(usage.cache_write_tokens),
                    last_called_at: Set(usage.last_called_at.fixed_offset()),
                });
            }
        }
    }
    rows
}

fn read_yaml(path: &Path) -> Option<serde_yaml::Value> {
    serde_yaml::from_str(&std::fs::read_to_string(path).ok()?).ok()
}

/// The model the workspace's default agent uses: `defaults.agent` in
/// `config.yml`, that agent file's `llm.ref`, and the `model_ref` of the
/// `models` entry of that name. `None` when any link is missing.
pub fn default_model(workspace_dir: &Path) -> Option<String> {
    let config = read_yaml(&workspace_dir.join("config.yml"))?;
    let agent_file = config.get("defaults")?.get("agent")?.as_str()?;
    let agent = read_yaml(&workspace_dir.join(agent_file))?;
    let reference = agent.get("llm")?.get("ref")?.as_str()?;
    config
        .get("models")?
        .as_sequence()?
        .iter()
        .find(|m| m.get("name").and_then(serde_yaml::Value::as_str) == Some(reference))?
        .get("model_ref")?
        .as_str()
        .map(str::to_string)
}

/// Write `rows`, setting each to its seeded value when it already exists.
async fn write(db: &DatabaseConnection, rows: Vec<ActiveModel>) -> Result<(), OxyError> {
    if rows.is_empty() {
        return Ok(());
    }
    let on_conflict = OnConflict::columns([
        Column::AppId,
        Column::FunctionName,
        Column::Environment,
        Column::Model,
        Column::Day,
    ])
    .update_columns([
        Column::Calls,
        Column::FailedCalls,
        Column::InputTokens,
        Column::OutputTokens,
        Column::CacheReadTokens,
        Column::CacheWriteTokens,
        Column::LastCalledAt,
    ])
    .to_owned();
    AppLlmUsageDaily::insert_many(rows)
        .on_conflict(on_conflict)
        .exec_without_returning(db)
        .await
        .map(|_| ())
        .map_err(|e| OxyError::DBError(format!("seed model calls: {e}")))
}

/// Say why nothing was seeded, and that it is not an error.
fn skip(why: &str) {
    println!("{} model calls not seeded: {why}", "⚠️".warning());
}

/// The model to seed under, or why there is none. `is_local_db` is the seed's
/// (`DemoSeedFacts::is_local_db`): a remote database gets nothing.
fn model_to_seed(is_local_db: fn() -> bool, workspace_dir: &Path) -> Option<String> {
    if !is_local_db() {
        skip("OXY_DATABASE_URL is not local");
        return None;
    }
    let model = default_model(workspace_dir);
    if model.is_none() {
        skip("the workspace's default agent names no model in config.yml");
    }
    model
}

/// Seed the example apps (every app [`seeded_apps`] finds) as of `now`.
/// `workspace_dir` holds the config that names the model.
pub async fn seed_example_llm_usage(
    db: &DatabaseConnection,
    is_local_db: fn() -> bool,
    workspace_dir: &Path,
    now: DateTime<Utc>,
) -> Result<(), OxyError> {
    let Some(model) = model_to_seed(is_local_db, workspace_dir) else {
        return Ok(());
    };
    let mut rows = Vec::new();
    for app in seeded_apps(db).await? {
        rows.extend(rows_for(app.id, EXAMPLE_FUNCTIONS, &model, now));
    }
    write(db, rows).await
}

#[cfg(test)]
#[path = "seed_llm_usage_tests.rs"]
mod tests;
