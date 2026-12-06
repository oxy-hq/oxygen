//! Moving an app's production pointer on a caller's behalf, as the object a
//! caller that is not the publish saga calls it through.
//!
//! Two consoles move production through the saga's functions, which are in
//! `oxy-api-custom-apps`' publish group (and, after the custom-apps split C10,
//! in `oxy-api-custom-apps-publish`, which only `oxy-server` may depend on):
//!
//! - The **partner console** (`oxy-api-tenancy`) publishes and unpublishes a
//!   managed client's app ([`AppLifecycle::publish`], [`AppLifecycle::unpublish`]).
//! - The **staff console** (`oxy-api-custom-apps`' admin group) makes an app
//!   live, unpublishes it, rolls it back, and does each for a batch (the rest of
//!   the trait, custom-apps split C10a).
//!
//! One surface crate may not depend on another (rule S3 in
//! `internal-docs/domain-boundaries.md`), so the saga's side of the call is this
//! port: defined here, below both, implemented by the publish group
//! (`app_lifecycle::Lifecycle`), and handed to each console by the composition
//! root (`oxy-server`): to the partner routes as an `Extension`, to the staff
//! console as a required field of its state.
//!
//! The staff console's methods answer with plain refusal parts ([`AppOpError`]),
//! which the console renders ([`PromoteRefusal`]); the partner console's
//! `publish` still answers with a rendered `Response` (crate-tiers.md, D6).

use async_trait::async_trait;
use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use entity::{app_builds, apps};
use sea_orm::DatabaseConnection;
use serde_json::Value;
use uuid::Uuid;

use oxy_shared::custom_app_environment::AppEnvironment;

use crate::audit::{self, AuditEntry, RequestActor};

/// Make an app live to its viewers, take it out of view, or roll it back, as a
/// console asks. The saga's order, refusals and audit rows are its own: each
/// method is one call the console made to it directly before C10a.
#[async_trait]
pub trait AppLifecycle: Send + Sync {
    /// Repoint production at the draft build under the app's row lock, stamping
    /// `last_promoted_*` and dropping the per-app caches, recording the audit
    /// row as the CALLER's own (the partner console writes its own
    /// `partner.app.*` row beside the move). A refusal is returned whole as the
    /// response the staff console answers with, body included: a draft a
    /// sandbox agent token published is `409 draft_published_by_agent`.
    async fn publish(
        &self,
        db: &DatabaseConnection,
        app_id: Uuid,
        actor: &RequestActor,
    ) -> Result<apps::Model, Response>;

    /// Take production's build away (no dangling pointer) under the same lock,
    /// the caller recording its own audit row. Every failure is the bare status
    /// it always was. The staff console's *Unpublish* calls it too.
    async fn unpublish(
        &self,
        db: &DatabaseConnection,
        app_id: Uuid,
        actor: &RequestActor,
    ) -> Result<apps::Model, StatusCode>;

    /// The staff console's *Make Live*: production moves to the draft, past the
    /// promote checks gate when `checks` carries an override. The caller
    /// records its own `app.published` row ([`Self::published_entry`]).
    async fn make_live(
        &self,
        db: &DatabaseConnection,
        app_id: Uuid,
        actor: &RequestActor,
        checks: ConsoleChecks<'_>,
    ) -> Result<apps::Model, AppOpError>;

    /// One id of the console's batch publish: [`Self::make_live`], with the
    /// move writing the `app.published` row in its own transaction.
    async fn batch_publish(
        &self,
        db: &DatabaseConnection,
        app_id: Uuid,
        actor: &RequestActor,
        checks: ConsoleChecks<'_>,
    ) -> Result<apps::Model, AppOpError>;

    /// One id of the console's batch *promote latest*: production moves to the
    /// app's newest build, the move writing the `app.promoted` row.
    async fn batch_promote_latest(
        &self,
        db: &DatabaseConnection,
        app_id: Uuid,
        actor: &RequestActor,
        checks: ConsoleChecks<'_>,
    ) -> Result<apps::Model, AppOpError>;

    /// One id of the console's batch unpublish, the move writing the
    /// `app.unpublished` row.
    async fn batch_unpublish(
        &self,
        db: &DatabaseConnection,
        app_id: Uuid,
        actor: &RequestActor,
    ) -> Result<apps::Model, AppOpError>;

    /// The console's rollback of `app`'s production to `build`, one of its
    /// builds: the promote checks asked (past them with `override_reason`),
    /// then the one production move. Writes no audit row: the console records
    /// it with [`Self::record_rollback`] once the rest of its answer is read.
    async fn rollback(
        &self,
        db: &DatabaseConnection,
        actor: &RequestActor,
        target: (&apps::Model, &app_builds::Model),
        override_reason: Option<&str>,
    ) -> Result<ConsoleMoved, PromoteRefusal>;

    /// The `app.rolled_back` row of a [`Self::rollback`] that moved production
    /// to `builds.0` from `builds.1`. Best effort, as every row written after
    /// the move it records.
    async fn record_rollback(
        &self,
        db: &DatabaseConnection,
        actor: &RequestActor,
        rolled_back: &ConsoleMoved,
        builds: (Uuid, Option<Uuid>),
    );

    /// The `app.published` row of a *Make Live*, as the move itself writes it.
    fn published_entry(&self, actor: &RequestActor, app: &apps::Model) -> AuditEntry;

    /// The `app.unpublished` row of an *Unpublish*, as the move itself writes it.
    fn unpublished_entry(&self, actor: &RequestActor, app: &apps::Model) -> AuditEntry;

    /// `entry`, stamped as the app publish token (`oxypublish_`) `token`
    /// wrote it, with `detail` as the rest of its metadata. `token` is the
    /// token's id and, for an OIDC-minted one, the workflow identity it
    /// carries. The console's "run now" row asks it; the stamp is the saga's,
    /// defined once beside the publish row it also stamps (custom-apps split
    /// C10b-prep).
    async fn by_publish_token(
        &self,
        db: &DatabaseConnection,
        entry: AuditEntry,
        token: (Uuid, Option<&str>),
        detail: Value,
    ) -> AuditEntry;
}

/// What one of the staff console's production moves asks of the promote
/// checks gate: the request's `override_checks` reason, and whether it came
/// with a publish token. The default asks nothing, and the move is held like
/// any other.
#[derive(Debug, Clone, Copy, Default)]
pub struct ConsoleChecks<'a> {
    /// The `override_checks.reason` the request carried, when it carried one.
    pub override_reason: Option<&'a str>,
    pub publish_token: bool,
}

/// A production move the console asked for, as it stands: the app's row after
/// it, and the listener problems that did not stop it.
#[derive(Debug, Clone)]
pub struct ConsoleMoved {
    pub app: apps::Model,
    pub warnings: Vec<String>,
}

/// Shared failure type for the console's single-app and batch moves, in plain
/// parts. `status` drives the one-shot routes' HTTP code; `message` names the
/// failure in a batch result row.
#[derive(Debug)]
pub struct AppOpError {
    pub status: StatusCode,
    pub message: String,
    /// The code of a refusal a client branches on: `draft_published_by_agent`,
    /// or one the production move added (`staging_never_served`,
    /// `migration_failed`). `None` for every failure that was always a bare
    /// status.
    pub code: Option<&'static str>,
    /// The JSON body of a refusal that answers with its own: a build a sandbox
    /// agent token published, built by the saga.
    pub body: Option<Box<Value>>,
}

impl AppOpError {
    pub fn of(status: StatusCode, message: impl Into<String>) -> Self {
        Self {
            status,
            message: message.into(),
            code: None,
            body: None,
        }
    }

    pub fn coded(status: StatusCode, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code: Some(code),
            ..Self::of(status, message)
        }
    }

    pub fn not_found() -> Self {
        Self::of(StatusCode::NOT_FOUND, "App not found.")
    }

    pub fn internal() -> Self {
        Self::of(StatusCode::INTERNAL_SERVER_ERROR, "Internal server error.")
    }

    /// A build can't be promoted because its recorded validation status is not
    /// `passed` (the validator-can't-be-bypassed gate).
    pub fn validation_failed(detail: impl Into<String>) -> Self {
        Self::of(StatusCode::UNPROCESSABLE_ENTITY, detail)
    }

    /// The code of a refusal that has one; `None` for every failure that was
    /// always a status and a sentence.
    pub fn code(&self) -> Option<&'static str> {
        self.code
    }
}

/// What a promote or a rollback route refuses with: the bare status it has
/// always answered, a refusal with its own JSON body (a build a sandbox agent
/// token published: `409 draft_published_by_agent`), or a refusal the one
/// production move added (`staging_never_served`, `migration_failed`) as
/// `{"code","error","message"}`. One type, so a route gains a coded answer
/// without its other answers changing by a byte.
#[derive(Debug)]
pub enum PromoteRefusal {
    Status(StatusCode),
    Body {
        status: StatusCode,
        body: Box<Value>,
    },
    Coded {
        status: StatusCode,
        code: &'static str,
        message: String,
    },
}

impl From<StatusCode> for PromoteRefusal {
    fn from(status: StatusCode) -> Self {
        Self::Status(status)
    }
}

/// What a one-shot promote route answers: the bare status it always did, or,
/// for a refusal with a body or a code, its JSON body.
impl From<AppOpError> for PromoteRefusal {
    fn from(failure: AppOpError) -> Self {
        match (failure.body, failure.code) {
            (Some(body), _) => Self::Body {
                status: failure.status,
                body,
            },
            (None, Some(code)) => Self::Coded {
                status: failure.status,
                code,
                message: failure.message,
            },
            (None, None) => Self::Status(failure.status),
        }
    }
}

impl IntoResponse for PromoteRefusal {
    fn into_response(self) -> Response {
        match self {
            Self::Status(status) => status.into_response(),
            Self::Body { status, body } => (status, Json(*body)).into_response(),
            Self::Coded {
                status,
                code,
                message,
            } => {
                let body = serde_json::json!({ "code": code, "error": code, "message": message });
                (status, Json(body)).into_response()
            }
        }
    }
}

/// `entry` — whose actor is the request's, or the expiry's — about the
/// sandbox `environment` of `app`. Every row a custom app's environment
/// writes about itself (a sandbox's create, delete, reset and planes, an
/// environment's schedules, a sandbox publish) is scoped by this one builder,
/// so the rows of both groups of `oxy-api-custom-apps` that write them
/// (environments and publish) stay identical (custom-apps split B7c).
pub fn scoped(
    entry: audit::AuditEntry,
    app: &apps::Model,
    environment: &AppEnvironment,
) -> audit::AuditEntry {
    entry
        .org(app.org_id)
        .workspace(app.project_id)
        .target(
            "custom_app_environment",
            format!("{}/{environment}", app.id),
            format!("{}/{environment}", app.slug),
        )
        .environment(environment.name())
}
