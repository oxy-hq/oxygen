//! The inbound-mail port and its vocabulary (`internal-docs/2026-12-11-document-intake-design.md`
//! §5.3): what a delivery says ([`MailRequest`]), what became of it
//! ([`MailOutcome`]), and the port every caller reaches the intake through
//! ([`MailIntake`]), so the staff routes and — later — the queue reader share
//! one entry point. The adapter is the function surface's (`mail_in`), wired by
//! `oxy-server`, as [`FunctionRuns`](crate::function_runs::FunctionRuns) is.
//!
//! Vocabulary only: no message content lives in these types except what the
//! held list shows (sender, subject, sizes). A held message's `meta.json` is
//! [`HeldMail`].

use chrono::{DateTime, Utc};
use oxy_shared::custom_app_environment::AppEnvironment;
use sea_orm::DatabaseConnection;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::mail_record::{MailFile, OpenedMail};

/// One SES-style verdict. A test delivery checks nothing: every verdict is
/// [`Verdict::NotChecked`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Pass,
    Fail,
    Gray,
    #[default]
    NotChecked,
}

/// The five verdicts a receiving service stamps on a message.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Verdicts {
    pub spf: Verdict,
    pub dkim: Verdict,
    pub dmarc: Verdict,
    pub spam: Verdict,
    pub virus: Verdict,
}

/// Why a message was held instead of delivered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HoldReason {
    /// The spam verdict failed.
    Spam,
    /// The DMARC verdict was neither pass nor not checked.
    Dmarc,
    /// The sender is neither an org member nor in the function's `allowFrom`.
    SenderNotAllowed,
    /// The app's storage is over its limit, so the message's parts cannot be
    /// stored where the function reads them.
    StorageFull,
    /// The message names more than one sender (several From addresses, or
    /// several From headers), so what DMARC vouched for may not be who the
    /// message is judged as.
    AmbiguousSender,
    /// From outside the org, and the virus scan did not finish.
    NotScanned,
    /// The sender, the app or the org is over its hourly limit.
    RateLimited,
    /// The app or its function is paused and the delivery asked to be held
    /// ([`MailRequest::hold_when_paused`]): the queue reader does, so nothing
    /// waits on the queue and a person releases it when the pause ends.
    Paused,
}

impl HoldReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Spam => "spam",
            Self::Dmarc => "dmarc",
            Self::SenderNotAllowed => "sender_not_allowed",
            Self::StorageFull => "storage_full",
            Self::AmbiguousSender => "ambiguous_sender",
            Self::NotScanned => "not_scanned",
            Self::RateLimited => "rate_limited",
            Self::Paused => "paused",
        }
    }
}

/// Why a message was refused outright.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DropReason {
    /// The virus verdict failed.
    Virus,
    /// The environment already holds its ceiling of held messages
    /// (`held_mail::MAX_HELD_PER_ENVIRONMENT`): held mail is outside mail's, and
    /// outside mail is unbounded.
    HeldFull,
    /// The environment has held its hourly limit of messages already.
    RateLimited,
}

impl DropReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Virus => "virus",
            Self::HeldFull => "held_full",
            Self::RateLimited => "rate_limited",
        }
    }
}

/// Where a delivery goes: the address it was sent to, or an app environment
/// the caller already resolved (the staff routes, which have admitted the
/// caller to it).
#[derive(Debug, Clone)]
pub enum MailTarget {
    Address(String),
    Environment {
        app_id: Uuid,
        environment: AppEnvironment,
    },
}

/// One delivery.
#[derive(Debug, Clone)]
pub struct MailRequest<'a> {
    pub target: MailTarget,
    /// The raw RFC 822 message.
    pub raw: &'a [u8],
    pub verdicts: Verdicts,
    /// The receiving service's id for the message, when it has one: the same
    /// source id always maps to the same mail id, so a redelivery is absorbed.
    pub source_id: Option<&'a str>,
    pub received_at: DateTime<Utc>,
    /// A staff test delivery (`mail.test: true`).
    pub test: bool,
    /// The user who released a held message, when this is a release.
    pub released_by: Option<Uuid>,
    /// A paused app or function holds the message (reason `paused`) instead of
    /// answering [`MailOutcome::Paused`]. The queue reader sets it, because a
    /// message left on the queue would reach the dead-letter queue after five
    /// tries; a staff test delivery does not, and still hears `paused`.
    pub hold_when_paused: bool,
}

/// What became of a delivery.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MailOutcome {
    /// The function was queued; `run_id` is its run.
    Delivered { id: String, run_id: String },
    /// This same message was delivered before and started `run_id`; nothing was
    /// started now.
    Duplicate { id: String, run_id: String },
    /// Stored outside the app's reach for a person to release or discard.
    Held { id: String, reason: HoldReason },
    /// Refused, nothing stored: a virus verdict of `fail`, or the environment's
    /// held mail is full or over its hourly limit.
    Dropped { id: String, reason: DropReason },
    /// The org, the app or the function is paused: the caller retries later.
    /// Nothing stored.
    Paused,
    /// No such app, environment or `mail` function.
    NoSuchAddress,
    /// The bytes are not a message. Nothing stored.
    Unreadable,
}

impl MailOutcome {
    /// The outcome's name, as the routes answer it and the audit row records it.
    pub fn label(&self) -> &'static str {
        match self {
            Self::Delivered { .. } => "delivered",
            Self::Duplicate { .. } => "duplicate",
            Self::Held { .. } => "held",
            Self::Dropped { .. } => "dropped",
            Self::Paused => "paused",
            Self::NoSuchAddress => "no_such_address",
            Self::Unreadable => "unreadable",
        }
    }

    pub fn id(&self) -> Option<&str> {
        match self {
            Self::Delivered { id, .. }
            | Self::Duplicate { id, .. }
            | Self::Held { id, .. }
            | Self::Dropped { id, .. } => Some(id),
            _ => None,
        }
    }

    pub fn reason(&self) -> Option<&'static str> {
        match self {
            Self::Held { reason, .. } => Some(reason.as_str()),
            Self::Dropped { reason, .. } => Some(reason.as_str()),
            _ => None,
        }
    }

    pub fn run_id(&self) -> Option<&str> {
        match self {
            Self::Delivered { run_id, .. } | Self::Duplicate { run_id, .. } => Some(run_id),
            _ => None,
        }
    }
}

/// A held message's `meta.json`: what a person needs to decide, and nothing of
/// its body. Serialized snake_case, as every mail route answers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeldMail {
    pub id: String,
    pub from: Option<String>,
    pub from_name: Option<String>,
    pub subject: String,
    pub received_at: DateTime<Utc>,
    pub reason: HoldReason,
    /// Where it was sent: what the released function's `mail.to` says.
    pub to: String,
    pub verdicts: Verdicts,
    /// A staff test delivery.
    pub test: bool,
    /// The raw message's size in bytes.
    pub size: u64,
    pub attachment_count: usize,
}

/// The address mail for `app_slug` of `org_slug` in `environment` is sent to
/// on `domain` (the deployment's `OXY_MAIL_IN_DOMAIN`, read once at boot as
/// `HostsConfig::mail_in_domain`): `None` when the address would not fit a
/// label ([`oxy_shared::hosts::mail_address`]).
pub fn address_of(
    domain: &str,
    environment: &AppEnvironment,
    org_slug: &str,
    app_slug: &str,
) -> Option<String> {
    oxy_shared::hosts::mail_address::mail_address(environment, org_slug, app_slug, domain)
}

/// Why the intake could not answer.
#[derive(Debug, thiserror::Error)]
pub enum MailError {
    /// No held message of that id in the environment.
    #[error("no held message {0}")]
    NotHeld(String),
    /// The message, or the part of it asked for, is not kept any more.
    #[error("message {0} is not kept")]
    NotKept(String),
    /// The attachment is given to nobody, for the reason named.
    #[error("the attachment is not given out: {0}")]
    Blocked(String),
    /// Holds only a kind of failure, never message content.
    #[error("the mail intake failed: {0}")]
    Failed(String),
}

/// The mail intake, as callers reach it: one entry for a delivery, one for the
/// release of a held message, and what a person does with one message: open it,
/// take a file from it, run the function on it again. Listing and discarding held mail touch only the
/// held store (`oxy_custom_apps::storage::held_mail`) and need no port.
#[async_trait::async_trait]
pub trait MailIntake: Send + Sync {
    /// Run `request` through the pipeline: resolve, check pauses, parse,
    /// apply the sender policy, then store and queue, or hold, or drop.
    async fn receive(
        &self,
        db: &DatabaseConnection,
        request: MailRequest<'_>,
    ) -> Result<MailOutcome, MailError>;

    /// Deliver the held message `id` of `environment` of `app_id` as `released_by`
    /// released it, and remove it from the held store. Held again (for another
    /// reason, or because the app's storage is still full) it stays there.
    async fn release(
        &self,
        db: &DatabaseConnection,
        target: (Uuid, &AppEnvironment),
        id: &str,
        released_by: Uuid,
    ) -> Result<MailOutcome, MailError>;

    /// Message `id` of the environment, held or handed over, with its body as
    /// plain text; `None` when nothing is known of it.
    async fn open(
        &self,
        target: (Uuid, &AppEnvironment),
        id: &str,
    ) -> Result<Option<OpenedMail>, MailError>;

    /// Attachment `n` (from 1) of message `id`: [`MailError::Blocked`] for one
    /// nobody is given.
    async fn attachment(
        &self,
        target: (Uuid, &AppEnvironment),
        id: &str,
        n: usize,
    ) -> Result<MailFile, MailError>;

    /// Give the function message `id` again, as it was given the first time. The
    /// pauses still apply. The caller has seen its last run fail; a run still
    /// live is answered instead of a second one being started.
    async fn run_again(
        &self,
        db: &DatabaseConnection,
        target: (Uuid, &AppEnvironment),
        id: &str,
    ) -> Result<MailOutcome, MailError>;
}
