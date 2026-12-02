//! The platform audit search (Oxy staff admin UI): [`AuditFilter`] and [`search_events`].
//!
//! Out of `audit.rs` so the search's filters can grow (the system-actor and date-window
//! terms, 2026-12-02) without that file, the writer and the chain verifier, growing with them.

use chrono::Utc;
use entity::audit_events;
use entity::prelude::AuditEvents;
use sea_orm::{
    ColumnTrait, Condition, DatabaseConnection, DbErr, EntityTrait, QueryFilter, QueryOrder,
    QuerySelect, Select,
};
use uuid::Uuid;

use super::{ActorType, escape_like, token_events};

/// Filters for the platform audit search (Oxy staff admin UI). All fields are
/// optional and AND-combined; `q` is a free-text OR across action / actor /
/// target label.
#[derive(Debug, Default)]
pub struct AuditFilter {
    pub action: Option<String>,
    pub actor: Option<String>,
    pub org_id: Option<Uuid>,
    pub outcome: Option<String>,
    pub q: Option<String>,
    /// Everything about one API token: actions performed with it
    /// (`metadata.token_id`) and lifecycle events whose target it is.
    pub token_id: Option<Uuid>,
    /// The orgs the **caller** may read — `None` for an unbounded reader.
    ///
    /// Not a search term: `org_id` above is what the caller asked for, this is what
    /// they are allowed, and the two are AND-ed, so asking for an org outside the
    /// scope returns nothing rather than that org's trail. Applied in the query,
    /// ahead of `limit`/`offset`, so a bounded reader's pages are full and an event
    /// with no org (a platform-level action) is never among them — `IN (..)` does not
    /// match `NULL`. An empty set matches nothing.
    pub org_scope: Option<Vec<Uuid>>,
    /// Leave out rows the platform wrote for itself (`actor_type = 'system'`: an app's
    /// per-minute `app.oltp.write`, a sandbox expiry, an unattended promote), which
    /// otherwise bury every human action. Off by default, so an existing caller reads
    /// everything as before.
    pub exclude_system: bool,
    /// Events at or after this instant.
    pub since: Option<chrono::DateTime<Utc>>,
    /// Events strictly before this instant.
    pub until: Option<chrono::DateTime<Utc>>,
}

/// Platform-scoped search over the audit stream, most recent first, bounded by
/// `limit` + `offset` for paging.
pub async fn search_events(
    db: &DatabaseConnection,
    filter: &AuditFilter,
    limit: u64,
    offset: u64,
) -> Result<Vec<audit_events::Model>, DbErr> {
    let query = within_scope(by_terms(AuditEvents::find(), filter), filter);
    within_window(query, filter)
        .order_by_desc(audit_events::Column::Seq)
        .limit(limit)
        .offset(offset)
        .all(db)
        .await
}

/// A non-empty value, or nothing: an empty search box filters nothing.
fn given(value: &Option<String>) -> Option<&str> {
    value.as_deref().filter(|s| !s.is_empty())
}

/// What the caller searched for: action, actor, outcome and free text.
fn by_terms(mut query: Select<AuditEvents>, filter: &AuditFilter) -> Select<AuditEvents> {
    if let Some(action) = given(&filter.action) {
        query = query.filter(audit_events::Column::Action.eq(action));
    }
    if let Some(actor) = given(&filter.actor) {
        query = query.filter(audit_events::Column::ActorEmail.contains(escape_like(actor)));
    }
    if let Some(outcome) = given(&filter.outcome) {
        query = query.filter(audit_events::Column::Outcome.eq(outcome));
    }
    if let Some(q) = given(&filter.q) {
        query = query.filter(
            Condition::any()
                .add(audit_events::Column::Action.contains(escape_like(q)))
                .add(audit_events::Column::ActorEmail.contains(escape_like(q)))
                .add(audit_events::Column::TargetLabel.contains(escape_like(q))),
        );
    }
    query
}

/// Which orgs and which token: the one asked for, inside the ones the caller may read.
fn within_scope(mut query: Select<AuditEvents>, filter: &AuditFilter) -> Select<AuditEvents> {
    if let Some(org_id) = filter.org_id {
        query = query.filter(audit_events::Column::OrgId.eq(org_id));
    }
    if let Some(orgs) = filter.org_scope.as_ref() {
        query = query.filter(audit_events::Column::OrgId.is_in(orgs.iter().copied()));
    }
    if let Some(token_id) = filter.token_id {
        query = query.filter(token_events::about_token(token_id));
    }
    query
}

/// Who acted (people only, on request) and when.
fn within_window(mut query: Select<AuditEvents>, filter: &AuditFilter) -> Select<AuditEvents> {
    if filter.exclude_system {
        query = query.filter(audit_events::Column::ActorType.ne(ActorType::System.as_str()));
    }
    if let Some(since) = filter.since {
        query = query.filter(audit_events::Column::CreatedAt.gte(since));
    }
    if let Some(until) = filter.until {
        query = query.filter(audit_events::Column::CreatedAt.lt(until));
    }
    query
}
