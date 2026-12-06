//! The staff console's publish and unpublish, as the port the partner console
//! calls (`oxy_surface_core::app_lifecycle::AppLifecycle`).

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use entity::apps;
use oxy_custom_apps::publisher::Publisher;
use oxy_surface_core::app_lifecycle::{AppLifecycle, LifecycleFuture};
use oxy_surface_core::audit::RequestActor;
use sea_orm::DatabaseConnection;
use uuid::Uuid;

use crate::custom_apps_agent_built::PromoteRefusal;
use crate::custom_apps_console_moves::{publish_one, unpublish_one};
use oxy_custom_apps::promotion::AuditedBy;

/// [`publish_one`] / [`unpublish_one`] with the caller recording its own audit
/// row; a publish runs its steps through `publisher` (domain CA3).
pub struct Lifecycle {
    pub publisher: Publisher,
}

impl AppLifecycle for Lifecycle {
    fn publish<'a>(
        &'a self,
        db: &'a DatabaseConnection,
        app_id: Uuid,
        actor: &'a RequestActor,
    ) -> LifecycleFuture<'a, Result<apps::Model, Response>> {
        Box::pin(async move {
            publish_one((db, &self.publisher), app_id, actor, AuditedBy::Caller)
                .await
                .map_err(|e| PromoteRefusal::from(e).into_response())
        })
    }

    fn unpublish<'a>(
        &'a self,
        db: &'a DatabaseConnection,
        app_id: Uuid,
        actor: &'a RequestActor,
    ) -> LifecycleFuture<'a, Result<apps::Model, StatusCode>> {
        Box::pin(async move {
            unpublish_one(db, app_id, actor, AuditedBy::Caller)
                .await
                .map_err(|e| e.status)
        })
    }
}
