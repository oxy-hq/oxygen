//! Audit for the **tenant project-secrets routes** when they write an app
//! secret.
//!
//! `PUT` and `DELETE /api/workspaces/{ws}/secrets/{id}` address a row by id,
//! so they reach a production app secret (`apps/<app_id>/<KEY>`) as well as a
//! plain project secret — Settings → Secrets rotates and deletes one there
//! (`EditSecretDialog`, `UnifiedSecretsTable`). Without this, those two were
//! the one way to change a production app secret that left no
//! `custom_app.secret.*` row, so an incident query for who changed a webhook
//! key found nothing. Rows are written exactly as the custom-app routes write
//! them ([`WriteAudit`]): the same actions, target and environment.
//!
//! A non-production app secret never gets here: those rows are staff-only and
//! the tenant routes answer 404 for them (`secrets::staff_only`).

use entity::apps;
use entity::audit_sink::{AuditRow, AuditSink};
use oxy_custom_apps_contracts::project_secrets::{ProjectSecretHooks, SecretHookError};
use oxy_shared::custom_app_environment::AppEnvironment;
use sea_orm::{DatabaseConnection, EntityTrait};
use uuid::Uuid;

use oxy_shared::custom_apps_planes::secret_scope as scope;

/// The subject of a `custom_app.secret.*` audit row: which key of which app,
/// in which environment, and the sink that writes it as the request's actor
/// (`oxy_surface_core::audit::PoolAuditSink::request`, built by the route). Grouped
/// so a caller cannot misorder the app's key and environment among positional
/// arguments.
pub struct WriteAudit<'a> {
    pub app: &'a apps::Model,
    pub environment: &'a AppEnvironment,
    pub key: &'a str,
    pub sink: &'a dyn AuditSink,
}

impl WriteAudit<'_> {
    /// Record `action` — in every environment, on every route that writes an
    /// app secret. Best-effort, like `reveal`'s: failing to write the row must
    /// not fail the write, and the helper logs its own failure. `copied_from`
    /// names the environment a copied value was read from.
    pub async fn record(&self, action: &'static str, copied_from: Option<&AppEnvironment>) {
        let (app, key) = (self.app, self.key);
        let metadata = match copied_from {
            Some(source) => serde_json::json!({ "copied_from": source.name() }),
            None => serde_json::json!({}),
        };
        let row = AuditRow {
            action,
            org_id: Some(app.org_id),
            workspace_id: Some(app.project_id),
            environment: Some(self.environment.name()),
            target_type: Some("custom_app_secret".to_string()),
            target_id: Some(scope::secret_name(app.id, self.environment, key)),
            target_label: Some(format!("{}/{key}", app.slug)),
            metadata,
            before: None,
            after: None,
        };
        self.sink.record_best_effort(row).await;
    }
}

pub use oxy_custom_apps_contracts::project_secrets::ProjectSecretWrite;

/// The audit action a project-secret write records.
fn action(write: ProjectSecretWrite) -> &'static str {
    match write {
        ProjectSecretWrite::Rotated => "custom_app.secret.set",
        ProjectSecretWrite::Deleted => "custom_app.secret.deleted",
    }
}

/// [`ProjectSecretHooks`]: the audit above and the grants' revoke
/// ([`crate::secret_grants::revoke_all`]), behind the port
/// `oxy-api-workspace-config`'s secrets routes call (custom-apps contracts
/// PR 5). The one implementation; `oxy-server` builds it.
pub struct CustomAppProjectSecretHooks;

/// For a sink of any lifetime: a route's sink borrows its request.
#[async_trait::async_trait]
impl<'s> ProjectSecretHooks<DatabaseConnection, dyn AuditSink + 's>
    for CustomAppProjectSecretHooks
{
    async fn written(
        &self,
        db: &DatabaseConnection,
        name: &str,
        write: ProjectSecretWrite,
        sink: &(dyn AuditSink + 's),
    ) {
        audit_if_app_secret(db, name, write, sink).await;
    }

    async fn deleted(
        &self,
        db: &DatabaseConnection,
        secret_id: Uuid,
    ) -> Result<Vec<Uuid>, SecretHookError> {
        crate::secret_grants::revoke_all(db, secret_id)
            .await
            .map_err(|e| SecretHookError(e.to_string()))
    }
}

/// Audit `write` of the stored secret `name` when it is a production app
/// secret; nothing for any other name. Best-effort like every secret audit: a
/// failed lookup or insert is logged and never fails the write, which has
/// already happened.
pub async fn audit_if_app_secret(
    db: &DatabaseConnection,
    name: &str,
    write: ProjectSecretWrite,
    sink: &dyn AuditSink,
) {
    let Some((app_id, key)) = scope::production_app_secret(name) else {
        return;
    };
    let app = match apps::Entity::find_by_id(app_id).one(db).await {
        Ok(Some(app)) => app,
        Ok(None) => {
            // A row left behind by a deleted app: there is no org to file it
            // under, so the log line is the trail.
            tracing::warn!(%app_id, secret.key = %key, ?write, "app secret of no app written");
            return;
        }
        Err(e) => {
            tracing::warn!(%app_id, secret.key = %key, ?write, "app lookup for audit failed: {e}");
            return;
        }
    };
    let audit = WriteAudit {
        app: &app,
        environment: &AppEnvironment::Production,
        key,
        sink,
    };
    audit.record(action(write), None).await;
}
