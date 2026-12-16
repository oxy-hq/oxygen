//! One sandbox, one piece of background work at a time.
//!
//! A teardown removes a sandbox's homes; a migrations task creates one of
//! them. Two teardowns side by side, or a teardown beside an apply, read the
//! sandbox's row once and then act on whatever the stores hold by the time
//! each step runs — which is how a late run could remove the homes of a
//! sandbox created again under the same name. So both tasks hold this lock
//! for their whole run and read the row **under** it: whoever comes second
//! sees what the first left, never a state it is still changing.
//!
//! A Postgres session-level advisory lock on a connection of its own, with no
//! transaction open (`oxy_platform::db::SessionLock`). A run holds it for as
//! long as its work on other stores takes (the 2026-12-13 audit found about
//! 985 s for an app's OLTP migrations, and a teardown had no bound at all), so
//! it must not be a transaction left idle: a session
//! `idle_in_transaction_session_timeout` shorter than the run would end it and
//! release the lock mid-run, silently. A session lock has no transaction for
//! that timeout to end. Closing the connection releases it, and the
//! connection is closed on release or drop, never returned to the pool, so a
//! worker that dies or a run that is cancelled mid-way never leaves a sandbox
//! locked. The key space is the one the sandbox's transaction locks use
//! (`oxy_custom_apps_data::sandbox_lock`), and the two scopes exclude each
//! other.

use std::time::Duration;

use oxy_custom_apps_data::sandbox_lock::lock_key;
use oxy_platform::db::{AdvisoryKey, SessionLock};
use sea_orm::{DatabaseConnection, DbErr};
use uuid::Uuid;

/// The lock of one sandbox, held until [`release`](Self::release) or drop.
pub struct SandboxLock {
    held: SessionLock,
}

impl SandboxLock {
    /// Take the lock if nobody holds it: `None` when someone does.
    pub async fn try_acquire(
        db: &DatabaseConnection,
        app_id: Uuid,
        environment: &str,
    ) -> Result<Option<Self>, DbErr> {
        let key = AdvisoryKey::Id(lock_key(app_id, environment));
        SessionLock::try_acquire(db, key)
            .await
            .map(|held| held.map(|held| Self { held }))
            .map_err(|e| DbErr::Custom(format!("take the sandbox lock: {e}")))
    }

    /// [`try_acquire`](Self::try_acquire), again after each of `waits` while
    /// someone else holds it. `None` when it is still held after the last.
    pub async fn acquire(
        db: &DatabaseConnection,
        app_id: Uuid,
        environment: &str,
        waits: &[Duration],
    ) -> Result<Option<Self>, DbErr> {
        for wait in waits {
            if let Some(lock) = Self::try_acquire(db, app_id, environment).await? {
                return Ok(Some(lock));
            }
            tokio::time::sleep(*wait).await;
        }
        Self::try_acquire(db, app_id, environment).await
    }

    /// Let the lock go. A failed unlock is moot: the session closing
    /// releases it too.
    pub async fn release(self) {
        self.held.release().await;
    }
}
