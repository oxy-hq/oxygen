//! What removing a person from an org ends besides the membership row.
//!
//! Teams and app grants are facts that only mean something while the person is
//! an org member: the access ring ANDs each with current membership. So a
//! removed member's leftover rows were inert, until they were invited back and
//! every one of them came alive again without anyone granting anything. The
//! removal ends them instead, in the same transaction.
//!
//! Every path that deletes an `org_members` row calls [`end_grants_on_removal`]:
//! the org's own removal, the staff console's and the partner console's.

use entity::prelude::{AppMembers, OrgFrontlineMembers, OrgTeamMembers};
use entity::{app_members, apps, org_frontline_members, org_team_members, org_teams};
use sea_orm::sea_query::Query;
use sea_orm::{ColumnTrait, ConnectionTrait, DbErr, EntityTrait, PaginatorTrait, QueryFilter};
use uuid::Uuid;

/// Delete `user_id`'s rows in `org_id`'s teams and on `org_id`'s apps. Call it
/// in the transaction that deletes their `org_members` row.
///
/// Why this cannot reach a frontline worker's grants: a worker holds an
/// `app_members` row and no `org_members` row, and this runs only when an org
/// member is removed, so a worker is never its target. One person who is both
/// (a member also enrolled as crew) keeps their app grants, which are then the
/// crew grant: they are skipped when an `org_frontline_members` row exists.
/// Team rows are always the member's own, since a worker is never in a team.
pub async fn end_grants_on_removal<C: ConnectionTrait>(
    conn: &C,
    org_id: Uuid,
    user_id: Uuid,
) -> Result<(), DbErr> {
    let org_teams = Query::select()
        .column(org_teams::Column::Id)
        .from(org_teams::Entity)
        .and_where(org_teams::Column::OrgId.eq(org_id))
        .to_owned();
    OrgTeamMembers::delete_many()
        .filter(org_team_members::Column::UserId.eq(user_id))
        .filter(org_team_members::Column::TeamId.in_subquery(org_teams))
        .exec(conn)
        .await?;

    let is_crew = OrgFrontlineMembers::find()
        .filter(org_frontline_members::Column::OrgId.eq(org_id))
        .filter(org_frontline_members::Column::UserId.eq(user_id))
        .count(conn)
        .await?
        > 0;
    if is_crew {
        return Ok(());
    }
    let org_apps = Query::select()
        .column(apps::Column::Id)
        .from(apps::Entity)
        .and_where(apps::Column::OrgId.eq(org_id))
        .to_owned();
    AppMembers::delete_many()
        .filter(app_members::Column::UserId.eq(user_id))
        .filter(app_members::Column::AppId.in_subquery(org_apps))
        .exec(conn)
        .await?;
    Ok(())
}
