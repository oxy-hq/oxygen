//! How much mail one sender, app and org may send in an hour.
//!
//! Three limits stand before a function is started. Over one, the message is
//! **held** (`rate_limited`), not refused: a person releases it, and a loop or a
//! mailbox forwarded by mistake stops costing runs. The sender's count is taken
//! only for mail the policy would deliver, so a stranger writing a member's
//! address in a From line cannot use up that member's hour.
//!
//! A fourth stands before the held store, whatever the message is held for (one
//! of the three limits above and a pause included): past it, mail a person would
//! have to look at is dropped, so a flood cannot fill the store's 500 places in
//! minutes and push out the message somebody is waiting for.
//!
//! Counted in Postgres (`oxy_surface_core::rate_limit`), so a limit is the same
//! whatever the number of readers. It fails open: mail is let through when the
//! count cannot be read. Keys hold ids and a hash, never an address.

use std::time::Duration;

use oxy_custom_apps_runtime::mail_intake::{DropReason, HoldReason};
use oxy_surface_core::rate_limit;
use sea_orm::DatabaseConnection;
use sha2::{Digest, Sha256};

use super::policy::Decision;
use super::resolve::Resolved;

const WINDOW: Duration = Duration::from_secs(60 * 60);

/// Delivered from one address to one app environment.
pub(crate) const PER_SENDER: u64 = 300;
/// Delivered to one app environment.
pub(crate) const PER_APP: u64 = 1_000;
/// Delivered to every app of an org.
pub(crate) const PER_ORG: u64 = 3_000;
/// Newly held in one app environment.
pub(crate) const HELD_PER_APP: u64 = 200;

/// The counts a delivery is taken against, in the order they are taken: the
/// first one that is over ends it, so a sender past their own hour does not
/// use up the app's.
fn delivery_counts(target: &Resolved, from: Option<&str>) -> [(String, u64); 3] {
    let app = scope(target);
    [
        (format!("mail_in:sender:{app}:{}", hashed(from)), PER_SENDER),
        (format!("mail_in:app:{app}"), PER_APP),
        (format!("mail_in:org:{}", target.app.org_id), PER_ORG),
    ]
}

fn scope(target: &Resolved) -> String {
    format!("{}:{}", target.app.id, target.environment.name())
}

fn hashed(from: Option<&str>) -> String {
    let digest = Sha256::digest(from.unwrap_or_default().as_bytes());
    digest[..8].iter().map(|b| format!("{b:02x}")).collect()
}

/// `decision`, once the hour's counts have had their say: a delivery over one is
/// held, and a hold over the held store's own is dropped.
pub(super) async fn apply(
    db: &DatabaseConnection,
    target: &Resolved,
    from: Option<&str>,
    decision: Decision,
) -> Decision {
    let decision = match decision {
        Decision::Deliver if any_over(db, &delivery_counts(target, from)).await => {
            Decision::Hold(HoldReason::RateLimited)
        }
        other => other,
    };
    let held = [(format!("mail_in:held:{}", scope(target)), HELD_PER_APP)];
    match decision {
        Decision::Hold(_) if any_over(db, &held).await => Decision::Drop(DropReason::RateLimited),
        other => other,
    }
}

/// Take each of `counts` until one is over its limit.
async fn any_over(db: &DatabaseConnection, counts: &[(String, u64)]) -> bool {
    for (key, limit) in counts {
        if rate_limit::take(db, key, *limit, WINDOW).await.is_limited() {
            tracing::warn!(key = %key, limit, "mail in: over the hourly limit");
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_never_holds_an_address() {
        assert!(!hashed(Some("ana@oxy.tech")).contains("ana"));
        assert_ne!(hashed(Some("ana@oxy.tech")), hashed(Some("bo@oxy.tech")));
        assert_eq!(hashed(None).len(), 16);
    }
}
