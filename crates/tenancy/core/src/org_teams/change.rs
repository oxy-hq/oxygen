//! What an app-access write changed: the app's visibility and grant list before
//! and after, for the audit row every door onto the write records.
//!
//! Read once, here, inside the write's transaction, so the three doors (the
//! org's own route, the staff console, the partner console) cannot record
//! different things, and `before` is what the write actually replaced, not what
//! the caller loaded earlier. The audit writer sits above this crate, so the
//! doors turn these into JSON (`serde_json::to_value`) and attach them to their
//! entry with `.change(..)`.

use entity::prelude::{AppMembers, AppTeamGrants, Apps};
use entity::{app_members, app_team_grants};
use sea_orm::{ColumnTrait, ConnectionTrait, DbErr, EntityTrait, QueryFilter};
use serde::Serialize;
use uuid::Uuid;

/// One grant: ids and role, never an email, so a log row holds no address.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GrantRef {
    /// `"user"` or `"team"`.
    pub kind: &'static str,
    pub id: Uuid,
    /// `"admin"` or `"member"`.
    pub role: String,
}

/// An app's audience settings at one moment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AccessSnapshot {
    pub visibility: String,
    /// Sorted by kind then id, so two reads of one state are equal.
    pub grants: Vec<GrantRef>,
}

/// The two sides of one write.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AccessChange {
    pub before: AccessSnapshot,
    pub after: AccessSnapshot,
}

/// The app's visibility and grants as `conn` sees them. Pass the write's own
/// transaction to read what that write sees and replaces.
pub async fn read_snapshot<C: ConnectionTrait>(
    conn: &C,
    app_id: Uuid,
) -> Result<AccessSnapshot, DbErr> {
    let visibility = Apps::find_by_id(app_id)
        .one(conn)
        .await?
        .map(|a| a.visibility)
        .unwrap_or_default();
    let mut grants: Vec<GrantRef> = AppMembers::find()
        .filter(app_members::Column::AppId.eq(app_id))
        .all(conn)
        .await?
        .into_iter()
        .map(|m| GrantRef {
            kind: "user",
            id: m.user_id,
            role: m.role,
        })
        .collect();
    grants.extend(
        AppTeamGrants::find()
            .filter(app_team_grants::Column::AppId.eq(app_id))
            .all(conn)
            .await?
            .into_iter()
            .map(|g| GrantRef {
                kind: "team",
                id: g.team_id,
                role: g.role,
            }),
    );
    grants.sort_by(|a, b| (a.kind, a.id).cmp(&(b.kind, b.id)));
    Ok(AccessSnapshot { visibility, grants })
}
