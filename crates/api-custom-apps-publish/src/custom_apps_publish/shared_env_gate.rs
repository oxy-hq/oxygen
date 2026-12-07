//! The publish gate over the manifest's `"shared": true` env keys: the new
//! manifest's `shared` keys against the bundle's functions and those of the
//! build production serves. The rule and the read of production are
//! `oxy_custom_apps::shared_env`'s; this module is the publish's own use of
//! them (moved from `custom_apps_secrets::shared_env`, custom-apps split
//! C10b-prep).

use entity::apps;
use oxy_custom_apps::build_store as store;
use oxy_custom_apps::shared_env::{
    BuildFunctions, check_shared_env, manifest_functions, production_build, shared_env_keys,
};
use sea_orm::DatabaseConnection;
use serde_json::Value;

use super::PublishError;

/// The publish gate: the new manifest's `shared` keys against the bundle's
/// functions and those of the build production serves (`app` is `None` on a
/// first publish, which has none). Reads production's function artifacts only
/// when the manifest shares something.
pub(super) async fn check_publish(
    db: &DatabaseConnection,
    app: Option<&apps::Model>,
    manifest_json: Option<&Value>,
    fn_specs: &[(String, Value)],
    files: &[(String, Vec<u8>)],
) -> Result<(), PublishError> {
    if shared_env_keys(manifest_json).is_empty() {
        return Ok(());
    }
    let production = match app {
        Some(app) => production_functions(db, app).await?,
        None => None,
    };
    check_shared_env(manifest_json, fn_specs, files, production.as_ref())
        .map_err(|conflicts| PublishError::SharedEnvConflict { conflicts })
}

/// Production's serving build as [`BuildFunctions`]: each declared function
/// with its bundled JS from the build store (empty when the artifact is gone).
async fn production_functions(
    db: &DatabaseConnection,
    app: &apps::Model,
) -> Result<Option<BuildFunctions>, PublishError> {
    let Some(build) = production_build(db, app)
        .await
        .map_err(|e| PublishError::Db(e.to_string()))?
    else {
        return Ok(None);
    };
    let mut functions = Vec::new();
    for (name, spec) in manifest_functions(build.manifest_json.as_ref()) {
        let artifact = format!("functions/{name}.js");
        let source = store::get_object(app.id, &build.build_id, &artifact)
            .await?
            .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
            .unwrap_or_default();
        functions.push((name, spec, source));
    }
    Ok(Some(BuildFunctions::production(&build.build_id, functions)))
}
