//! Which inbound messages an app environment has already been given, so the
//! same message arriving again starts nothing.
//!
//! The task queue refuses a second task for a mail id only while the first is
//! queued or running. A notice the receiving queue shows again after that (its
//! delete failed, or a reader died after handing the message over) would start
//! the function a second time. One small object per delivered message, holding
//! the run it started, closes that.
//!
//! Beside the held mail and **outside the app's silo** for the same reason: an
//! app must not be able to forge or clear one. Kept for [`MAX_RECEIPT_AGE`],
//! which is longer than the receiving queue keeps a notice.

use oxy_shared::custom_app_environment::AppEnvironment;
use uuid::Uuid;

use super::held_mail::{SweepPass, is_mail_id, put_key, sweep_root};
use super::{StorageError, ops};

/// Every app's receipts live under this root, one folder per environment.
pub const RECEIPTS_ROOT: &str = "customer-app-mail-receipts/";

/// How long a receipt is kept: the receiving queue and its dead-letter queue
/// keep a notice 14 days.
pub const MAX_RECEIPT_AGE: chrono::Duration = chrono::Duration::days(15);

const RUN: &str = "run";

/// The prefix of one app environment's receipts, with its trailing slash.
pub fn prefix(app_id: Uuid, environment: &AppEnvironment) -> String {
    format!("{RECEIPTS_ROOT}{app_id}~{}/", environment.name())
}

fn key(app_id: Uuid, environment: &AppEnvironment, id: &str) -> Result<String, StorageError> {
    if !is_mail_id(id) {
        return Err(StorageError::Invalid(format!("'{id}' is not a mail id")));
    }
    Ok(format!("{}{id}/{RUN}", prefix(app_id, environment)))
}

/// Record that message `id` started `run_id`.
pub async fn put(
    app_id: Uuid,
    environment: &AppEnvironment,
    id: &str,
    run_id: &str,
) -> Result<(), StorageError> {
    let key = key(app_id, environment, id)?;
    put_key(&key, run_id.as_bytes().to_vec(), "text/plain").await
}

/// The run message `id` started, when it was delivered before.
pub async fn run_of(
    app_id: Uuid,
    environment: &AppEnvironment,
    id: &str,
) -> Result<Option<String>, StorageError> {
    let found = ops::get_key(&key(app_id, environment, id)?).await?;
    Ok(found.map(|(bytes, _)| String::from_utf8_lossy(&bytes).into_owned()))
}

/// Delete the receipts older than [`MAX_RECEIPT_AGE`], a bounded pass at a time.
pub async fn sweep_expired(
    now: chrono::DateTime<chrono::Utc>,
    resume: Option<String>,
) -> Result<SweepPass, StorageError> {
    sweep_root(RECEIPTS_ROOT, now - MAX_RECEIPT_AGE, resume).await
}
