//! A message a person opens in the console: its words as plain text, and one
//! attachment's bytes.
//!
//! A held message is read from the held store and parsed again; a delivered one
//! from the app's storage, where its function reads it and may have deleted it
//! since. HTML is turned into text here and never leaves as markup. An
//! attachment is given out only when the virus scan passed the message and
//! [`attachment_risk`] passes the file, judged on the bytes being given.

use oxy_custom_apps::storage::mail_log::{self, LogState};
use oxy_custom_apps::storage::{self, held_mail};
use oxy_custom_apps_runtime::mail_intake::{HeldMail, MailError, Verdict, Verdicts};
use oxy_custom_apps_runtime::mail_record::{MailFile, MailPart, MailRecord, OpenedMail};
use oxy_shared::custom_apps_planes::storage::Silo;
use oxy_surface_core::custom_app_environment::AppEnvironment;
use serde_json::Value;
use uuid::Uuid;

use super::parse::{self, ParsedMail};
use super::store::MAX_PART_BYTES;
use super::{attachment_risk, log};

/// The longest text given: a person reads the start of a mail, not a megabyte.
const TEXT_MAX_CHARS: usize = 100_000;

/// The reason an attachment of a message the scan did not pass is not given.
const NOT_SCANNED: &str = "not_scanned";

type Target<'a> = (Uuid, &'a AppEnvironment);

/// A message, wherever it is.
enum Found {
    /// Waiting for a person: the message itself, read again.
    Held(Box<MailRecord>, Box<ParsedMail>),
    /// Handed to the function.
    Delivered(Box<MailRecord>),
    /// Rejected, discarded or expired: only what was said of it.
    Gone(Box<MailRecord>),
}

/// Message `id`, or `None` when nothing is known of it.
pub(super) async fn open(target: Target<'_>, id: &str) -> Result<Option<OpenedMail>, MailError> {
    let opened = match find(target, id).await? {
        None => return Ok(None),
        Some(Found::Held(record, parsed)) => {
            let bytes = |body: &Option<parse::Body>| body.as_ref().and_then(|b| b.bytes.clone());
            opened(*record, (bytes(&parsed.text), bytes(&parsed.html)), true)
        }
        Some(Found::Gone(record)) => opened(*record, (None, None), false),
        Some(Found::Delivered(record)) => {
            let text = body(target, &record, "text").await?;
            let html = match text {
                Some(_) => None,
                None => body(target, &record, "html").await?,
            };
            let kept = text.is_some() || html.is_some() || had_no_body(&record);
            opened(*record, (text, html), kept)
        }
    };
    Ok(Some(opened))
}

/// The bytes of attachment `n` (from 1) of message `id`.
pub(super) async fn attachment(
    target: Target<'_>,
    id: &str,
    n: usize,
) -> Result<MailFile, MailError> {
    let not_kept = || MailError::NotKept(id.to_string());
    let (record, held) = match find(target, id).await? {
        Some(Found::Held(record, parsed)) => (record, Some(parsed)),
        Some(Found::Delivered(record)) => (record, None),
        Some(Found::Gone(_)) | None => return Err(not_kept()),
    };
    let part = given(&record)
        .into_iter()
        .find(|p| p.n == n)
        .ok_or_else(not_kept)?;
    if let Some(reason) = part.blocked {
        return Err(MailError::Blocked(reason));
    }
    let bytes = match held {
        Some(parsed) => parsed
            .attachments
            .into_iter()
            .nth(n - 1)
            .and_then(|a| a.bytes),
        None => stored(target, part.key.as_deref()).await?,
    }
    .ok_or_else(not_kept)?;
    // The app may have written its own file over a delivered one.
    if let Some(reason) = attachment_risk::refusal(&part.name, &bytes) {
        return Err(MailError::Blocked(reason.to_string()));
    }
    Ok(MailFile {
        name: part.name,
        bytes,
    })
}

async fn find(target: Target<'_>, id: &str) -> Result<Option<Found>, MailError> {
    let logged = logged(target, id).await?;
    if let Some((LogState::Delivered { .. }, record)) = logged {
        return Ok(Some(Found::Delivered(Box::new(record))));
    }
    let said_held = matches!(logged, None | Some((LogState::Held, _)));
    let held = match said_held && held_mail::is_mail_id(id) {
        true => held_message(target, id).await?,
        false => None,
    };
    if let Some(held) = held
        && let Some(parsed) = parse::parse(&held.raw, MAX_PART_BYTES)
    {
        let mut record = MailRecord::of_held(held.meta);
        record.attachments = log::parts(&parsed);
        return Ok(Some(Found::Held(Box::new(record), Box::new(parsed))));
    }
    Ok(logged.map(|(_, record)| Found::Gone(Box::new(record))))
}

/// What the log says of message `id`.
pub(super) async fn logged(
    (app, environment): Target<'_>,
    id: &str,
) -> Result<Option<(LogState, MailRecord)>, MailError> {
    let entry = mail_log::find(app, environment, id).await.map_err(failed)?;
    let Some(entry) = entry else { return Ok(None) };
    let Some(bytes) = entry.read().await.map_err(failed)? else {
        return Ok(None);
    };
    let record = serde_json::from_slice(&bytes).map_err(failed)?;
    Ok(Some((entry.state, record)))
}

pub(super) struct HeldMessage {
    pub raw: Vec<u8>,
    pub meta: HeldMail,
}

/// The held message `id`, or `None`.
pub(super) async fn held_message(
    (app, environment): Target<'_>,
    id: &str,
) -> Result<Option<HeldMessage>, MailError> {
    let raw = held_mail::get_raw(app, environment, id)
        .await
        .map_err(failed)?;
    let meta = held_mail::get_meta(app, environment, id)
        .await
        .map_err(failed)?;
    let (Some(raw), Some(meta)) = (raw, meta) else {
        return Ok(None);
    };
    let meta = serde_json::from_slice(&meta).map_err(failed)?;
    Ok(Some(HeldMessage { raw, meta }))
}

fn failed(e: impl std::fmt::Display) -> MailError {
    MailError::Failed(e.to_string())
}

/// The key of a delivered body (`text` or `html`), as the function was given it.
fn body_key<'a>(record: &'a MailRecord, which: &str) -> Option<&'a str> {
    let pointer = format!("/mail/{which}/key");
    record.input.as_ref()?.pointer(&pointer)?.as_str()
}

fn had_no_body(record: &MailRecord) -> bool {
    let null = |which: &str| {
        let pointer = format!("/mail/{which}");
        let body = record.input.as_ref().and_then(|i| i.pointer(&pointer));
        body.is_some_and(Value::is_null)
    };
    null("text") && null("html")
}

async fn body(
    target: Target<'_>,
    record: &MailRecord,
    which: &str,
) -> Result<Option<Vec<u8>>, MailError> {
    stored(target, body_key(record, which)).await
}

/// The object at `key` of the app environment's own storage.
async fn stored(
    (app, environment): Target<'_>,
    key: Option<&str>,
) -> Result<Option<Vec<u8>>, MailError> {
    let Some(key) = key else { return Ok(None) };
    let silo = Silo::for_environment(app, environment);
    let found = storage::get(&silo, key).await.map_err(failed)?;
    Ok(found.map(|(bytes, _)| bytes))
}

fn opened(
    mut record: MailRecord,
    (text, html): (Option<Vec<u8>>, Option<Vec<u8>>),
    kept: bool,
) -> OpenedMail {
    record.attachments = given(&record);
    let (text, text_cut) = match plain(text.as_deref(), html.as_deref()) {
        Some(text) => cut(text),
        None => (None, false),
    };
    OpenedMail {
        record,
        text,
        text_cut,
        kept,
    }
}

/// The attachments, each with why it is not given out.
fn given(record: &MailRecord) -> Vec<MailPart> {
    let unscanned = !is_scanned(record.test, &record.verdicts);
    let mut parts = record.attachments.clone();
    for part in &mut parts {
        if part.blocked.is_none() && unscanned {
            part.blocked = Some(NOT_SCANNED.to_string());
        }
    }
    parts
}

/// A test delivery is staff's own file: nothing scanned it, and nobody else
/// wrote it.
fn is_scanned(test: bool, verdicts: &Verdicts) -> bool {
    test || verdicts.virus == Verdict::Pass
}

/// The body as text: its own, or the HTML's words.
fn plain(text: Option<&[u8]>, html: Option<&[u8]>) -> Option<String> {
    let text = text.map(|t| String::from_utf8_lossy(t).into_owned());
    match text.filter(|t| !t.trim().is_empty()) {
        Some(text) => Some(text),
        None => html.map(|h| mail_parser::html_to_text(&String::from_utf8_lossy(h)).to_string()),
    }
}

fn cut(text: String) -> (Option<String>, bool) {
    match text.char_indices().nth(TEXT_MAX_CHARS) {
        Some((at, _)) => (Some(text[..at].to_string()), true),
        None => (Some(text), false),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn html_only_mail_is_given_as_its_words() {
        let html = b"<style>p{}</style><p>Pay <b>now</b></p><img src=\"https://t.test/x.gif\">\
                     <script>alert(1)</script>";
        let text = plain(None, Some(html)).unwrap();
        assert!(text.contains("Pay now"), "{text}");
        for markup in ["<", "t.test", "alert"] {
            assert!(!text.contains(markup), "{markup} in {text}");
        }
        assert_eq!(plain(Some(b"Hi"), Some(html)).as_deref(), Some("Hi"));
        assert!(plain(Some(b" \n"), Some(html)).unwrap().contains("Pay"));
        assert_eq!(plain(None, None), None);
    }

    #[test]
    fn a_long_text_is_cut_between_characters() {
        let (text, was_cut) = cut("é".repeat(TEXT_MAX_CHARS + 1));
        assert_eq!(text.unwrap().chars().count(), TEXT_MAX_CHARS);
        assert!(was_cut);
        assert_eq!(cut("short".into()), (Some("short".into()), false));
    }

    #[test]
    fn only_a_scanned_message_or_a_test_gives_out_files() {
        let verdict = |virus| Verdicts {
            virus,
            ..Verdicts::default()
        };
        assert!(is_scanned(false, &verdict(Verdict::Pass)));
        assert!(is_scanned(true, &verdict(Verdict::NotChecked)));
        for virus in [Verdict::Fail, Verdict::Gray, Verdict::NotChecked] {
            assert!(!is_scanned(false, &verdict(virus)), "{virus:?}");
        }
    }
}
