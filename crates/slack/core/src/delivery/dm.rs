//! [`SlackDirectMessages`]: who each recipient is in their org's Slack, and
//! the DM. Out of `oxy-api-notifications`' `slack_dm` (Slack contracts PR1).
//!
//! A recipient is reached through their `slack_user_links` row. A member with
//! no row is looked up by their Oxygen email the first time Slack is asked for
//! ([`link_by_email`]), so a person is told in Slack without ever having
//! talked to the bot. Frontline crew have no address and are never looked up;
//! a crew member who linked through the bot is still reached.
//!
//! The first lookup that fails with something a retry can fix (Slack's rate
//! limit, usually) stops the lookups for the rest of the run: `users.lookupByEmail`
//! allows about 50 calls a minute, and every further call would only be another
//! 429 that keeps the token throttled. Those people are `Failed` and the
//! caller's retry looks them up with a fresh budget; recipients already linked
//! are still DMed.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use async_trait::async_trait;
use entity::{org_members, slack_installations, slack_user_links, users};
use oxy_slack_contracts::SlackError;
use oxy_slack_contracts::dm::{DmOutcome, SlackDirectMessages, SlackDm, SlackDmRun};
use sea_orm::{ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter, QuerySelect};
use uuid::Uuid;

use super::SlackDelivery;
use crate::by_email::{SlackIdentity, link_by_email};
use crate::directory::SlackDirectory;
use crate::installations::InstallationsService;
use crate::poster::SlackPoster;

#[async_trait]
impl SlackDirectMessages<DatabaseConnection> for SlackDelivery {
    async fn open(
        &self,
        db: &DatabaseConnection,
        org_id: Uuid,
        recipients: &[Uuid],
    ) -> Result<Option<Box<dyn SlackDmRun>>, SlackError> {
        let Some((installation, bot_token)) =
            InstallationsService::active_with_token(db, self.secrets.as_ref(), org_id)
                .await
                .map_err(|e| SlackError(e.to_string()))?
        else {
            return Ok(None);
        };
        let links = links(db, installation.id, recipients).await?;
        let unlinked: Vec<Uuid> = recipients
            .iter()
            .copied()
            .filter(|u| !links.contains_key(u))
            .collect();
        let lookups = member_emails(db, org_id, &unlinked).await?;
        Ok(Some(Box::new(OrgDmRun {
            directory: self.directory.clone(),
            poster: self.poster.clone(),
            db: db.clone(),
            installation,
            bot_token,
            links,
            lookups,
            lookups_paused: AtomicBool::new(false),
        })))
    }
}

/// The org's Slack, loaded once per run.
struct OrgDmRun {
    directory: Arc<dyn SlackDirectory>,
    poster: Arc<dyn SlackPoster>,
    db: DatabaseConnection,
    installation: slack_installations::Model,
    bot_token: String,
    /// Oxygen user → Slack user id, for the recipients already linked.
    links: HashMap<Uuid, String>,
    /// The recipients who could be looked up: unlinked members with an active
    /// account, by their Oxygen email.
    lookups: HashMap<Uuid, String>,
    /// Set by the first lookup that failed in a way a retry can fix; no
    /// lookup is made after it in this run.
    lookups_paused: AtomicBool,
}

#[async_trait]
impl SlackDmRun for OrgDmRun {
    /// DM `user`. A lookup or a post that can be retried is `Failed`, so the
    /// caller's retry runs it again; a person who cannot be found is
    /// `NotLinked`.
    async fn send(&self, user: Uuid, dm: &SlackDm) -> DmOutcome {
        let slack_user = match self.slack_user(user).await {
            Ok(Some(id)) => id,
            Ok(None) => return DmOutcome::NotLinked,
            Err(e) => {
                tracing::warn!(%user, error = %e, "notification Slack lookup failed");
                return DmOutcome::Failed;
            }
        };
        match self
            .poster
            .post(&self.bot_token, &slack_user, &dm.text, &dm.blocks)
            .await
        {
            Ok(()) => DmOutcome::Sent,
            Err(e) => {
                tracing::warn!(%user, class = e.class, error = %e.detail, "notification Slack DM failed");
                DmOutcome::Failed
            }
        }
    }
}

impl OrgDmRun {
    async fn slack_user(&self, user: Uuid) -> Result<Option<String>, String> {
        if let Some(id) = self.links.get(&user) {
            return Ok(Some(id.clone()));
        }
        let Some(email) = self.lookups.get(&user) else {
            return Ok(None);
        };
        if self.lookups_paused.load(Ordering::Relaxed) {
            return Err("an earlier lookup in this run failed; left for the retry".into());
        }
        let found = link_by_email(
            &self.db,
            self.directory.as_ref(),
            &self.installation,
            &self.bot_token,
            user,
            email,
        )
        .await
        .map_err(|e| {
            self.lookups_paused.store(true, Ordering::Relaxed);
            e.to_string()
        })?;
        Ok(match found {
            SlackIdentity::Linked(id) => Some(id),
            SlackIdentity::NotFound => None,
        })
    }
}

async fn links(
    db: &DatabaseConnection,
    installation_id: Uuid,
    recipients: &[Uuid],
) -> Result<HashMap<Uuid, String>, SlackError> {
    Ok(slack_user_links::Entity::find()
        .filter(slack_user_links::Column::InstallationId.eq(installation_id))
        .filter(slack_user_links::Column::OxyUserId.is_in(recipients.iter().copied()))
        .all(db)
        .await
        .map_err(|e| SlackError(format!("load Slack links: {e}")))?
        .into_iter()
        .map(|l| (l.oxy_user_id, l.slack_user_id))
        .collect())
}

/// The email of each of `users` who is a member of the org with an active
/// account. Slack belongs to the org, so nobody else is looked up in it.
async fn member_emails(
    db: &DatabaseConnection,
    org_id: Uuid,
    users: &[Uuid],
) -> Result<HashMap<Uuid, String>, SlackError> {
    if users.is_empty() {
        return Ok(HashMap::new());
    }
    let members: HashSet<Uuid> = org_members::Entity::find()
        .select_only()
        .column(org_members::Column::UserId)
        .filter(org_members::Column::OrgId.eq(org_id))
        .filter(org_members::Column::UserId.is_in(users.iter().copied()))
        .into_tuple::<Uuid>()
        .all(db)
        .await
        .map_err(|e| SlackError(format!("load org members: {e}")))?
        .into_iter()
        .collect();
    if members.is_empty() {
        return Ok(HashMap::new());
    }
    Ok(users::Entity::find()
        .filter(users::Column::Id.is_in(members.iter().copied()))
        .filter(users::Column::Status.eq(users::UserStatus::Active))
        .all(db)
        .await
        .map_err(|e| SlackError(format!("load member emails: {e}")))?
        .into_iter()
        .filter_map(|u| {
            let email = u.email?.trim().to_lowercase();
            (!email.is_empty()).then_some((u.id, email))
        })
        .collect())
}
