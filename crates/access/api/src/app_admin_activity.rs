//! When each staff grantee last signed in and last did something on the console,
//! for the grant list (`GET /api/admin/app-admins`).
//!
//! A grant nobody uses is the one worth reviewing, and nothing else on the page says
//! so. Both reads are one query for the whole page, never one per row.

use std::collections::HashMap;

use chrono::{DateTime, Utc};
use entity::{audit_events, users};
use sea_orm::sea_query::{Expr, Func};
use sea_orm::{
    ColumnTrait, ConnectionTrait, DbErr, EntityTrait, ExprTrait, QueryFilter, QuerySelect,
};
use uuid::Uuid;

/// One grantee's last sign-in and last audited action. Either is `None` when it
/// never happened (no user row yet, no audit row).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Activity {
    pub last_login_at: Option<DateTime<Utc>>,
    pub last_action_at: Option<DateTime<Utc>>,
}

/// Each person's newest audited action, in one grouped read.
async fn last_actions<C: ConnectionTrait>(
    db: &C,
    ids: Vec<Uuid>,
) -> Result<HashMap<Uuid, DateTime<Utc>>, DbErr> {
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    let rows: Vec<(Option<Uuid>, Option<chrono::DateTime<chrono::FixedOffset>>)> =
        audit_events::Entity::find()
            .select_only()
            .column(audit_events::Column::ActorUserId)
            .column_as(
                Expr::expr(Func::max(Expr::col(audit_events::Column::CreatedAt))),
                "newest",
            )
            .filter(audit_events::Column::ActorUserId.is_in(ids))
            .group_by(audit_events::Column::ActorUserId)
            .into_tuple()
            .all(db)
            .await?;
    Ok(rows
        .into_iter()
        .filter_map(|(id, at)| Some((id?, at?.with_timezone(&Utc))))
        .collect())
}

/// Activity by lowercased grant email, for exactly `emails`.
pub async fn activity_by_email<C: ConnectionTrait>(
    db: &C,
    emails: &[String],
) -> Result<HashMap<String, Activity>, DbErr> {
    if emails.is_empty() {
        return Ok(HashMap::new());
    }
    let people: Vec<(Uuid, Option<String>, chrono::DateTime<chrono::FixedOffset>)> =
        users::Entity::find()
            .select_only()
            .columns([
                users::Column::Id,
                users::Column::Email,
                users::Column::LastLoginAt,
            ])
            .filter(Expr::expr(Func::lower(Expr::col(users::Column::Email))).is_in(emails.to_vec()))
            .into_tuple()
            .all(db)
            .await?;
    let ids: Vec<Uuid> = people.iter().map(|(id, _, _)| *id).collect();
    let last_action = last_actions(db, ids).await?;
    Ok(people
        .into_iter()
        .filter_map(|(id, email, login)| {
            Some((
                email?.to_ascii_lowercase(),
                Activity {
                    last_login_at: Some(login.with_timezone(&Utc)),
                    last_action_at: last_action.get(&id).copied(),
                },
            ))
        })
        .collect())
}
