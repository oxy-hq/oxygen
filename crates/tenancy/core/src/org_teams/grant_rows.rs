//! The rows a full-replace of an app's grants inserts, in one transaction.

use entity::prelude::{AppMembers, AppTeamGrants};
use entity::{app_members, app_team_grants};
use http::StatusCode;
use sea_orm::{ActiveValue, ConnectionTrait, EntityTrait};
use uuid::Uuid;

use super::dto::GranteeRef;
use super::service::db_err;

type Rows = (
    Vec<app_members::ActiveModel>,
    Vec<app_team_grants::ActiveModel>,
);

fn rows_of(app_id: Uuid, actor_id: Uuid, grants: &[GranteeRef]) -> Rows {
    let mut users = Vec::new();
    let mut teams = Vec::new();
    for grant in grants {
        match grant {
            GranteeRef::User { id, role } => users.push(app_members::ActiveModel {
                id: ActiveValue::Set(Uuid::new_v4()),
                app_id: ActiveValue::Set(app_id),
                user_id: ActiveValue::Set(*id),
                role: ActiveValue::Set(role.clone()),
                created_by: ActiveValue::Set(Some(actor_id)),
                created_at: ActiveValue::NotSet,
            }),
            GranteeRef::Team { id, role } => teams.push(app_team_grants::ActiveModel {
                id: ActiveValue::Set(Uuid::new_v4()),
                app_id: ActiveValue::Set(app_id),
                team_id: ActiveValue::Set(*id),
                role: ActiveValue::Set(role.clone()),
                created_by: ActiveValue::Set(Some(actor_id)),
                created_at: ActiveValue::NotSet,
            }),
        }
    }
    (users, teams)
}

/// Insert `grants` for the app: two statements rather than up to 200 inside the
/// transaction. The cap allows a 200-grant list, and a round trip each would
/// hold the row locks that long.
pub(super) async fn insert_grants(
    txn: &impl ConnectionTrait,
    app_id: Uuid,
    actor_id: Uuid,
    grants: &[GranteeRef],
) -> Result<(), StatusCode> {
    let (users, teams) = rows_of(app_id, actor_id, grants);
    if !users.is_empty() {
        AppMembers::insert_many(users)
            .exec(txn)
            .await
            .map_err(db_err)?;
    }
    if !teams.is_empty() {
        AppTeamGrants::insert_many(teams)
            .exec(txn)
            .await
            .map_err(db_err)?;
    }
    Ok(())
}
