//! Which `required` keys a build leaves unset in production: a promote's
//! blocker and a promoting publish's (`production_gate`). The rule is
//! `oxy_custom_apps::secret_required`'s; this module hands it the workspace's
//! stored secrets, listed from the secret store (moved from
//! `custom_apps_secrets::required`, custom-apps split C10b-prep).

use entity::{app_builds, apps};
use oxy_custom_apps::secret_required::{self, SecretRow};
use oxy_platform::secrets::secret_manager::SecretManagerService;
use sea_orm::DatabaseConnection;

/// The `required` keys `build` declares with no production value, sorted. An
/// `Err` says the stored secrets or the build's functions could not be read.
pub(crate) async fn unset_in_production(
    db: &DatabaseConnection,
    app: &apps::Model,
    build: &app_builds::Model,
) -> Result<Vec<String>, String> {
    let project_id = app.project_id;
    let rows = async move {
        SecretManagerService::new(project_id)
            .list_secrets(db)
            .await
            .map(|rows| {
                rows.into_iter()
                    .map(|s| (s.name, s.id))
                    .collect::<Vec<SecretRow>>()
            })
            .map_err(|e| {
                tracing::error!(%project_id, "listing secrets failed: {e}");
                "could not list secrets".to_string()
            })
    };
    secret_required::unset_in_production(db, app, build, rows).await
}
