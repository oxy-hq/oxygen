//! The publish entry points the tests drive, over the publisher `oxy-server`'s
//! seam builds (domain CA3, `crate::publisher`): the publish, the promote's
//! steps and the reconciles run exactly as the routes run them. In its own
//! file so `oxy-server`'s group, which includes fixtures that publish, can
//! include it too.

use oxy_api_custom_apps::custom_apps_publish::{
    self as real, PublishError, PublishInput, PublishResult, PublishTarget,
};

/// [`real::publish`]: the app's channels.
pub(crate) async fn publish(input: PublishInput) -> Result<PublishResult, PublishError> {
    real::publish(&crate::publisher(), input).await
}

/// [`real::publish_to`]: `target`.
#[allow(dead_code)]
pub(crate) async fn publish_to(
    input: PublishInput,
    target: PublishTarget,
) -> Result<PublishResult, PublishError> {
    real::publish_to(&crate::publisher(), input, target).await
}

/// The staff secret writes, over the same publisher: whose `ctx.env` cache a
/// write drops. Called as the routes call them, extractors first.
pub(crate) mod secrets {
    use axum::Json;
    use axum::extract::{Path, Query, State};
    use axum::http::StatusCode;
    use oxy_api_custom_apps::custom_apps_secrets::environment::EnvironmentQuery;
    use oxy_api_custom_apps::custom_apps_secrets::{self as real, SetSecretRequest};
    use oxy_authn::types::AppPublishTokenAuth;
    use oxy_server_authz::role_guards::WorkspaceAdmin;
    use oxy_surface_core::audit::RequestActor;
    use uuid::Uuid;

    type Marker = Option<axum::Extension<AppPublishTokenAuth>>;
    type Answer = Result<StatusCode, (StatusCode, String)>;

    /// [`real::admin_set`].
    pub(crate) async fn admin_set(
        app: Path<Uuid>,
        actor: RequestActor,
        marker: Marker,
        body: Json<SetSecretRequest>,
    ) -> Answer {
        real::admin_set(State(crate::publisher()), app, actor, marker, body).await
    }

    /// [`real::admin_delete`].
    pub(crate) async fn admin_delete(
        key: Path<(Uuid, String)>,
        environment: Query<EnvironmentQuery>,
        actor: RequestActor,
        marker: Marker,
    ) -> Answer {
        real::admin_delete(State(crate::publisher()), key, environment, actor, marker).await
    }

    /// [`real::workspace_set`].
    pub(crate) async fn workspace_set(
        guard: WorkspaceAdmin,
        app: Path<(Uuid, Uuid)>,
        actor: RequestActor,
        marker: Marker,
        body: Json<SetSecretRequest>,
    ) -> Answer {
        let guard = (guard, State(crate::publisher()));
        real::workspace_set(guard, app, actor, marker, body).await
    }
}
