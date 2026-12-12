//! The storage name of a custom app's secret. One definition, shared by the
//! secret manager that writes it (`oxy_platform::secrets::secret_manager`) and
//! the app domain that scopes and reads it (`custom_apps_planes::secret_scope`),
//! so the two cannot drift. Moved down from the secret manager (domain CA7) so
//! the domain names no platform crate for a string format.

use uuid::Uuid;

/// `apps/<app_id>/<key>` for production (`environment: None`),
/// `apps/<app_id>/<env>/<key>` for a non-production environment of the app.
pub fn app_secret_name(app_id: Uuid, environment: Option<&str>, key: &str) -> String {
    match environment {
        None => format!("apps/{app_id}/{key}"),
        Some(env) => format!("apps/{app_id}/{env}/{key}"),
    }
}
