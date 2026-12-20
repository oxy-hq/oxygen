//! A platform grant's end date, `app_admins.expires_at`.
//!
//! Enforced where the grant is read: a grant whose time has come is dropped
//! whole, the way a role this build cannot name is (`globals::read_grant`), so
//! it reads as no standing and fails closed. The row stays; who used to hold
//! standing is evidence.
//!
//! Read and written by raw statement, not through `entity::app_admins`: the
//! entity's row is built field by field in about twenty-five fixtures across
//! crates, and the model does not need to know about expiry anyway (a grant is
//! loaded as `(role, scope)`, an expired one is simply not loaded).

use std::collections::HashMap;
use std::time::Duration;

use chrono::{DateTime, Utc};
use sea_orm::{ConnectionTrait, DbBackend, DbErr, QueryResult, Statement};
use uuid::Uuid;

/// A grant whose end time is at or before `now` no longer counts.
pub fn is_expired(expires_at: Option<DateTime<Utc>>, now: DateTime<Utc>) -> bool {
    expires_at.is_some_and(|at| at <= now)
}

/// How long a cache may keep a verdict read at `now`: the usual window, cut
/// short at the grant's end so an entry never outlives it.
pub fn cache_lifetime(
    expires_at: Option<DateTime<Utc>>,
    now: DateTime<Utc>,
    ttl: Duration,
) -> Duration {
    match expires_at {
        None => ttl,
        Some(at) => (at - now)
            .to_std()
            .map_or(Duration::ZERO, |left| left.min(ttl)),
    }
}

fn read_pair(row: &QueryResult) -> Result<(Uuid, DateTime<Utc>), DbErr> {
    Ok((row.try_get("", "id")?, row.try_get("", "expires_at")?))
}

/// The end time stored for one grant, if it has one.
pub async fn expiry_of<C: ConnectionTrait>(
    db: &C,
    grant_id: Uuid,
) -> Result<Option<DateTime<Utc>>, DbErr> {
    let row = db
        .query_one_raw(Statement::from_sql_and_values(
            DbBackend::Postgres,
            "SELECT id, expires_at FROM app_admins WHERE id = $1 AND expires_at IS NOT NULL",
            [grant_id.into()],
        ))
        .await?;
    row.as_ref()
        .map(read_pair)
        .transpose()
        .map(|p| p.map(|(_, at)| at))
}

/// The end time stored for the grant an address holds, if it has one. The address is
/// matched as grants are read: trimmed and lowercased.
pub async fn expiry_of_email<C: ConnectionTrait>(
    db: &C,
    email: &str,
) -> Result<Option<DateTime<Utc>>, DbErr> {
    let key = email.trim().to_ascii_lowercase();
    if key.is_empty() {
        return Ok(None);
    }
    let row = db
        .query_one_raw(Statement::from_sql_and_values(
            DbBackend::Postgres,
            "SELECT id, expires_at FROM app_admins WHERE email = $1 AND expires_at IS NOT NULL",
            [key.into()],
        ))
        .await?;
    row.as_ref()
        .map(read_pair)
        .transpose()
        .map(|p| p.map(|(_, at)| at))
}

/// Every stored end time, by grant id. Few grants ever carry one, and the
/// callers (a listing, the staff enumeration) want most of them anyway.
pub async fn all_expiries<C: ConnectionTrait>(
    db: &C,
) -> Result<HashMap<Uuid, DateTime<Utc>>, DbErr> {
    let rows = db
        .query_all_raw(Statement::from_string(
            DbBackend::Postgres,
            "SELECT id, expires_at FROM app_admins WHERE expires_at IS NOT NULL",
        ))
        .await?;
    rows.iter().map(read_pair).collect()
}

/// Set, or with `None` clear, one grant's end time.
pub async fn set_expiry<C: ConnectionTrait>(
    db: &C,
    grant_id: Uuid,
    expires_at: Option<DateTime<Utc>>,
) -> Result<(), DbErr> {
    db.execute_raw(Statement::from_sql_and_values(
        DbBackend::Postgres,
        "UPDATE app_admins SET expires_at = $2 WHERE id = $1",
        [grant_id.into(), expires_at.into()],
    ))
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Duration as Span;

    #[test]
    fn a_grant_ends_at_its_time_and_not_after_a_null() {
        let now = Utc::now();
        assert!(!is_expired(None, now));
        assert!(!is_expired(Some(now + Span::seconds(1)), now));
        assert!(is_expired(Some(now), now), "at the instant it has ended");
        assert!(is_expired(Some(now - Span::seconds(1)), now));
    }

    #[test]
    fn a_cache_entry_never_outlives_the_grant() {
        let now = Utc::now();
        let ttl = Duration::from_secs(60);
        assert_eq!(cache_lifetime(None, now, ttl), ttl);
        assert_eq!(
            cache_lifetime(Some(now + Span::seconds(600)), now, ttl),
            ttl
        );
        assert_eq!(
            cache_lifetime(Some(now + Span::seconds(5)), now, ttl),
            Duration::from_secs(5)
        );
        assert_eq!(
            cache_lifetime(Some(now - Span::seconds(5)), now, ttl),
            Duration::ZERO
        );
    }
}
