//! The `ctx.oltp` home a function run is admitted to, as the console's
//! app-data browser reads it ([`admitted_home`]). The connection to that home
//! is the host's (`oxy_custom_apps_host::host::writer_connection`, previews
//! P4b).

use sea_orm::DatabaseConnection;

use oxy_custom_apps::env_resolve::ResolvedEnvironment;
use oxy_custom_apps_runtime::env_policy::{EnvBranchHomes, EnvPolicy, OltpHome};
use oxy_surface_core::custom_app_environment::AppEnvironment;

use super::environment_gate::{Admission, GateError, with_oltp_home, with_planes};

/// Why [`admitted_home`] has no answer: a read that failed, by the step it
/// failed in.
#[derive(Debug)]
pub enum AdmittedHomeError {
    /// Reading the environment's planes ([`with_planes`]).
    Planes(sea_orm::DbErr),
    /// Deciding where its `ctx.oltp` lands ([`with_oltp_home`]).
    Home(sea_orm::DbErr),
}

/// The `ctx.oltp` home a function run in `environment` of `app` is admitted
/// to, decided exactly as the function gate decides it ([`with_planes`], then
/// [`with_oltp_home`]), or the refusal's message when the environment's planes
/// cannot be read. Public for the console's app-data browser, which reads what
/// the app's own code in that environment would read: `oxy-server`'s
/// `OltpAppDataStores` hands it to the admin console through its
/// `AppDataStores` port (custom-apps split C8-prep).
pub async fn admitted_home(
    (db, homes): (&DatabaseConnection, &dyn EnvBranchHomes),
    app: &entity::apps::Model,
    environment: &AppEnvironment,
) -> Result<Result<OltpHome, String>, AdmittedHomeError> {
    let admission = Admission {
        environment: ResolvedEnvironment {
            environment: environment.clone(),
            build_id: None,
        },
        policy: EnvPolicy::for_environment(environment.clone()),
    };
    let admission = match with_planes(db, admission, app).await {
        Ok(admission) => admission,
        Err(GateError::Refused(refused)) => return Ok(Err(refused.message())),
        Err(GateError::Db(e)) => return Err(AdmittedHomeError::Planes(e)),
    };
    let admission = with_oltp_home((db, homes), admission, app)
        .await
        .map_err(AdmittedHomeError::Home)?;
    Ok(Ok(admission.policy.oltp_home().clone()))
}
