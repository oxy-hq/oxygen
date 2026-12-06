//! Which `required` keys a build declares that production holds no value for
//! — a promote's blocker and a rollback's warning (environments design §5.3,
//! §5.5a rulings 8 and 9).
//!
//! The same declarations the secrets view reconciles (the build's `env` block
//! and its functions' `webhook.secretVar`s, [`declared::merge_declared`])
//! against the keys stored directly under `apps/<id>/` and the workspace
//! secrets shared with the app. Production inherits from no other
//! environment, so a key is unset exactly when neither provides it.
//!
//! Moved from `oxy-api-custom-apps`' `custom_apps_secrets::required` in
//! custom-apps split C10b-prep, with the two rules the secrets view shares
//! with it ([`key_under`], [`shared_names`]). The secret store's listing is
//! the caller's: it is a future handed in, awaited where the old read awaited
//! it, so the order of the reads and of their errors is unchanged.

use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;

use entity::{app_builds, app_functions, apps};
use oxy_shared::custom_app_environment::AppEnvironment;
use oxy_shared::custom_apps_planes::secret_scope;
use sea_orm::{ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter};
use uuid::Uuid;

use crate::secret_declared::{self as declared, DeclaredKey};
use crate::secret_grants;

/// One stored secret of the workspace, as these rules read it: its storage
/// name and its id.
pub type SecretRow = (String, Uuid);

/// The key a stored secret `name` holds directly under `prefix`: `None` for
/// a name outside it, the bare prefix, or one nested deeper (another
/// environment's).
pub fn key_under<'a>(prefix: &str, name: &'a str) -> Option<&'a str> {
    let key = name.strip_prefix(prefix)?;
    (!key.is_empty() && !key.contains('/')).then_some(key)
}

/// The workspace secrets among `rows` that the grants `ids` share, by name:
/// only a shareable name (`secret_grants::is_shareable`) is ever shared.
pub fn shared_names<'a>(
    ids: &BTreeSet<Uuid>,
    rows: impl IntoIterator<Item = (&'a str, Uuid)>,
) -> BTreeMap<String, Uuid> {
    rows.into_iter()
        .filter(|(name, id)| ids.contains(id) && secret_grants::is_shareable(name))
        .map(|(name, id)| (name.to_string(), id))
        .collect()
}

/// The `required` keys `build` declares with no production value, sorted. An
/// `Err` says the stored secrets or the build's functions could not be read.
/// `rows` lists the workspace's stored secrets; it is awaited after the
/// build's functions are read.
pub async fn unset_in_production(
    db: &DatabaseConnection,
    app: &apps::Model,
    build: &app_builds::Model,
    rows: impl Future<Output = Result<Vec<SecretRow>, String>>,
) -> Result<Vec<String>, String> {
    let (env, _) = declared::declared_env(build.manifest_json.as_ref(), app.id);
    let functions = app_functions::Entity::find()
        .filter(app_functions::Column::BuildId.eq(build.id))
        .all(db)
        .await
        .map_err(|e| format!("the build's functions could not be read ({e})"))?;
    let manifests: Vec<serde_json::Value> = functions
        .into_iter()
        .filter_map(|f| f.manifest_json)
        .collect();
    let declared = declared::merge_declared(env, declared::webhook_secret_vars(manifests.iter()));
    let rows = rows.await?;
    let prefix = secret_scope::secret_prefix(app.id, &AppEnvironment::Production);
    let mut stored: BTreeSet<String> = rows
        .iter()
        .filter_map(|(name, _)| key_under(&prefix, name))
        .map(str::to_string)
        .collect();
    // A workspace secret shared with the app is read in production as surely
    // as one of its own.
    stored.extend(shared_keys(db, app, &rows).await);
    Ok(unset(&declared, &stored))
}

/// The names of the workspace secrets shared with `app`; none, logged, when
/// its grants cannot be read.
async fn shared_keys(
    db: &DatabaseConnection,
    app: &apps::Model,
    rows: &[SecretRow],
) -> BTreeSet<String> {
    match secret_grants::shared_with_app(db, app.id).await {
        Ok(ids) => shared_names(&ids, rows.iter().map(|(name, id)| (name.as_str(), *id)))
            .into_keys()
            .collect(),
        Err(e) => {
            tracing::warn!(app_id = %app.id, "shared workspace secrets could not be read: {e}");
            BTreeSet::new()
        }
    }
}

/// The pure half: declared `required`, and not stored.
fn unset(declared: &BTreeMap<String, DeclaredKey>, stored: &BTreeSet<String>) -> Vec<String> {
    declared
        .values()
        .filter(|key| key.required && !stored.contains(&key.key))
        .map(|key| key.key.clone())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::secret_declared::{EnvSource, OxyAppEnvDecl};

    #[test]
    fn a_required_key_with_no_production_value_is_unset() {
        let env = BTreeMap::from([
            (
                "STRIPE_KEY".to_string(),
                OxyAppEnvDecl {
                    required: true,
                    ..Default::default()
                },
            ),
            (
                "OPTIONAL".to_string(),
                OxyAppEnvDecl {
                    required: false,
                    ..Default::default()
                },
            ),
            (
                "SET_ONE".to_string(),
                OxyAppEnvDecl {
                    required: true,
                    ..Default::default()
                },
            ),
        ]);
        // A webhook's signing key is required by construction.
        let declared = declared::merge_declared(env, BTreeSet::from(["WEBHOOK_SIG".to_string()]));
        assert_eq!(declared["WEBHOOK_SIG"].source, EnvSource::Webhook);
        let stored = BTreeSet::from(["SET_ONE".to_string(), "UNDECLARED".to_string()]);
        assert_eq!(unset(&declared, &stored), vec!["STRIPE_KEY", "WEBHOOK_SIG"]);
    }

    #[test]
    fn a_key_is_one_directly_under_the_prefix() {
        let prefix = "apps/a/";
        assert_eq!(key_under(prefix, "apps/a/KEY"), Some("KEY"));
        assert_eq!(key_under(prefix, "apps/a/"), None);
        assert_eq!(key_under(prefix, "apps/a/staging/KEY"), None);
        assert_eq!(key_under(prefix, "apps/b/KEY"), None);
    }
}
