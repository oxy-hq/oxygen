//! The senders a person allows to mail an app's environment, beside the
//! manifest's `mail.allowFrom`: adding and removing one, and the `allow` a
//! release may carry. Admitted as every mail route is ([`super::admitted`]),
//! and audited with the pattern.

use axum::Json;
use axum::extract::{Path, Query};
use axum::http::StatusCode;
use entity::apps;
use oxy_authn::types::AppPublishTokenAuth;
use oxy_custom_apps::storage::held_mail;
use oxy_custom_apps::storage::mail_senders::{
    self, Added, MAX_SENDERS_PER_ENVIRONMENT, MailSender, PatternRefusal,
};
use oxy_custom_apps_runtime::mail_intake::{HeldMail, MailError};
use oxy_surface_core::audit::{self, RequestActor};
use oxy_surface_core::custom_app_environment::AppEnvironment;
use sea_orm::DatabaseConnection;
use serde::Deserialize;
use uuid::Uuid;

use super::{MailQuery, admitted, entry, failed, marker_of};
use crate::environment_scope::{self, ScopeError};

/// The body of `POST /{id}/mail/senders`.
#[derive(Debug, Deserialize)]
pub struct AddSender {
    pub pattern: String,
}

/// What a release allows beside delivering the message.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Allow {
    /// The message's From address.
    Sender,
    /// Everyone at its domain.
    Domain,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ReleaseBody {
    #[serde(default)]
    allow: Option<Allow>,
}

/// The `allow` of a release's body; a release with no body allows nothing.
pub(super) fn release_allow(body: &[u8]) -> Result<Option<Allow>, ScopeError> {
    if body.iter().all(u8::is_ascii_whitespace) {
        return Ok(None);
    }
    serde_json::from_slice::<ReleaseBody>(body)
        .map(|body| body.allow)
        .map_err(|_| {
            unprocessable(
                "invalid_release",
                r#"the body is empty, or {"allow": "sender"} or {"allow": "domain"}"#,
            )
        })
}

/// The pattern `allow` adds for a message from `from`, checked as a typed one is.
fn pattern_for(from: Option<&str>, allow: Allow) -> Result<String, ScopeError> {
    let from = from.ok_or_else(|| {
        unprocessable(
            "no_sender_address",
            "this message has no From address to allow",
        )
    })?;
    let raw = match (allow, from.rsplit_once('@')) {
        (Allow::Domain, Some((_, domain))) => format!("*@{domain}"),
        _ => from.to_string(),
    };
    checked(&raw)
}

pub(super) fn checked(raw: &str) -> Result<String, ScopeError> {
    mail_senders::parse_pattern(raw).map_err(|refusal| {
        let code = match refusal {
            PatternRefusal::Malformed => "invalid_sender",
            PatternRefusal::PublicProvider(_) => "public_domain",
        };
        unprocessable(code, refusal.to_string())
    })
}

fn unprocessable(code: &'static str, message: impl Into<String>) -> ScopeError {
    ScopeError::new(StatusCode::UNPROCESSABLE_ENTITY, code, message)
}

/// Allow `pattern` (already checked) in the environment, and audit it.
async fn allow_pattern(
    db: &DatabaseConnection,
    actor: &RequestActor,
    (app, environment): (&apps::Model, &AppEnvironment),
    pattern: &str,
) -> Result<(), ScopeError> {
    let added = mail_senders::add(app.id, environment, pattern, actor.user.id)
        .await
        .map_err(|e| ScopeError::internal("adding an allowed sender failed", e))?;
    match added {
        Added::Full => Err(unprocessable(
            "too_many_senders",
            format!("this list is full at {MAX_SENDERS_PER_ENVIRONMENT} senders: remove one first"),
        )),
        Added::Unchanged => Ok(()),
        Added::Stored(_) => {
            record(
                db,
                actor,
                (app, environment),
                ("app.mail.sender_allowed", pattern),
            )
            .await;
            Ok(())
        }
    }
}

async fn record(
    db: &DatabaseConnection,
    actor: &RequestActor,
    target: (&apps::Model, &AppEnvironment),
    (action, pattern): (&'static str, &str),
) {
    let entry = entry(actor, action, target).metadata(serde_json::json!({ "pattern": pattern }));
    audit::record_best_effort(db, entry).await;
}

/// Allow the sender of the held message `mail_id`, before it is released.
pub(super) async fn allow_held_sender(
    db: &DatabaseConnection,
    actor: &RequestActor,
    (app, environment): (&apps::Model, &AppEnvironment),
    (mail_id, allow): (&str, Allow),
) -> Result<(), ScopeError> {
    let meta = held_mail::get_meta(app.id, environment, mail_id)
        .await
        .map_err(|e| ScopeError::internal("reading held mail failed", e))?
        .ok_or_else(|| failed(MailError::NotHeld(mail_id.to_string())))?;
    let held: HeldMail = serde_json::from_slice(&meta)
        .map_err(|e| ScopeError::internal("reading held mail failed", e))?;
    let pattern = pattern_for(held.from.as_deref(), allow)?;
    allow_pattern(db, actor, (app, environment), &pattern).await
}

/// `POST /{id}/mail/senders?environment=`: allow a sender; answers the list.
pub async fn add_sender(
    (Path(id), Query(q)): (Path<Uuid>, Query<MailQuery>),
    actor: RequestActor,
    marker: Option<axum::Extension<AppPublishTokenAuth>>,
    Json(body): Json<AddSender>,
) -> Result<Json<Vec<MailSender>>, ScopeError> {
    let db = environment_scope::connect().await?;
    let (app, environment) = admitted(
        &db,
        (id, q.environment.as_deref()),
        (&actor, marker_of(&marker)),
    )
    .await?;
    let pattern = checked(&body.pattern)?;
    allow_pattern(&db, &actor, (&app, &environment), &pattern).await?;
    mail_senders::list(app.id, &environment)
        .await
        .map(Json)
        .map_err(|e| ScopeError::internal("listing allowed senders failed", e))
}

/// `DELETE /{id}/mail/senders/{sender_id}?environment=`.
pub async fn remove_sender(
    (Path((id, sender_id)), Query(q)): (Path<(Uuid, String)>, Query<MailQuery>),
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
    let removed = match Uuid::parse_str(&sender_id) {
        Ok(sender_id) => mail_senders::remove(app.id, &environment, sender_id)
            .await
            .map_err(|e| ScopeError::internal("removing an allowed sender failed", e))?,
        Err(_) => None,
    };
    let Some(sender) = removed else {
        return Err(ScopeError::new(
            StatusCode::NOT_FOUND,
            "unknown_sender",
            "no such allowed sender",
        ));
    };
    record(
        &db,
        &actor,
        (&app, &environment),
        ("app.mail.sender_removed", &sender.pattern),
    )
    .await;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
#[path = "senders_tests.rs"]
mod tests;
