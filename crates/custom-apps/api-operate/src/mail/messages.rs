//! The messages an app environment received: finding them, reading one, taking a
//! file from it, and running the function on it again. Admitted as every mail
//! route is ([`super::admitted`]); opening one, taking a file and a re-run are
//! audited with the mail id, never a word of the message.

use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::{StatusCode, header};
use axum::response::IntoResponse;
use oxy_authn::types::AppPublishTokenAuth;
use oxy_custom_apps::storage::{held_mail, mail_log};
use oxy_custom_apps_runtime::mail_intake::{MailError, MailIntake, Verdicts};
use oxy_custom_apps_runtime::mail_record::OpenedMail;
use oxy_surface_core::audit::{self, RequestActor};
use sea_orm::DatabaseConnection;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::counts::{self, MailCounts};
use super::listing::{self, Filter, Found, MailMessage, Target, Wanted};
use super::runs::{self, MailRun};
use super::{MailAnswer, MailQuery, admitted, audit_staff, entry, failed, marker_of};
use crate::environment_scope::{self, ScopeError};

type Marker = Option<axum::Extension<AppPublishTokenAuth>>;

const DEFAULT_LIMIT: usize = 50;
const MAX_LIMIT: usize = 100;
const MAX_WORDS_CHARS: usize = 200;

/// The body of `POST /{id}/mail/messages/search`. A body, not a query: what a
/// person looks for is often an address, and a URL is written down in too many
/// places.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Search {
    #[serde(default)]
    pub state: Option<Filter>,
    /// Part of the sender or the subject.
    #[serde(default)]
    pub q: Option<String>,
    /// The `next` of the answer before.
    #[serde(default)]
    pub cursor: Option<String>,
    #[serde(default)]
    pub limit: Option<usize>,
}

impl Search {
    fn wanted(self) -> Result<Wanted, ScopeError> {
        let words = self.q.unwrap_or_default().trim().to_lowercase();
        if let Some(cursor) = &self.cursor
            && held_mail::id_millis(cursor).is_none()
        {
            return Err(ScopeError::new(
                StatusCode::BAD_REQUEST,
                "invalid_cursor",
                "`cursor` is the `next` of an earlier answer",
            ));
        }
        Ok(Wanted {
            filter: self.state,
            words: words.chars().take(MAX_WORDS_CHARS).collect(),
            after: self.cursor,
            limit: self.limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT),
        })
    }
}

/// `POST /{id}/mail/messages/search?environment=`: every message, newest first.
/// Changes nothing.
pub async fn search_messages(
    (Path(id), Query(q)): (Path<Uuid>, Query<MailQuery>),
    actor: RequestActor,
    marker: Marker,
    Json(body): Json<Search>,
) -> Result<Json<Found>, ScopeError> {
    let db = environment_scope::connect().await?;
    let who = (&actor, marker_of(&marker));
    let (app, environment) = admitted(&db, (id, q.environment.as_deref()), who).await?;
    let wanted = body.wanted()?;
    listing::find(&db, (app.id, &environment), &wanted)
        .await
        .map(Json)
}

/// `GET /{id}/mail/counts?environment=`.
pub async fn count_messages(
    (Path(id), Query(q)): (Path<Uuid>, Query<MailQuery>),
    actor: RequestActor,
    marker: Marker,
) -> Result<Json<MailCounts>, ScopeError> {
    let db = environment_scope::connect().await?;
    let who = (&actor, marker_of(&marker));
    let (app, environment) = admitted(&db, (id, q.environment.as_deref()), who).await?;
    counts::count(&db, (app.id, &environment), chrono::Utc::now())
        .await
        .map(Json)
}

/// `GET /{id}/mail/messages/{mail_id}`.
#[derive(Debug, Serialize)]
pub struct MailDetail {
    #[serde(flatten)]
    pub message: MailMessage,
    pub to: String,
    pub verdicts: Verdicts,
    pub function: Option<String>,
    pub kept: bool,
    /// Plain text, whatever the message was written in.
    pub text: Option<String>,
    pub text_cut: bool,
    pub attachments: Vec<Attachment>,
    /// Newest first.
    pub runs: Vec<MailRun>,
}

#[derive(Debug, Serialize)]
pub struct Attachment {
    pub n: usize,
    pub name: String,
    pub content_type: String,
    pub size: u64,
    /// Why it cannot be downloaded.
    pub blocked: Option<String>,
}

pub async fn open_message(
    State(intake): State<Arc<dyn MailIntake>>,
    (Path((id, mail_id)), Query(q)): (Path<(Uuid, String)>, Query<MailQuery>),
    actor: RequestActor,
    marker: Marker,
) -> Result<Json<MailDetail>, ScopeError> {
    let db = environment_scope::connect().await?;
    let who = (&actor, marker_of(&marker));
    let (app, environment) = admitted(&db, (id, q.environment.as_deref()), who).await?;
    let target = (app.id, &environment);
    let opened = intake
        .open(target, &mail_id)
        .await
        .map_err(failed)?
        .ok_or_else(unknown_message)?;
    let state = state_of(&db, target, &mail_id).await?;
    let runs = runs::read(&db, &opened.record.run_ids)
        .await
        .map_err(|e| ScopeError::internal("reading mail runs failed", e))?;
    let opened_by = entry(&actor, "app.mail.opened", (&app, &environment))
        .metadata(serde_json::json!({ "mail_id": opened.record.id }));
    audit::record_best_effort(&db, opened_by).await;
    Ok(Json(detail(opened, state, runs)))
}

fn unknown_message() -> ScopeError {
    ScopeError::new(StatusCode::NOT_FOUND, "unknown_message", "no such message")
}

/// The state shown for message `mail_id`. One held before there was a log is
/// only in the held store.
async fn state_of(
    db: &DatabaseConnection,
    (app, environment): Target<'_>,
    mail_id: &str,
) -> Result<listing::State, ScopeError> {
    let logged = mail_log::find(app, environment, mail_id)
        .await
        .map_err(listing::unread)?;
    let entries: Vec<_> = logged.into_iter().collect();
    let states = listing::states_of(db, &entries, chrono::Utc::now()).await?;
    Ok(states.first().copied().unwrap_or(listing::State::Held))
}

fn detail(
    opened: OpenedMail,
    state: listing::State,
    mut runs: std::collections::HashMap<String, MailRun>,
) -> MailDetail {
    let record = opened.record;
    MailDetail {
        message: MailMessage::of(&record, state),
        to: record.to,
        verdicts: record.verdicts,
        function: record.function,
        kept: opened.kept,
        text: opened.text,
        text_cut: opened.text_cut,
        attachments: record
            .attachments
            .into_iter()
            .map(|part| Attachment {
                n: part.n,
                name: part.name,
                content_type: part.content_type,
                size: part.size,
                blocked: part.blocked,
            })
            .collect(),
        runs: record
            .run_ids
            .iter()
            .rev()
            .filter_map(|id| runs.remove(id))
            .collect(),
    }
}

/// `GET /{id}/mail/messages/{mail_id}/attachments/{n}?environment=`: one file, as
/// a download and never as a page: a sender chose its name, type and content.
pub async fn download_attachment(
    State(intake): State<Arc<dyn MailIntake>>,
    (Path((id, mail_id, n)), Query(q)): (Path<(Uuid, String, usize)>, Query<MailQuery>),
    actor: RequestActor,
    marker: Marker,
) -> Result<impl IntoResponse, ScopeError> {
    let db = environment_scope::connect().await?;
    let who = (&actor, marker_of(&marker));
    let (app, environment) = admitted(&db, (id, q.environment.as_deref()), who).await?;
    let file = intake
        .attachment((app.id, &environment), &mail_id, n)
        .await
        .map_err(failed)?;
    let taken = entry(&actor, "app.mail.attachment_taken", (&app, &environment))
        .metadata(serde_json::json!({ "mail_id": mail_id, "attachment": n }));
    audit::record_best_effort(&db, taken).await;
    let headers = [
        (header::CONTENT_TYPE, "application/octet-stream"),
        (header::CONTENT_DISPOSITION, "attachment"),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::CACHE_CONTROL, "private, no-store"),
    ];
    Ok((headers, file.bytes))
}

/// `POST /{id}/mail/messages/{mail_id}/run?environment=`: give the function a
/// message it failed on again.
pub async fn run_message(
    State(intake): State<Arc<dyn MailIntake>>,
    (Path((id, mail_id)), Query(q)): (Path<(Uuid, String)>, Query<MailQuery>),
    actor: RequestActor,
    marker: Marker,
) -> Result<Json<MailAnswer>, ScopeError> {
    let db = environment_scope::connect().await?;
    let who = (&actor, marker_of(&marker));
    let (app, environment) = admitted(&db, (id, q.environment.as_deref()), who).await?;
    let target = (app.id, &environment);
    require_failed(&db, target, &mail_id).await?;
    let outcome = intake
        .run_again(&db, target, &mail_id)
        .await
        .map_err(failed)?;
    let ran = ("app.mail.run_again", &outcome);
    audit_staff(&db, &actor, (&app, &environment), ran).await;
    Ok(Json(MailAnswer::from(&outcome)))
}

/// Only a message the function failed on is run again: twice over one it
/// finished could save it twice.
async fn require_failed(
    db: &DatabaseConnection,
    target: Target<'_>,
    mail_id: &str,
) -> Result<(), ScopeError> {
    let logged = mail_log::find(target.0, target.1, mail_id)
        .await
        .map_err(listing::unread)?;
    if logged.is_none() {
        return Err(unknown_message());
    }
    match state_of(db, target, mail_id).await? {
        listing::State::Failed => Ok(()),
        _ => Err(ScopeError::new(
            StatusCode::CONFLICT,
            "not_failed",
            "the function did not fail on this message, so it is not run again",
        )),
    }
}

/// The answer to a message, or a part of one, that is no longer there.
pub(super) fn gone(e: MailError) -> ScopeError {
    match e {
        MailError::Blocked(reason) => ScopeError::new(
            StatusCode::FORBIDDEN,
            "attachment_blocked",
            format!("this file cannot be downloaded: {reason}"),
        ),
        other => ScopeError::new(StatusCode::CONFLICT, "not_kept", format!("{other}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_search_is_bounded_and_its_cursor_checked() {
        let wanted = |body: serde_json::Value| {
            serde_json::from_value::<Search>(body)
                .expect("a body")
                .wanted()
        };
        let plain = wanted(serde_json::json!({})).unwrap();
        assert_eq!((plain.limit, plain.words.as_str()), (50, ""));
        let asked = wanted(serde_json::json!({
            "state": "held", "q": "  ACME Invoice ", "limit": 5000
        }))
        .unwrap();
        assert_eq!((asked.limit, asked.words.as_str()), (100, "acme invoice"));
        assert_eq!(asked.filter, Some(Filter::Held));
        assert_eq!(wanted(serde_json::json!({ "limit": 0 })).unwrap().limit, 1);
        for cursor in ["", "../x", "m_1"] {
            let refused = wanted(serde_json::json!({ "cursor": cursor })).expect_err(cursor);
            assert_eq!(refused.code, "invalid_cursor");
        }
    }
}
