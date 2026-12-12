//! Decision parameters' live values and hand overrides per entity, in the org's own
//! database (`oxy_decision.live_parameters`, platform step 11, and
//! `oxy_decision.live_overrides`, step 12).
//!
//! A decision shared by several apps (`shares:`) has levers owned by different apps, and a
//! writer's role reaches only its own `app_<slug>` schema, so no app could read the levers
//! another owns. The platform keeps them here instead: an app writes only the levers it owns
//! (the API checks that before [`write`]), and a run reads every row of its decision when it
//! starts. Written and read as the tenant's owner, never as an app's writer role.
//!
//! An org with no OLTP store has no live-parameter rows: [`read`] answers none (a decision
//! then runs on its `currentParameters` loader alone), and [`write`] refuses.

use chrono::{DateTime, Utc};
use sea_orm::DatabaseConnection;
use serde_json::Value;
use uuid::Uuid;

use crate::inbox::{InboxError, active_tenant, owner_client};
use crate::platform::{DECISION_LIVE_TABLE, DECISION_OVERRIDES_TABLE};
use crate::provisioner::reconcile_platform_schema_as_owner;
use crate::sql::PgSqlExecutor;

/// Which rows: the levers' live values, or the hand overrides holding them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LiveKind {
    /// `live_parameters` (platform step 11).
    Value,
    /// `live_overrides` (platform step 12).
    Override,
}

impl LiveKind {
    fn table(self) -> &'static str {
        match self {
            Self::Value => DECISION_LIVE_TABLE,
            Self::Override => DECISION_OVERRIDES_TABLE,
        }
    }

    /// The platform step that creates this kind's table.
    fn step(self) -> i32 {
        match self {
            Self::Value => 11,
            Self::Override => 12,
        }
    }
}

/// One decision's rows of one kind, in one org's store.
#[derive(Debug, Clone, Copy)]
pub struct LiveKey<'a> {
    pub org_id: Uuid,
    pub workspace_id: Uuid,
    pub decision: &'a str,
    pub kind: LiveKind,
}

/// One entity's live value (or override) of one parameter.
#[derive(Debug, Clone, PartialEq)]
pub struct LiveValue {
    pub entity: String,
    pub parameter: String,
    /// As `currentParameters` answers it: a number, a bool, an enum value's string.
    pub value: Value,
    pub owner_app: String,
    /// When it was last written; `None` on a row not read from the store.
    pub updated_at: Option<DateTime<Utc>>,
}

#[derive(Debug, thiserror::Error)]
pub enum LiveError {
    #[error(
        "this org has no OLTP store, which is where live decision parameters are kept; an \
         operator provisions one with `oxyc oltp provision --org <org>`"
    )]
    NotProvisioned,
    #[error("{0}")]
    Store(String),
}

impl From<InboxError> for LiveError {
    fn from(e: InboxError) -> Self {
        match e.is_not_provisioned() {
            true => Self::NotProvisioned,
            false => Self::Store(e.to_string()),
        }
    }
}

/// An owner's client on a store brought current first, so a tenant provisioned before a
/// table existed gets it on first write.
async fn current_client(
    control: &DatabaseConnection,
    org_id: Uuid,
) -> Result<tokio_postgres::Client, LiveError> {
    let tenant = active_tenant(control, org_id).await?;
    let tenant = reconcile_platform_schema_as_owner(control, &PgSqlExecutor, &tenant)
        .await
        .map_err(|e| LiveError::Store(format!("bring the org's OLTP store up to date: {e}")))?;
    Ok(owner_client(&tenant).await?)
}

fn store(e: tokio_postgres::Error) -> LiveError {
    LiveError::Store(format!("live parameters: {e}"))
}

/// Upsert `values` under `key`, all in one transaction.
pub async fn write(
    control: &DatabaseConnection,
    key: LiveKey<'_>,
    values: &[LiveValue],
) -> Result<(), LiveError> {
    let change = match key.kind {
        LiveKind::Value => LiveChange {
            values,
            ..LiveChange::default()
        },
        LiveKind::Override => LiveChange {
            overrides: values,
            ..LiveChange::default()
        },
    };
    apply(
        control,
        (key.org_id, key.workspace_id, key.decision),
        change,
        "",
    )
    .await
    .map(|_| ())
}

/// Delete the `(entity, parameter)` rows under `key` that `owner_app` wrote, in one
/// transaction; a row another app wrote is left. Returns how many went.
pub async fn remove(
    control: &DatabaseConnection,
    key: LiveKey<'_>,
    keys: &[(String, String)],
    owner_app: &str,
) -> Result<u64, LiveError> {
    let change = match key.kind {
        LiveKind::Value => LiveChange {
            remove_values: keys,
            ..LiveChange::default()
        },
        LiveKind::Override => LiveChange {
            remove_overrides: keys,
            ..LiveChange::default()
        },
    };
    apply(
        control,
        (key.org_id, key.workspace_id, key.decision),
        change,
        owner_app,
    )
    .await
}

/// One call's writes of both kinds, applied together by [`apply`].
#[derive(Debug, Default, Clone, Copy)]
pub struct LiveChange<'a> {
    /// Live values to upsert, each row's own `owner_app` stored with it.
    pub values: &'a [LiveValue],
    /// Hand overrides to upsert, likewise.
    pub overrides: &'a [LiveValue],
    /// `(entity, parameter)` live values to delete, those `owner_app` wrote only.
    pub remove_values: &'a [(String, String)],
    /// `(entity, parameter)` overrides to delete, those `owner_app` wrote only.
    pub remove_overrides: &'a [(String, String)],
}

impl LiveChange<'_> {
    fn is_empty(&self) -> bool {
        self.values.is_empty()
            && self.overrides.is_empty()
            && self.remove_values.is_empty()
            && self.remove_overrides.is_empty()
    }
}

/// Apply `change` to `decision`'s rows in one transaction on one connection: the upserts,
/// then the deletes of rows `owner_app` wrote (a row another app wrote is left). A failure
/// anywhere rolls the whole change back, so a run never reads half of it. Returns how many
/// rows the deletes removed.
pub async fn apply(
    control: &DatabaseConnection,
    (org_id, workspace_id, decision): (Uuid, Uuid, &str),
    change: LiveChange<'_>,
    owner_app: &str,
) -> Result<u64, LiveError> {
    if change.is_empty() {
        return Ok(0);
    }
    let mut client = current_client(control, org_id).await?;
    let tx = client.transaction().await.map_err(store)?;
    let upserts = [
        (LiveKind::Value, change.values),
        (LiveKind::Override, change.overrides),
    ];
    for (kind, rows) in upserts {
        let sql = format!(
            "INSERT INTO {} \
             (workspace_id, decision, entity, parameter, value, owner_app) \
             VALUES ($1, $2, $3, $4, $5, $6) \
             ON CONFLICT (workspace_id, decision, entity, parameter) DO UPDATE \
             SET value = EXCLUDED.value, owner_app = EXCLUDED.owner_app, updated_at = now()",
            kind.table()
        );
        for v in rows {
            let value = tokio_postgres::types::Json(&v.value);
            let params: [&(dyn tokio_postgres::types::ToSql + Sync); 6] = [
                &workspace_id,
                &decision,
                &v.entity,
                &v.parameter,
                &value,
                &v.owner_app,
            ];
            tx.execute(&sql, &params).await.map_err(store)?;
        }
    }
    let deletes = [
        (LiveKind::Value, change.remove_values),
        (LiveKind::Override, change.remove_overrides),
    ];
    let mut n = 0;
    for (kind, keys) in deletes {
        let sql = format!(
            "DELETE FROM {} WHERE workspace_id = $1 AND decision = $2 \
             AND entity = $3 AND parameter = $4 AND owner_app = $5",
            kind.table()
        );
        for (entity, parameter) in keys {
            let params: [&(dyn tokio_postgres::types::ToSql + Sync); 5] =
                [&workspace_id, &decision, entity, parameter, &owner_app];
            n += tx.execute(&sql, &params).await.map_err(store)?;
        }
    }
    tx.commit().await.map_err(store)?;
    Ok(n)
}

/// Every row under `key`. An org with no store, or a store the kind's table has not
/// reached yet, has none.
pub async fn read(
    control: &DatabaseConnection,
    key: LiveKey<'_>,
) -> Result<Vec<LiveValue>, LiveError> {
    let tenant = match active_tenant(control, key.org_id).await {
        Ok(t) => t,
        Err(e) if e.is_not_provisioned() => return Ok(vec![]),
        Err(e) => return Err(e.into()),
    };
    if tenant.platform_schema_version < key.kind.step() {
        return Ok(vec![]);
    }
    let client = owner_client(&tenant).await?;
    let rows = client
        .query(
            &format!(
                "SELECT entity, parameter, value, owner_app, updated_at FROM {} \
                 WHERE workspace_id = $1 AND decision = $2 ORDER BY entity, parameter",
                key.kind.table()
            ),
            &[&key.workspace_id, &key.decision],
        )
        .await
        .map_err(store)?;
    Ok(rows
        .into_iter()
        .map(|r| LiveValue {
            entity: r.get(0),
            parameter: r.get(1),
            value: r.get::<_, tokio_postgres::types::Json<Value>>(2).0,
            owner_app: r.get(3),
            updated_at: Some(r.get(4)),
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_store_says_how_to_get_one() {
        let e = LiveError::from(InboxError::NotProvisioned(Uuid::nil()));
        assert!(matches!(e, LiveError::NotProvisioned));
        assert!(e.to_string().contains("oxyc oltp provision"), "{e}");
        let e = LiveError::from(InboxError::Query("boom".into()));
        assert!(matches!(e, LiveError::Store(_)));
    }
}
