//! What the intake says of each message for the console's list
//! (`oxy_custom_apps::storage::mail_log`): held, rejected with a reason, or
//! handed to the function, with the run it started.
//!
//! Best effort, always: the message is already stored, queued or refused, and a
//! list that misses a line is better than mail delivered twice. A rejected
//! message is anybody's to send, so at most [`REJECTED_PER_HOUR`] of an app
//! environment's are said in an hour; the counters count every one.

use std::time::Duration;

use oxy_custom_apps::storage::mail_log::{self, LogState};
use oxy_custom_apps_runtime::mail_intake::{HoldReason, MailOutcome, MailRequest};
use oxy_custom_apps_runtime::mail_record::{MailPart, MailRecord};
use oxy_shared::custom_apps_planes::storage::Silo;
use oxy_surface_core::custom_app_environment::AppEnvironment;
use oxy_surface_core::rate_limit;
use sea_orm::DatabaseConnection;
use serde_json::Value;
use uuid::Uuid;

use super::input::{self, SUBJECT_MAX_CHARS, attachment_key};
use super::parse::{self, ParsedMail};
use super::pipeline::Delivery;
use super::resolve::Resolved;
use super::store::{self, MAX_PART_BYTES};

const REJECTED_PER_HOUR: u64 = 100;

/// The most attachments a record names; `attachment_count` says them all.
const MAX_PARTS: usize = 60;

/// The longest attachment name a record keeps: a sender chooses it.
const NAME_MAX_CHARS: usize = 200;

/// The message was held.
pub(super) async fn held(d: &Delivery<'_>, reason: HoldReason) {
    let record = MailRecord {
        reason: Some(reason.as_str().to_string()),
        ..record_of(d)
    };
    say(d.target, &LogState::Held, &record).await;
}

/// The function was given `input` as run `run_id`.
pub(super) async fn delivered(d: &Delivery<'_>, input: Value, run_id: &str) {
    let mut record = MailRecord {
        function: Some(d.admitted.function.clone()),
        run_ids: vec![run_id.to_string()],
        input: Some(input),
        ..record_of(d)
    };
    let silo = Silo::for_environment(d.target.app.id, &d.target.environment);
    for part in record
        .attachments
        .iter_mut()
        .filter(|p| p.blocked.is_none())
    {
        // The name as the store used it, before this record cut it.
        let name = &d.parsed.attachments[part.n - 1].name;
        part.key = Some(silo.key(&attachment_key(&d.id, part.n, name)));
    }
    let state = LogState::Delivered {
        nth: 1,
        run_id: run_id.to_string(),
    };
    say(d.target, &state, &record).await;
}

/// The platform refused the message, when `outcome` is a refusal.
pub(super) async fn rejected(
    db: &DatabaseConnection,
    target: &Resolved,
    (request, to): (&MailRequest<'_>, String),
    outcome: &MailOutcome,
) {
    let Some(reason) = refusal(outcome) else {
        return;
    };
    let (app, environment) = (target.app.id, target.environment.name());
    let key = format!("mail_in:rejected:{app}:{environment}");
    let hour = Duration::from_secs(60 * 60);
    if rate_limit::take(db, &key, REJECTED_PER_HOUR, hour)
        .await
        .is_limited()
    {
        return;
    }
    let id = outcome
        .id()
        .map(str::to_string)
        .unwrap_or_else(|| input::mail_id(request.source_id, request.received_at));
    let parsed = parse::parse(request.raw, MAX_PART_BYTES);
    let record = MailRecord {
        id,
        to,
        received_at: request.received_at,
        verdicts: request.verdicts,
        test: request.test,
        size: request.raw.len() as u64,
        reason: Some(reason.to_string()),
        ..of_parsed(parsed.as_ref())
    };
    say(target, &LogState::Rejected, &record).await;
}

/// Why a message was refused, or `None` for an outcome that is no refusal.
fn refusal(outcome: &MailOutcome) -> Option<&'static str> {
    match outcome {
        MailOutcome::Dropped { reason, .. } => Some(reason.as_str()),
        MailOutcome::Unreadable => Some("unreadable"),
        MailOutcome::NoSuchAddress => Some("no_function"),
        _ => None,
    }
}

/// The record of a message that was run again: the same, with one more run.
pub(super) async fn run_again(
    (app, environment): (Uuid, &AppEnvironment),
    mut record: MailRecord,
    (function, run_id): (String, &str),
) {
    if record.run_ids.last().map(String::as_str) != Some(run_id) {
        record.run_ids.push(run_id.to_string());
    }
    record.function = Some(function);
    let state = LogState::Delivered {
        nth: record.run_ids.len(),
        run_id: run_id.to_string(),
    };
    put((app, environment), &state, &record).await;
}

fn record_of(d: &Delivery<'_>) -> MailRecord {
    MailRecord {
        id: d.id.clone(),
        to: d.to.clone(),
        received_at: d.meta.received_at,
        verdicts: d.meta.verdicts,
        test: d.meta.test,
        size: d.raw.len() as u64,
        ..of_parsed(Some(d.parsed))
    }
}

/// What the message itself says; the rest is the caller's to fill in.
fn of_parsed(parsed: Option<&ParsedMail>) -> MailRecord {
    MailRecord {
        id: String::new(),
        from: parsed.and_then(|p| p.from.clone()),
        from_name: parsed.and_then(|p| p.from_name.clone()),
        subject: parsed.map_or_else(String::new, |p| {
            p.subject.chars().take(SUBJECT_MAX_CHARS).collect()
        }),
        received_at: chrono::DateTime::default(),
        to: String::new(),
        verdicts: Default::default(),
        test: false,
        size: 0,
        attachment_count: parsed.map_or(0, |p| p.attachments.len()),
        attachments: parsed.map_or_else(Vec::new, parts),
        reason: None,
        function: None,
        run_ids: Vec::new(),
        input: None,
    }
}

/// The attachments of `parsed`, each with why it is given to nobody, if it is.
pub(super) fn parts(parsed: &ParsedMail) -> Vec<MailPart> {
    parsed
        .attachments
        .iter()
        .take(MAX_PARTS)
        .enumerate()
        .map(|(n, attachment)| MailPart {
            n: n + 1,
            name: attachment.name.chars().take(NAME_MAX_CHARS).collect(),
            content_type: attachment
                .content_type
                .chars()
                .take(NAME_MAX_CHARS)
                .collect(),
            size: attachment.size,
            key: None,
            blocked: store::admitted(n, attachment).err().map(str::to_string),
        })
        .collect()
}

async fn say(target: &Resolved, state: &LogState, record: &MailRecord) {
    put((target.app.id, &target.environment), state, record).await;
}

async fn put((app, environment): (Uuid, &AppEnvironment), state: &LogState, record: &MailRecord) {
    let written = match serde_json::to_vec(record) {
        Ok(bytes) => mail_log::put(app, environment, &record.id, (state, bytes))
            .await
            .map_err(|e| e.to_string()),
        Err(e) => Err(e.to_string()),
    };
    if let Err(error) = written {
        tracing::warn!(app_id = %app, mail_id = %record.id, %error, "mail in: not logged");
    }
}

#[cfg(test)]
#[path = "log_tests.rs"]
mod tests;
