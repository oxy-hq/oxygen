//! An app's inbound mail, from the console (`internal-docs/2026-12-11-document-intake-design.md`
//! §5.3, §6): what its address is, a test delivery, and the held messages.
//!
//! ```text
//! GET    /{id}/mail                         address, the function, who may send
//! POST   /{id}/mail                         a test delivery (raw message/rfc822)
//! POST   /{id}/mail/senders                 allow a sender ({"pattern"})
//! DELETE /{id}/mail/senders/{sender_id}     stop allowing one
//! GET    /{id}/mail/held                    held messages, newest first
//! POST   /{id}/mail/held/{mail_id}/release  deliver a held message ({"allow"?})
//! DELETE /{id}/mail/held/{mail_id}          discard one
//! POST   /{id}/mail/messages/search         every message, by state or words
//! GET    /{id}/mail/messages/{mail_id}      one message, as plain text
//! GET    /{id}/mail/messages/{mail_id}/attachments/{n}  one file of it
//! POST   /{id}/mail/messages/{mail_id}/run  run the function on it again
//! GET    /{id}/mail/counts                  the last day and week
//! POST   /{id}/mail/senders/check           would this sender's mail be held?
//! ```
//!
//! Every route takes `?environment=` and admits the caller as `POST
//! …/functions/{name}/runs` does ([`environment_scope::resolve`]): a person
//! with reach to the environment, a sandbox agent token in its own sandbox
//! only, and never a publish token outside production. The test delivery
//! refuses production: real mail is what production takes, and a staff-made
//! message would arrive as a verified one. The work is the intake's
//! ([`MailIntake`]); a handler parses, admits and answers.

use std::sync::Arc;

use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use entity::apps;
use oxy_access::platform_access::PlatformActionSpecs;
use oxy_authn::types::AppPublishTokenAuth;
use oxy_custom_apps::storage::mail_senders::{self, MailSender};
use oxy_custom_apps::storage::{held_mail, mail_log};
use oxy_custom_apps_runtime::function_manifest::function_mail_contract;
use oxy_custom_apps_runtime::mail_intake::{
    HeldMail, MailError, MailIntake, MailOutcome, MailRequest, MailTarget, Verdicts, address_of,
};
use oxy_surface_core::audit::{self, AuditEntry, RequestActor};
use oxy_surface_core::custom_app_environment::AppEnvironment;
use sea_orm::{ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::environment_scope::{self, ScopeError};

mod counts;
mod listing;
mod messages;
mod runs;
mod sender_check;
mod senders;

pub use counts::{MailCounts, Tally};
pub use listing::{Filter, Found, MailMessage, State as MessageState};
pub use messages::{
    MailDetail, Search, count_messages, download_attachment, open_message, run_message,
    search_messages,
};
pub use sender_check::{SenderCheck, check_sender};
pub use senders::{AddSender, Allow, add_sender, remove_sender};

/// The largest message a test delivery takes.
pub const MAX_TEST_MESSAGE_BYTES: usize = 30 * 1024 * 1024;

#[derive(Debug, Deserialize)]
pub struct MailQuery {
    pub environment: Option<String>,
}

/// `GET /{id}/mail`.
#[derive(Debug, Serialize)]
pub struct MailInfo {
    /// Where mail for this environment is sent; `null` when no mail domain is
    /// configured or the address would not fit a DNS label.
    pub address: Option<String>,
    /// The function that takes the mail, in the build this environment serves.
    pub function: Option<String>,
    /// The manifest's `mail.allowFrom`.
    pub allow_from: Vec<String>,
    /// The senders a person added for this environment. Empty for a publish
    /// token, which reads the app's code and not who people added.
    pub added_senders: Vec<MailSender>,
}

/// What a test delivery or a release answers.
#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct MailAnswer {
    pub id: Option<String>,
    pub outcome: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
}

impl From<&MailOutcome> for MailAnswer {
    fn from(outcome: &MailOutcome) -> Self {
        Self {
            id: outcome.id().map(str::to_string),
            outcome: outcome.label(),
            reason: outcome.reason(),
            run_id: outcome.run_id().map(str::to_string),
        }
    }
}

/// A test delivery never goes to production.
pub(crate) fn refuse_production(environment: &AppEnvironment) -> Result<(), ScopeError> {
    if *environment == AppEnvironment::Production {
        return Err(ScopeError::new(
            StatusCode::CONFLICT,
            "production_refused",
            "a test message is never delivered to production: use staging or a sandbox, \
             or send real mail to the app's address",
        ));
    }
    Ok(())
}

/// The app and environment the request names, for a caller who may act in it.
async fn admitted(
    db: &DatabaseConnection,
    (id, raw): (Uuid, Option<&str>),
    (actor, marker): (&RequestActor, Option<&AppPublishTokenAuth>),
) -> Result<(apps::Model, AppEnvironment), ScopeError> {
    let app = environment_scope::load_app(db, id).await?;
    let environment = environment_scope::resolve(db, &app, &actor.user, marker, raw).await?;
    Ok((app, environment))
}

fn marker_of(
    marker: &Option<axum::Extension<AppPublishTokenAuth>>,
) -> Option<&AppPublishTokenAuth> {
    marker.as_ref().map(|axum::Extension(m)| m)
}

fn failed(e: MailError) -> ScopeError {
    match e {
        MailError::NotHeld(id) => ScopeError::new(
            StatusCode::NOT_FOUND,
            "not_held",
            format!("no held message {id}"),
        ),
        MailError::Failed(why) => ScopeError::internal("the mail intake failed", why),
        gone @ (MailError::NotKept(_) | MailError::Blocked(_)) => messages::gone(gone),
    }
}

/// The mail routes, merged into the console's router (and so behind its guards).
/// Postgres and the object store only — FleetOk. A test delivery carries a raw
/// message, so its POST takes the larger body limit.
pub(crate) fn routes() -> axum::Router<crate::OperateState> {
    use axum::routing::{delete, get, post};
    axum::Router::new()
        .route(
            "/{id}/mail",
            get(get_mail)
                .post(test_deliver)
                .route_layer(axum::extract::DefaultBodyLimit::max(MAX_TEST_MESSAGE_BYTES)),
        )
        .route("/{id}/mail/senders", post(add_sender))
        .route("/{id}/mail/senders/{sender_id}", delete(remove_sender))
        .route("/{id}/mail/held", get(list_held))
        .route("/{id}/mail/held/{mail_id}/release", post(release_held))
        .route("/{id}/mail/held/{mail_id}", delete(discard_held))
        .route("/{id}/mail/senders/check", post(check_sender))
        .route("/{id}/mail/counts", get(count_messages))
        .route("/{id}/mail/messages/search", post(search_messages))
        .route("/{id}/mail/messages/{mail_id}", get(open_message))
        .route("/{id}/mail/messages/{mail_id}/run", post(run_message))
        .route(
            "/{id}/mail/messages/{mail_id}/attachments/{n}",
            get(download_attachment),
        )
}

/// `GET /{id}/mail?environment=`.
pub async fn get_mail(
    (Path(id), Query(q)): (Path<Uuid>, Query<MailQuery>),
    actor: RequestActor,
    marker: Option<axum::Extension<AppPublishTokenAuth>>,
) -> Result<Json<MailInfo>, ScopeError> {
    let db = environment_scope::connect().await?;
    let (app, environment) = admitted(
        &db,
        (id, q.environment.as_deref()),
        (&actor, marker_of(&marker)),
    )
    .await?;
    let org = entity::organizations::Entity::find_by_id(app.org_id)
        .one(&db)
        .await
        .map_err(|e| ScopeError::internal("org lookup failed", e))?;
    let domain = oxy_host_dispatch::hosts::current().mail_in_domain.clone();
    let address = org
        .zip(domain)
        .and_then(|(org, domain)| address_of(&domain, &environment, &org.slug, &app.slug));
    let (function, allow_from) = match mail_function(&db, &app, &environment).await? {
        Some((name, allow_from)) => (Some(name), allow_from),
        None => (None, Vec::new()),
    };
    let added_senders = match marker_of(&marker) {
        Some(_) => Vec::new(),
        None => mail_senders::list(app.id, &environment)
            .await
            .map_err(|e| ScopeError::internal("listing allowed senders failed", e))?,
    };
    Ok(Json(MailInfo {
        address,
        function,
        allow_from,
        added_senders,
    }))
}

/// The function of `environment`'s build that takes mail, and its `allowFrom`.
async fn mail_function(
    db: &DatabaseConnection,
    app: &apps::Model,
    environment: &AppEnvironment,
) -> Result<Option<(String, Vec<String>)>, ScopeError> {
    let resolved = oxy_custom_apps::env_resolve::resolve_function_environment(db, app, environment)
        .await
        .map_err(|e| ScopeError::internal("environment lookup failed", e))?;
    let Some(build_id) = resolved.build_id else {
        return Ok(None);
    };
    let functions = entity::app_functions::Entity::find()
        .filter(entity::app_functions::Column::BuildId.eq(build_id))
        .all(db)
        .await
        .map_err(|e| ScopeError::internal("function lookup failed", e))?;
    Ok(functions.into_iter().find_map(|f| {
        let contract = function_mail_contract::<PlatformActionSpecs>(f.manifest_json.as_ref()?)?;
        Some((f.name, contract.allow_from))
    }))
}

/// `POST /{id}/mail?environment=`: a test delivery of the raw message in the
/// body, with every verdict `not_checked` and `test: true`.
pub async fn test_deliver(
    State(intake): State<Arc<dyn MailIntake>>,
    (Path(id), Query(q)): (Path<Uuid>, Query<MailQuery>),
    actor: RequestActor,
    marker: Option<axum::Extension<AppPublishTokenAuth>>,
    body: Bytes,
) -> Result<Json<MailAnswer>, ScopeError> {
    let db = environment_scope::connect().await?;
    let (app, environment) = admitted(
        &db,
        (id, q.environment.as_deref()),
        (&actor, marker_of(&marker)),
    )
    .await?;
    refuse_production(&environment)?;
    if body.is_empty() {
        return Err(ScopeError::new(
            StatusCode::BAD_REQUEST,
            "empty_message",
            "the body is the raw message (message/rfc822); it was empty",
        ));
    }
    let request = MailRequest {
        target: MailTarget::Environment {
            app_id: app.id,
            environment: environment.clone(),
        },
        raw: &body,
        verdicts: Verdicts::default(),
        source_id: None,
        received_at: chrono::Utc::now(),
        test: true,
        released_by: None,
        hold_when_paused: false,
    };
    let outcome = intake.receive(&db, request).await.map_err(failed)?;
    audit_staff(
        &db,
        &actor,
        (&app, &environment),
        ("app.mail.test_delivered", &outcome),
    )
    .await;
    Ok(Json(MailAnswer::from(&outcome)))
}

/// `GET /{id}/mail/held?environment=`: the held messages, newest first.
pub async fn list_held(
    (Path(id), Query(q)): (Path<Uuid>, Query<MailQuery>),
    actor: RequestActor,
    marker: Option<axum::Extension<AppPublishTokenAuth>>,
) -> Result<Json<Vec<HeldMail>>, ScopeError> {
    let db = environment_scope::connect().await?;
    let (app, environment) = admitted(
        &db,
        (id, q.environment.as_deref()),
        (&actor, marker_of(&marker)),
    )
    .await?;
    let metas = held_mail::list_meta(app.id, &environment)
        .await
        .map_err(|e| ScopeError::internal("listing held mail failed", e))?;
    let held = metas
        .iter()
        .filter_map(|bytes| serde_json::from_slice::<HeldMail>(bytes).ok())
        .collect();
    Ok(Json(held))
}

/// `POST /{id}/mail/held/{mail_id}/release?environment=`. A body of
/// `{"allow": "sender" | "domain"}` allows the message's sender first, and a
/// refusal of that releases nothing.
pub async fn release_held(
    State(intake): State<Arc<dyn MailIntake>>,
    (Path((id, mail_id)), Query(q)): (Path<(Uuid, String)>, Query<MailQuery>),
    actor: RequestActor,
    marker: Option<axum::Extension<AppPublishTokenAuth>>,
    body: Bytes,
) -> Result<Json<MailAnswer>, ScopeError> {
    let db = environment_scope::connect().await?;
    let (app, environment) = admitted(
        &db,
        (id, q.environment.as_deref()),
        (&actor, marker_of(&marker)),
    )
    .await?;
    require_mail_id(&mail_id)?;
    if let Some(allow) = senders::release_allow(&body)? {
        senders::allow_held_sender(&db, &actor, (&app, &environment), (&mail_id, allow)).await?;
    }
    let outcome = intake
        .release(&db, (app.id, &environment), &mail_id, actor.user.id)
        .await
        .map_err(failed)?;
    audit_staff(
        &db,
        &actor,
        (&app, &environment),
        ("app.mail.released", &outcome),
    )
    .await;
    Ok(Json(MailAnswer::from(&outcome)))
}

/// `DELETE /{id}/mail/held/{mail_id}?environment=`.
pub async fn discard_held(
    (Path((id, mail_id)), Query(q)): (Path<(Uuid, String)>, Query<MailQuery>),
    actor: RequestActor,
    marker: Option<axum::Extension<AppPublishTokenAuth>>,
) -> Result<StatusCode, ScopeError> {
    let db = environment_scope::connect().await?;
    let (app, environment) = admitted(
        &db,
        (id, q.environment.as_deref()),
        (&actor, marker_of(&marker)),
    )
    .await?;
    require_mail_id(&mail_id)?;
    let held = held_mail::get_meta(app.id, &environment, &mail_id)
        .await
        .map_err(|e| ScopeError::internal("reading held mail failed", e))?;
    if held.is_none() {
        return Err(failed(MailError::NotHeld(mail_id)));
    }
    held_mail::delete(app.id, &environment, &mail_id)
        .await
        .map_err(|e| ScopeError::internal("discarding held mail failed", e))?;
    let discarded = &mail_log::LogState::Discarded;
    if let Err(e) = mail_log::set_state(app.id, &environment, &mail_id, discarded).await {
        tracing::warn!(app_id = %app.id, %mail_id, error = %e, "mail in: a discard was not logged");
    }
    let entry = entry(&actor, "app.mail.discarded", (&app, &environment))
        .metadata(serde_json::json!({ "mail_id": mail_id }));
    audit::record_best_effort(&db, entry).await;
    Ok(StatusCode::NO_CONTENT)
}

fn require_mail_id(id: &str) -> Result<(), ScopeError> {
    if held_mail::is_mail_id(id) {
        return Ok(());
    }
    Err(failed(MailError::NotHeld(id.chars().take(64).collect())))
}

fn entry(
    actor: &RequestActor,
    action: &'static str,
    (app, environment): (&apps::Model, &AppEnvironment),
) -> AuditEntry {
    AuditEntry::for_request(actor, action)
        .org(app.org_id)
        .workspace(app.project_id)
        .target("custom_app", app.id.to_string(), app.slug.clone())
        .environment(environment.name())
}

/// The staff row of a test delivery or a release: who, which environment, the
/// mail id and the outcome; never a word of the message.
async fn audit_staff(
    db: &DatabaseConnection,
    actor: &RequestActor,
    target: (&apps::Model, &AppEnvironment),
    (action, outcome): (&'static str, &MailOutcome),
) {
    let entry = entry(actor, action, target).metadata(serde_json::json!({
        "outcome": outcome.label(),
        "mail_id": outcome.id(),
        "reason": outcome.reason(),
        "run_id": outcome.run_id(),
    }));
    audit::record_best_effort(db, entry).await;
}

impl IntoResponse for MailAnswer {
    fn into_response(self) -> Response {
        Json(self).into_response()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_test_delivery_to_production_is_refused_with_a_409() {
        let refused = refuse_production(&AppEnvironment::Production).expect_err("refused");
        assert_eq!(refused.status, StatusCode::CONFLICT);
        assert_eq!(refused.code, "production_refused");
        assert!(refuse_production(&AppEnvironment::Staging).is_ok());
        assert!(
            refuse_production(&AppEnvironment::Dev {
                handle: "a1".into()
            })
            .is_ok()
        );
    }

    #[test]
    fn an_answer_names_the_outcome_and_only_what_it_has() {
        let held = MailAnswer::from(&MailOutcome::Held {
            id: "m_1".into(),
            reason: oxy_custom_apps_runtime::mail_intake::HoldReason::Spam,
        });
        assert_eq!(
            serde_json::to_value(&held).unwrap(),
            serde_json::json!({ "id": "m_1", "outcome": "held", "reason": "spam" })
        );
        let delivered = MailAnswer::from(&MailOutcome::Delivered {
            id: "m_2".into(),
            run_id: "r".into(),
        });
        assert_eq!(
            serde_json::to_value(&delivered).unwrap(),
            serde_json::json!({ "id": "m_2", "outcome": "delivered", "run_id": "r" })
        );
        assert_eq!(
            serde_json::to_value(MailAnswer::from(&MailOutcome::Unreadable)).unwrap(),
            serde_json::json!({ "id": null, "outcome": "unreadable" })
        );
    }

    #[test]
    fn every_mail_route_answers_snake_case() {
        let info = serde_json::to_value(MailInfo {
            address: None,
            function: Some("receive".into()),
            allow_from: vec!["*@a.test".into()],
            added_senders: vec![MailSender {
                id: Uuid::nil(),
                pattern: "ap@v.test".into(),
                added_by: Uuid::nil(),
                added_at: chrono::DateTime::from_timestamp(0, 0).unwrap(),
            }],
        })
        .unwrap();
        assert_eq!(
            info,
            serde_json::json!({
                "address": null,
                "function": "receive",
                "allow_from": ["*@a.test"],
                "added_senders": [{
                    "id": Uuid::nil(),
                    "pattern": "ap@v.test",
                    "added_by": Uuid::nil(),
                    "added_at": "1970-01-01T00:00:00Z",
                }],
            })
        );
        let held = serde_json::to_value(HeldMail {
            id: "m_1".into(),
            from: Some("a@b.test".into()),
            from_name: None,
            subject: "s".into(),
            received_at: chrono::DateTime::from_timestamp(0, 0).unwrap(),
            reason: oxy_custom_apps_runtime::mail_intake::HoldReason::Spam,
            to: "x@y.test".into(),
            verdicts: Verdicts::default(),
            test: false,
            size: 1,
            attachment_count: 2,
        })
        .unwrap();
        for key in ["from_name", "received_at", "attachment_count"] {
            assert!(held.get(key).is_some(), "{key} missing from {held}");
        }
        assert!(held.get("fromName").is_none());
    }

    #[test]
    fn only_a_mail_id_reaches_the_store() {
        assert!(require_mail_id("m_01HXABC").is_ok());
        for bad in ["", "../x", "m_/../a", "m_ a"] {
            assert_eq!(
                require_mail_id(bad).expect_err(bad).status,
                StatusCode::NOT_FOUND
            );
        }
    }
}
