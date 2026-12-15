//! [`PgLlmCallGate`]: the one implementation of the kernel's call gate
//! (`agentic_core::llm::LlmCallGate`), over Oxy's Postgres.
//!
//! Every model caller asks it before a call and tells it after. It is here,
//! in the composition root, because it answers for callers of several
//! domains from each one's own tables: this is where a daily budget, a model
//! policy or a rate limit would be added, once, for all of them.
//!
//! Where a call's record lives is decided by who made it, and by nothing
//! else, so no call is counted twice:
//!
//! | Caller | `admit` | `record` |
//! | --- | --- | --- |
//! | An app's function (`ctx.llm.complete`) | the org's kill switch, then the app's pause switch (`apps.llm_paused`); a read that fails refuses | `app_llm_usage_daily` |
//! | A platform surface (`world_model_proxy`) | the org's kill switch; a workspace read that fails admits | `workspace_llm_usage_daily` |
//! | An agent run (every client a run builds, through `RuntimeHost`) | as a surface | nothing: the run's own `llm_end` events are its record |
//!
//! The org's kill switch is `oxy_feature_flags::PAUSE_LLM_CALLS`, read for the
//! org of the app or the caller's workspace: an operator stops an org's model
//! calls (`LlmRefusal::Suspended`) with no deploy. A surface's org is read
//! only to apply that switch, so a failed read lets the call through rather
//! than add a new way for the surface to fail; an app's pause was already
//! read fail-closed, and its org comes in the same read.
//!
//! Counts and names only: the port carries no prompt and no answer.
//! Design: `internal-docs/2026-12-11-document-intake-design.md` §5.7.

use std::sync::Arc;

use agentic_core::llm::{
    LlmCallGate, LlmCallSource, LlmCallUsage, LlmCaller, LlmRecordError, LlmRefusal,
};
use chrono::{DateTime, Utc};
use entity::prelude::Workspaces;
use entity::workspaces;
use oxy_custom_apps_host::host::LlmCallGates;
use oxy_custom_apps_host::host::llm_usage::{self, UsageKey};
use oxy_shared::feature_flags::{FeatureFlags, FlagScope};
use sea_orm::{
    ConnectionTrait, DatabaseBackend, DatabaseConnection, DbErr, EntityTrait, QuerySelect,
    Statement, Value,
};
use uuid::Uuid;

/// The call gate over Oxy's Postgres.
pub struct PgLlmCallGate {
    /// `None`: the process's pool, looked up at each call. A router is built
    /// before any request has a connection to hand over.
    db: Option<DatabaseConnection>,
    /// Where the org's kill switch is read: the process's flags, a fake in a
    /// test.
    flags: Arc<dyn FeatureFlags>,
}

impl PgLlmCallGate {
    /// The gate over `db`: what a caller that holds a connection uses.
    pub fn over(db: DatabaseConnection) -> Arc<dyn LlmCallGate> {
        Self::with_flags(db, Arc::new(oxy_feature_flags::OxyFeatureFlags))
    }

    /// The gate over `db`, reading the kill switch from `flags`.
    pub fn with_flags(
        db: DatabaseConnection,
        flags: Arc<dyn FeatureFlags>,
    ) -> Arc<dyn LlmCallGate> {
        Arc::new(Self {
            db: Some(db),
            flags,
        })
    }

    /// The gate over the process's connection pool.
    pub fn process_pool() -> Arc<dyn LlmCallGate> {
        Arc::new(Self {
            db: None,
            flags: Arc::new(oxy_feature_flags::OxyFeatureFlags),
        })
    }

    /// Whether the kill switch stops `org`'s model calls.
    fn suspended(&self, org: Option<Uuid>) -> bool {
        org.is_some_and(|org| {
            self.flags
                .enabled(oxy_feature_flags::PAUSE_LLM_CALLS, FlagScope::Org(org))
        })
    }

    /// An app's call: the org's switch, then the app's own pause, from one
    /// read that refuses when it fails. An app that is gone is admitted, as
    /// before the switch.
    async fn admit_app(&self, app_id: Uuid) -> Result<(), LlmRefusal> {
        let db = self.db().await.map_err(LlmRefusal::Unavailable)?;
        let standing = llm_usage::standing(&db, app_id)
            .await
            .map_err(|e| LlmRefusal::Unavailable(e.to_string()))?;
        match standing {
            Some(s) if self.suspended(Some(s.org_id)) => Err(LlmRefusal::Suspended),
            Some(s) if s.paused => Err(LlmRefusal::Paused),
            _ => Ok(()),
        }
    }

    /// Any other call: the org of the caller's workspace, read only for the
    /// switch, so a read that fails admits (logged).
    async fn admit_workspace(&self, workspace_id: Uuid) -> Result<(), LlmRefusal> {
        let org = match self.workspace_org(workspace_id).await {
            Ok(org) => org,
            Err(e) => {
                tracing::warn!(%workspace_id, "llm call gate: could not read the workspace's org, admitting: {e}");
                return Ok(());
            }
        };
        if self.suspended(org) {
            return Err(LlmRefusal::Suspended);
        }
        Ok(())
    }

    async fn workspace_org(&self, workspace_id: Uuid) -> Result<Option<Uuid>, String> {
        let db = self.db().await?;
        let org = Workspaces::find_by_id(workspace_id)
            .select_only()
            .column(workspaces::Column::OrgId)
            .into_tuple::<Option<Uuid>>()
            .one(&db)
            .await
            .map_err(|e| e.to_string())?;
        Ok(org.flatten())
    }

    async fn db(&self) -> Result<DatabaseConnection, String> {
        match &self.db {
            Some(db) => Ok(db.clone()),
            None => oxy_platform::db::establish_connection()
                .await
                .map_err(|e| e.to_string()),
        }
    }
}

/// [`LlmCallGates`] for the function hosts: each asks for the gate over the
/// connection its invocation was handed.
pub struct PgLlmCallGates;

impl PgLlmCallGates {
    /// The port.
    pub fn port() -> Arc<dyn LlmCallGates> {
        Arc::new(Self)
    }
}

impl LlmCallGates for PgLlmCallGates {
    fn over(&self, db: &DatabaseConnection) -> Arc<dyn LlmCallGate> {
        PgLlmCallGate::over(db.clone())
    }
}

fn count(n: u64) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

/// Additive, so concurrent pods sum. The row's `last_called_at` only moves
/// forward.
const SURFACE_UPSERT: &str = r#"
INSERT INTO workspace_llm_usage_daily (
    workspace_id, source, model, day,
    calls, failed_calls, input_tokens, output_tokens,
    cache_read_tokens, cache_write_tokens, last_called_at
) VALUES ($1, $2, $3, $4, 1, $5, $6, $7, $8, $9, $10)
ON CONFLICT (workspace_id, source, model, day) DO UPDATE SET
    calls = workspace_llm_usage_daily.calls + EXCLUDED.calls,
    failed_calls = workspace_llm_usage_daily.failed_calls + EXCLUDED.failed_calls,
    input_tokens = workspace_llm_usage_daily.input_tokens + EXCLUDED.input_tokens,
    output_tokens = workspace_llm_usage_daily.output_tokens + EXCLUDED.output_tokens,
    cache_read_tokens = workspace_llm_usage_daily.cache_read_tokens + EXCLUDED.cache_read_tokens,
    cache_write_tokens = workspace_llm_usage_daily.cache_write_tokens + EXCLUDED.cache_write_tokens,
    last_called_at = GREATEST(workspace_llm_usage_daily.last_called_at, EXCLUDED.last_called_at)
"#;

/// The upsert for one call a surface made at `at`; its day is `at`'s UTC date.
pub fn surface_upsert_statement(
    workspace_id: Uuid,
    source: &str,
    usage: &LlmCallUsage,
    at: DateTime<Utc>,
) -> Statement {
    let values: Vec<Value> = vec![
        workspace_id.into(),
        source.to_string().into(),
        usage.model.clone().into(),
        at.date_naive().into(),
        i64::from(usage.failed).into(),
        count(usage.input_tokens).into(),
        count(usage.output_tokens).into(),
        count(usage.cache_read_tokens).into(),
        count(usage.cache_write_tokens).into(),
        at.into(),
    ];
    Statement::from_sql_and_values(DatabaseBackend::Postgres, SURFACE_UPSERT, values)
}

/// Write one call where its caller's record lives, as of `at`.
pub async fn record_at(
    db: &DatabaseConnection,
    caller: &LlmCaller,
    usage: &LlmCallUsage,
    at: DateTime<Utc>,
) -> Result<(), DbErr> {
    match &caller.source {
        LlmCallSource::AppFunction {
            app_id,
            function_name,
            environment,
        } => {
            let key = UsageKey {
                app_id: *app_id,
                function_name: function_name.clone(),
                environment: environment.clone(),
            };
            llm_usage::record(db, &key, usage, at).await
        }
        LlmCallSource::Surface(source) => db
            .execute_raw(surface_upsert_statement(
                caller.workspace_id,
                source,
                usage,
                at,
            ))
            .await
            .map(|_| ()),
        // The run's own events are its record: a row here would count the
        // call twice wherever the two are read together.
        LlmCallSource::AgentRun => Ok(()),
    }
}

#[async_trait::async_trait]
impl LlmCallGate for PgLlmCallGate {
    async fn admit(&self, caller: &LlmCaller) -> Result<(), LlmRefusal> {
        match &caller.source {
            LlmCallSource::AppFunction { app_id, .. } => self.admit_app(*app_id).await,
            LlmCallSource::Surface(_) | LlmCallSource::AgentRun => {
                self.admit_workspace(caller.workspace_id).await
            }
        }
    }

    async fn record(&self, caller: &LlmCaller, usage: &LlmCallUsage) -> Result<(), LlmRecordError> {
        if matches!(caller.source, LlmCallSource::AgentRun) {
            return Ok(());
        }
        let db = self.db().await.map_err(LlmRecordError)?;
        record_at(&db, caller, usage, Utc::now())
            .await
            .map_err(|e| LlmRecordError(e.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use chrono::TimeZone;

    use super::*;

    #[test]
    fn the_surface_upsert_adds_to_the_row_and_keys_it_by_utc_day() {
        let at = Utc.with_ymd_and_hms(2026, 12, 11, 23, 59, 59).unwrap();
        let usage = LlmCallUsage {
            model: "m".into(),
            failed: true,
            input_tokens: 11,
            output_tokens: 7,
            cache_read_tokens: 3,
            cache_write_tokens: u64::MAX,
        };
        let stmt = surface_upsert_statement(Uuid::nil(), "world_model_proxy", &usage, at);
        for column in [
            "calls",
            "failed_calls",
            "input_tokens",
            "output_tokens",
            "cache_read_tokens",
            "cache_write_tokens",
        ] {
            let add = format!("{column} = workspace_llm_usage_daily.{column} + EXCLUDED.{column}");
            assert!(stmt.sql.contains(&add), "{column} must be additive");
        }
        assert!(stmt.sql.contains(
            "GREATEST(workspace_llm_usage_daily.last_called_at, EXCLUDED.last_called_at)"
        ));
        assert!(
            stmt.sql
                .contains("ON CONFLICT (workspace_id, source, model, day)")
        );
        let values = stmt.values.expect("bound values").0;
        assert_eq!(values.len(), 10);
        assert_eq!(values[1], Value::from("world_model_proxy".to_string()));
        assert_eq!(
            values[3],
            Value::from(chrono::NaiveDate::from_ymd_opt(2026, 12, 11).unwrap())
        );
        assert_eq!(values[4], Value::from(1_i64), "a failed call counts one");
        assert_eq!(values[5], Value::from(11_i64));
        assert_eq!(values[8], Value::from(i64::MAX), "a count never wraps");
    }
}
