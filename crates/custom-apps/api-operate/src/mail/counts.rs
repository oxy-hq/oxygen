//! How much mail came in the last day and week, and what became of it.

use chrono::{DateTime, Duration, Utc};
use oxy_custom_apps::storage::mail_log::{self, LogEntry};
use sea_orm::DatabaseConnection;
use serde::Serialize;

use super::listing::{State, Target, states_of, unread};
use crate::environment_scope::ScopeError;

/// The most messages counted; past it the counts say "at least".
const MOST: usize = 5_000;
const PAGE: usize = 1_000;

/// The messages of a while, by what became of them. `held` is still waiting.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Tally {
    pub received: usize,
    pub held: usize,
    pub rejected: usize,
    pub failed: usize,
}

impl Tally {
    fn add(&mut self, state: State) {
        self.received += 1;
        match state {
            State::Held => self.held += 1,
            State::Rejected => self.rejected += 1,
            State::Failed => self.failed += 1,
            _ => {}
        }
    }
}

/// `GET /{id}/mail/counts`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct MailCounts {
    pub day: Tally,
    pub week: Tally,
    /// There was more than was counted.
    pub capped: bool,
}

pub(super) async fn count(
    db: &DatabaseConnection,
    target: Target<'_>,
    now: DateTime<Utc>,
) -> Result<MailCounts, ScopeError> {
    let (entries, capped) = since(target, now - Duration::days(7)).await?;
    let states = states_of(db, &entries, now).await?;
    let a_day_ago = (now - Duration::days(1)).timestamp_millis();
    let mut counts = MailCounts {
        capped,
        ..MailCounts::default()
    };
    for (entry, state) in entries.iter().zip(states) {
        counts.week.add(state);
        if entry.millis() >= a_day_ago {
            counts.day.add(state);
        }
    }
    Ok(counts)
}

/// The messages that arrived from `since` on, and whether some are left out.
async fn since(
    (app, environment): Target<'_>,
    since: DateTime<Utc>,
) -> Result<(Vec<LogEntry>, bool), ScopeError> {
    let since = since.timestamp_millis();
    let mut entries: Vec<LogEntry> = Vec::new();
    while entries.len() < MOST {
        let after = entries.last().map(|e| e.id.clone());
        let page = mail_log::page(app, environment, after.as_deref(), PAGE)
            .await
            .map_err(unread)?;
        let recent = page.entries.iter().filter(|e| e.millis() >= since).count();
        let reached = recent < page.entries.len() || page.entries.is_empty();
        entries.extend(page.entries.into_iter().take(recent));
        if !page.more || reached {
            return Ok((entries, false));
        }
    }
    Ok((entries, true))
}
