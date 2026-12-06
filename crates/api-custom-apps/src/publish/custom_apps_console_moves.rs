//! The console's moves of one app's production pointer: *Make Live*
//! ([`publish_one`], [`publish_one_asking`]), *Unpublish* ([`unpublish_one`])
//! and *promote latest* ([`promote_latest_one`]), and the one error they share
//! ([`AppOpError`]). The admin console's single and batch handlers and the
//! partner console's port (`app_lifecycle`) call them; each goes through the
//! one production-pointer function (`custom_apps_promote::move_production_audited`)
//! or its unpublish twin. Moved here from `admin::apps::ops` (custom-apps split
//! B6b) unchanged, so the saga's entry points live with the saga.

use axum::http::StatusCode;
use chrono::Utc;
use entity::apps;
use entity::prelude::{AppBuilds, Apps};
use oxy_custom_apps::promotion::AuditedBy;
use oxy_custom_apps::publisher::Publisher;
use oxy_surface_core::audit::{self, RequestActor};
use oxy_surface_core::custom_app_environment::AppEnvironment;
use sea_orm::ActiveModelTrait;
use sea_orm::ActiveValue;
use sea_orm::ColumnTrait;
use sea_orm::DatabaseConnection;
use sea_orm::EntityTrait;
use sea_orm::QueryFilter;
use sea_orm::QueryOrder;
use sea_orm::TransactionTrait;
use uuid::Uuid;

use crate::custom_apps_agent_built::{self as agent_built, AgentBuilt, PromoteRefusal};
use crate::custom_apps_environments::{self, EnvAction};
use crate::custom_apps_promote::audit::published_entry;
use crate::custom_apps_promote::{
    self as promote, BuildRef, MoveAudit, MoveChecks, MoveRow, ProductionMove, PromoteError,
};

/// Shared failure type for the single-app and batch mutation paths. `status`
/// drives the one-shot routes' HTTP code; `message` names the failure in a
/// batch result row.
pub struct AppOpError {
    pub status: StatusCode,
    pub(crate) message: String,
    /// Set for a promote of a build a sandbox agent token published
    /// (`custom_apps_agent_built`), whose body is its own.
    pub(super) agent_built: Option<Box<AgentBuilt>>,
    /// The code of a refusal a client branches on that the production move
    /// added (`custom_apps_promote`): `staging_never_served`,
    /// `migration_failed`. `None` for every failure that was always a bare
    /// status.
    pub(crate) code: Option<&'static str>,
}

impl AppOpError {
    pub(crate) fn of(status: StatusCode, message: impl Into<String>) -> Self {
        Self {
            status,
            message: message.into(),
            agent_built: None,
            code: None,
        }
    }

    fn coded(status: StatusCode, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code: Some(code),
            ..Self::of(status, message)
        }
    }

    pub(crate) fn not_found() -> Self {
        Self::of(StatusCode::NOT_FOUND, "App not found.")
    }

    pub(crate) fn internal() -> Self {
        Self::of(StatusCode::INTERNAL_SERVER_ERROR, "Internal server error.")
    }

    /// A build can't be promoted because its recorded validation status is not
    /// `passed` (the validator-can't-be-bypassed gate).
    fn validation_failed(detail: impl Into<String>) -> Self {
        Self::of(StatusCode::UNPROCESSABLE_ENTITY, detail)
    }

    /// A build can't be promoted because a sandbox agent token published it
    /// and nobody has approved it: `409 draft_published_by_agent`.
    fn agent_built(built: AgentBuilt) -> Self {
        Self {
            status: StatusCode::CONFLICT,
            message: built.message(),
            agent_built: Some(Box::new(built)),
            code: None,
        }
    }

    /// The code of a refusal that has one; `None` for every failure that was
    /// always a status and a sentence.
    pub(crate) fn code(&self) -> Option<&'static str> {
        match &self.agent_built {
            Some(_) => Some(agent_built::PROMOTE_REFUSED),
            None => self.code,
        }
    }
}

/// What a one-shot promote route answers: the bare status it always did — or,
/// for a coded refusal, its JSON body.
impl From<AppOpError> for PromoteRefusal {
    fn from(failure: AppOpError) -> Self {
        match (failure.agent_built, failure.code) {
            (Some(built), _) => Self::AgentBuilt(built),
            (None, Some(code)) => Self::Coded {
                status: failure.status,
                code,
                message: failure.message,
            },
            (None, None) => Self::Status(failure.status),
        }
    }
}

/// A refused production move, as the console's promote paths have always
/// answered what they share with it — a failed validation a bare `422`, a
/// missing app `404`, a token's build its coded `409` — and with a code for
/// what the move added: invariant 1 (`409 staging_never_served`) and a failed
/// migration (`migration_failed`, the migration's own status).
impl From<PromoteError> for AppOpError {
    fn from(refused: PromoteError) -> Self {
        let validation = |b: &promote::Blocker| b.code == promote::error::VALIDATION_NOT_PASSED;
        match refused {
            PromoteError::AgentBuilt(built) => Self::agent_built(*built),
            PromoteError::Blocked(blockers) if blockers.iter().any(validation) => {
                let detail = blockers
                    .iter()
                    .find(|b| validation(b))
                    .map(|b| b.message.clone());
                Self::validation_failed(detail.unwrap_or_default())
            }
            PromoteError::EventListenersBroken(messages) => Self::coded(
                StatusCode::CONFLICT,
                promote::error::EVENT_LISTENERS_BROKEN,
                format!(
                    "refused: {} The console cannot override this: if you mean to break them, \
                     ship with `oxyc publish --break-listeners` (or `oxyc promote --break-listeners`).",
                    messages.join(" ")
                ),
            ),
            PromoteError::AppNotFound => Self::not_found(),
            PromoteError::BuildNotFound(_) => Self::validation_failed(
                "build not found — cannot promote a missing build to live".to_string(),
            ),
            PromoteError::Internal(_) => Self::internal(),
            other => Self::coded(other.status(), other.code(), other.to_string()),
        }
    }
}

/// Core publish mutation shared by [`publish_app`] and [`batch_publish_apps`]
/// (and the partner console's promote): production moves to the current
/// draft build through the one production-pointer function
/// (`custom_apps_promote::move_production`) — invariant 1 under the app's row
/// lock, the build's pending migrations applied first — which stamps
/// `published_at` and the promoter and drops the app-resolution cache. The
/// draft already being live is not a refusal: the console's "Re-publish"
/// re-stamps it. An app with no draft has no pointer to move and is only
/// stamped published, as before.
pub async fn publish_one(
    (db, publisher): (&DatabaseConnection, &Publisher),
    id: Uuid,
    actor: &RequestActor,
    audited_by: AuditedBy,
) -> Result<apps::Model, AppOpError> {
    publish_one_asking(
        (db, publisher),
        id,
        actor,
        audited_by,
        MoveChecks::default(),
    )
    .await
}

/// [`publish_one`] for a request that may carry `override_checks`
/// (`custom_apps_promote::checks_override`): decided for the app once its
/// row is read, carried by the move, and audited by it.
pub async fn publish_one_asking(
    (db, publisher): (&DatabaseConnection, &Publisher),
    id: Uuid,
    actor: &RequestActor,
    audited_by: AuditedBy,
    checks: MoveChecks<'_>,
) -> Result<apps::Model, AppOpError> {
    let row = Apps::find_by_id(id)
        .one(db)
        .await
        .map_err(|e| {
            tracing::error!("publish_one {id} load failed: {e}");
            AppOpError::internal()
        })?
        .ok_or_else(AppOpError::not_found)?;
    let draft = custom_apps_environments::pointer(db, id, &AppEnvironment::Staging)
        .await
        .map_err(|e| {
            tracing::error!("publish_one {id} staging read failed: {e}");
            AppOpError::internal()
        })?;
    if draft.is_none() {
        return stamp_published(db, row, actor, audited_by).await;
    }
    let checks = checks.ask(db, actor, &row).await?;
    // The draft is named again under the app's row lock, so a draft publish
    // landing after the read above is the build this makes live.
    let mv = ProductionMove {
        app_id: id,
        build: BuildRef::Draft,
        action: EnvAction::Promote,
        actor: Some(actor.id),
        actor_via: promote::second_person::via_of(&actor.user),
        expect_current: None,
        refuse_same: false,
        break_listeners: false,
        checks,
    };
    // The global access cache is invalidated ONCE by the caller (a batch
    // would otherwise do N full global invalidations).
    let audit = MoveAudit::of(audited_by, actor, MoveRow::Published);
    let moved = promote::move_production_audited(db, publisher, &mv, audit.as_ref())
        .await
        .map_err(|e| {
            tracing::warn!("publish_one {id} refused: {e}");
            AppOpError::from(e)
        })?;
    Ok(moved.app)
}

/// *Make Live* of an app with no build: no pointer moves, the app is stamped
/// published (and its promoter) so the customer-facing gate flips.
async fn stamp_published(
    db: &DatabaseConnection,
    row: apps::Model,
    actor: &RequestActor,
    audited_by: AuditedBy,
) -> Result<apps::Model, AppOpError> {
    let id = row.id;
    let now = Utc::now().fixed_offset();
    let mut active: apps::ActiveModel = row.into();
    active.published_at = ActiveValue::Set(Some(now));
    active.last_promoted_by = ActiveValue::Set(Some(actor.id));
    active.last_promoted_at = ActiveValue::Set(Some(now));
    active.updated_at = ActiveValue::Set(now);
    let txn = db.begin().await.map_err(|e| {
        tracing::error!("publish_one {id} begin failed: {e}");
        AppOpError::internal()
    })?;
    let updated = active.update(&txn).await.map_err(|e| {
        tracing::error!("publish_one {id} update failed: {e}");
        AppOpError::internal()
    })?;
    if audited_by == AuditedBy::Move {
        audit::record_in_txn(&txn, published_entry(actor, &updated))
            .await
            .map_err(|e| {
                tracing::error!("publish_one {id} audit failed: {e}");
                AppOpError::internal()
            })?;
    }
    txn.commit().await.map_err(|e| {
        tracing::error!("publish_one {id} commit failed: {e}");
        AppOpError::internal()
    })?;
    // The serve path caches the `apps` row itself (`published_at`).
    crate::custom_apps_cache::invalidate_app_resolution_cache();
    Ok(updated)
}

/// Core unpublish mutation shared by [`unpublish_app`] and
/// [`batch_unpublish_apps`]. Nulls `published_at` + the published channel
/// pointer; the bundle bytes stay untouched.
pub async fn unpublish_one(
    db: &DatabaseConnection,
    id: Uuid,
    actor: &RequestActor,
    audited_by: AuditedBy,
) -> Result<apps::Model, AppOpError> {
    // The pointer, its `production` mirror and the event move together under
    // the app's row lock (`custom_apps_promote::unpublish`). The global access
    // cache is invalidated ONCE by the caller (a batch would otherwise do N
    // full global invalidations).
    let audit_as = (audited_by == AuditedBy::Move).then_some(actor);
    promote::unpublish::unpublish_audited(db, id, Some(actor.id), audit_as)
        .await
        .map_err(|e| {
            tracing::warn!("unpublish_one {id} refused: {e}");
            AppOpError::from(e)
        })
}

/// Core "promote to latest" shared by [`batch_promote_latest_apps`]: move
/// production to the app's newest build, whatever served it — through the one
/// production-pointer function like every other promote, so the newest build
/// is refused `409 staging_never_served` (invariant 1) when staging never
/// served it, as a sandbox's build is, and its pending migrations are applied
/// first. An app with no builds is a per-item failure, not a fatal one. (The
/// environments design rules this route out, §11 #7; until the console's
/// Environments panel replaces it, it stays and holds to the same rule.)
pub(crate) async fn promote_latest_one(
    (db, publisher): (&DatabaseConnection, &Publisher),
    id: Uuid,
    actor: &RequestActor,
    audited_by: AuditedBy,
    checks: MoveChecks<'_>,
) -> Result<apps::Model, AppOpError> {
    let row = Apps::find_by_id(id)
        .one(db)
        .await
        .map_err(|e| {
            tracing::error!("promote_latest_one {id} load failed: {e}");
            AppOpError::internal()
        })?
        .ok_or_else(AppOpError::not_found)?;
    let checks = checks.ask(db, actor, &row).await?;
    // The newest build is named under the lock too; this only reports an
    // app with none as the per-item failure it always was.
    AppBuilds::find()
        .filter(entity::app_builds::Column::AppId.eq(id))
        .order_by_desc(entity::app_builds::Column::CreatedAt)
        .one(db)
        .await
        .map_err(|e| {
            tracing::error!("promote_latest_one {id} build lookup failed: {e}");
            AppOpError::internal()
        })?
        .ok_or_else(|| AppOpError::of(StatusCode::UNPROCESSABLE_ENTITY, "No builds to promote."))?;
    let mv = ProductionMove {
        app_id: id,
        build: BuildRef::Newest,
        action: EnvAction::Promote,
        actor: Some(actor.id),
        actor_via: promote::second_person::via_of(&actor.user),
        expect_current: None,
        refuse_same: false,
        break_listeners: false,
        checks,
    };
    let audit = MoveAudit::of(audited_by, actor, MoveRow::Promoted);
    let moved = promote::move_production_audited(db, publisher, &mv, audit.as_ref())
        .await
        .map_err(|e| {
            tracing::warn!("promote_latest_one {id} refused: {e}");
            AppOpError::from(e)
        })?;
    Ok(moved.app)
}

#[cfg(test)]
#[path = "custom_apps_console_moves_tests.rs"]
mod tests;
