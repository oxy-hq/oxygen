//! Removing a member ends what they were granted in that org.
//!
//! Removal used to delete the membership and leave their team rows and app
//! grants, so inviting them back silently restored all of it. The handler now
//! ends them in the removal's own transaction; these drive it against a real
//! database, re-add the person the way an invitation would, and read the rows.
//!
//! Run with:
//! `cargo nextest run -p oxy-api-tenancy --test integration -E 'test(member_removal)'`

use axum::extract::Path;
use axum::http::StatusCode;
use entity::org_members::OrgRole;
use entity::{app_members, app_team_grants, org_team_members};
use oxy_access::org_rows;
use oxy_access::role_guards::OrgAdmin;
use oxy_api_tenancy::organizations::remove_member;
use oxy_authz::org_context::OrgContext;
use sea_orm::{ColumnTrait, DatabaseConnection, EntityTrait, PaginatorTrait, QueryFilter};
use uuid::Uuid;

use crate::access_fixture::{
    actor_of, enroll_frontline, grant_team, grant_user, join, seed_app, seed_org, seed_team,
    seed_user, seed_workspace, team_member,
};
use crate::common::test_db;

async fn team_rows(db: &DatabaseConnection, user_id: Uuid) -> u64 {
    org_team_members::Entity::find()
        .filter(org_team_members::Column::UserId.eq(user_id))
        .count(db)
        .await
        .expect("count team rows")
}

async fn app_rows(db: &DatabaseConnection, user_id: Uuid) -> u64 {
    app_members::Entity::find()
        .filter(app_members::Column::UserId.eq(user_id))
        .count(db)
        .await
        .expect("count app grants")
}

struct Case {
    org: entity::organizations::Model,
    team: Uuid,
    app: Uuid,
    owner: entity::users::Model,
    owner_membership: entity::org_members::Model,
    leaver: Uuid,
    crew: Uuid,
}

/// An org with an owner, a leaver with a team row and two grants, and a crew
/// worker with a grant; the leaver also has rows in another org.
async fn seed_case(db: &DatabaseConnection) -> Case {
    let org = seed_org(db).await;
    let ws = seed_workspace(db, org.id).await;
    let owner = seed_user(db, "owner").await;
    let owner_membership = join(db, org.id, owner.id, OrgRole::Owner).await;
    let leaver = seed_user(db, "leaver").await;
    join(db, org.id, leaver.id, OrgRole::Member).await;
    let crew = seed_user(db, "crew").await;
    enroll_frontline(db, org.id, crew.id).await;

    let team = seed_team(db, org.id, "Finance").await;
    team_member(db, team, leaver.id).await;
    let app = seed_app(db, org.id, ws, "members").await;
    grant_team(db, app.id, team, "member").await;
    grant_user(db, app.id, leaver.id, "admin").await;
    grant_user(db, app.id, crew.id, "member").await;

    // The same person in another org keeps everything there.
    let other = seed_org(db).await;
    let other_ws = seed_workspace(db, other.id).await;
    join(db, other.id, leaver.id, OrgRole::Member).await;
    let other_team = seed_team(db, other.id, "Ops").await;
    team_member(db, other_team, leaver.id).await;
    let other_app = seed_app(db, other.id, other_ws, "members").await;
    grant_user(db, other_app.id, leaver.id, "member").await;
    Case {
        org,
        team,
        app: app.id,
        owner,
        owner_membership,
        leaver: leaver.id,
        crew: crew.id,
    }
}

async fn count_of_leaver_in_org(db: &DatabaseConnection, case: &Case) -> (u64, u64, u64) {
    let team_rows = org_team_members::Entity::find()
        .filter(org_team_members::Column::UserId.eq(case.leaver))
        .filter(org_team_members::Column::TeamId.eq(case.team))
        .count(db)
        .await
        .expect("count");
    let grants = app_members::Entity::find()
        .filter(app_members::Column::UserId.eq(case.leaver))
        .filter(app_members::Column::AppId.eq(case.app))
        .count(db)
        .await
        .expect("count");
    let team_grants = app_team_grants::Entity::find()
        .filter(app_team_grants::Column::AppId.eq(case.app))
        .count(db)
        .await
        .expect("count");
    (team_rows, grants, team_grants)
}

#[tokio::test]
async fn a_removed_member_who_is_invited_back_holds_no_team_and_no_grant() {
    let db = test_db().await;
    let case = seed_case(&db).await;
    let ctx = OrgContext {
        org: org_rows::org_row(case.org.clone()),
        membership: org_rows::membership(case.owner_membership.clone()),
        is_global_override: false,
    };
    let path = Path((case.org.id, case.leaver));
    let status = remove_member(OrgAdmin(ctx), actor_of(&case.owner), path)
        .await
        .expect("remove member");
    assert_eq!(status, StatusCode::NO_CONTENT);

    // Invite them back.
    join(&db, case.org.id, case.leaver, OrgRole::Member).await;

    let (team_rows_here, grants_here, team_grants) = count_of_leaver_in_org(&db, &case).await;
    assert_eq!(team_rows_here, 0, "no team membership comes back");
    assert_eq!(grants_here, 0, "no direct app grant comes back");
    assert_eq!(team_grants, 1, "the team's own grant is untouched");
    assert_eq!(
        team_rows(&db, case.leaver).await,
        1,
        "the other org's team row stays"
    );
    assert_eq!(
        app_rows(&db, case.leaver).await,
        1,
        "the other org's grant stays"
    );
    assert_eq!(
        app_rows(&db, case.crew).await,
        1,
        "a frontline worker's grant stays"
    );
}

/// The migration clears team rows whose person left the org, keeps a current
/// member's, and does not touch an app grant that has no membership behind it
/// (a frontline worker's looks exactly like that). A second run changes nothing.
#[tokio::test]
async fn the_cleanup_migration_removes_only_orphaned_team_rows() {
    use sea_orm::ConnectionTrait;

    let db = test_db().await;
    let org = seed_org(&db).await;
    let ws = seed_workspace(&db, org.id).await;
    let member = seed_user(&db, "member").await;
    join(&db, org.id, member.id, OrgRole::Member).await;
    let gone = seed_user(&db, "gone").await;
    let crew = seed_user(&db, "crew").await;
    enroll_frontline(&db, org.id, crew.id).await;
    let team = seed_team(&db, org.id, "Finance").await;
    team_member(&db, team, member.id).await;
    team_member(&db, team, gone.id).await;
    let app = seed_app(&db, org.id, ws, "members").await;
    grant_user(&db, app.id, crew.id, "member").await;
    grant_user(&db, app.id, gone.id, "member").await;

    for _ in 0..2 {
        db.execute_unprepared(migration::ORG_TEAM_ORPHAN_CLEANUP_SQL)
            .await
            .expect("run the cleanup");
        assert_eq!(team_rows(&db, member.id).await, 1, "a member's row stays");
        assert_eq!(team_rows(&db, gone.id).await, 0, "an orphan's row goes");
        assert_eq!(app_rows(&db, crew.id).await, 1, "a crew grant stays");
        assert_eq!(app_rows(&db, gone.id).await, 1, "app grants are not swept");
    }
}
