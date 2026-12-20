//! The audience read against the authorization model, person by person.
//!
//! `oxy_tenancy::org_teams::audience` restates `Ring::AppAccess` and
//! `Ring::AppAdmin` over rows, so it could drift from them. For every person in
//! a seeded org this loads their facts with the real loader and asks
//! `oxy_authz::allows`: someone is in the audience exactly when the model lets
//! them open the app, and is its `admin` exactly when it lets them administer it.
//!
//! The world is the hard cases: an owner, an admin, two overlapping teams, a
//! direct grant, a team grant, members removed from the org with their grant
//! rows left behind (inserted by hand: removal now deletes them), a frontline
//! worker, and a suspended one.
//!
//! Run with:
//! `cargo nextest run -p oxy-api-tenancy --test integration -E 'test(app_audience_differential)'`

use std::collections::HashMap;

use entity::org_members::OrgRole;
use entity::{org_frontline_members, org_members, users};
use oxy_access::Caller;
use oxy_access::loader::load_principal_facts;
use oxy_authz::{Action, Resource, allows};
use oxy_tenancy::org_teams::audience::{AudienceDto, MAX_PEOPLE, read_audience};
use sea_orm::{ActiveModelTrait, DatabaseConnection, EntityTrait, Set};
use uuid::Uuid;

use crate::access_fixture::{
    enroll_frontline, grant_team, grant_user, join, seed_app, seed_org, seed_team, seed_user,
    seed_workspace, team_member,
};
use crate::common::test_db;

pub(crate) struct World {
    pub(crate) org_id: Uuid,
    /// Every user seeded, by the name the case gave them.
    pub(crate) people: HashMap<&'static str, users::Model>,
    pub(crate) restricted: entity::apps::Model,
    pub(crate) open: entity::apps::Model,
}

async fn suspended_crew(db: &DatabaseConnection, org_id: Uuid, user_id: Uuid) {
    org_frontline_members::ActiveModel {
        org_id: Set(org_id),
        user_id: Set(user_id),
        status: Set(org_frontline_members::STATUS_SUSPENDED.into()),
        created_at: Set(chrono::Utc::now().into()),
        ..Default::default()
    }
    .insert(db)
    .await
    .expect("seed suspended crew");
}

pub(crate) async fn world(db: &DatabaseConnection) -> World {
    let org = seed_org(db).await;
    let ws = seed_workspace(db, org.id).await;
    let mut people = HashMap::new();
    for tag in [
        "owner",
        "admin",
        "plain",
        "team1",
        "both",
        "direct",
        "teamadmin",
        "removed",
        "removed_admin",
        "crew",
        "crew_admin",
        "suspended",
        "outsider",
    ] {
        people.insert(tag, seed_user(db, tag).await);
    }
    let id = |tag: &str| people[tag].id;
    join(db, org.id, id("owner"), OrgRole::Owner).await;
    join(db, org.id, id("admin"), OrgRole::Admin).await;
    for tag in ["plain", "team1", "both", "direct", "teamadmin"] {
        join(db, org.id, id(tag), OrgRole::Member).await;
    }
    let team1 = seed_team(db, org.id, "Finance").await;
    let team2 = seed_team(db, org.id, "Ops").await;
    for tag in ["team1", "both", "removed"] {
        team_member(db, team1, id(tag)).await;
    }
    for tag in ["both", "teamadmin"] {
        team_member(db, team2, id(tag)).await;
    }
    enroll_frontline(db, org.id, id("crew")).await;
    enroll_frontline(db, org.id, id("crew_admin")).await;
    suspended_crew(db, org.id, id("suspended")).await;

    let restricted = seed_app(db, org.id, ws, "members").await;
    grant_team(db, restricted.id, team1, "member").await;
    grant_team(db, restricted.id, team2, "admin").await;
    grant_user(db, restricted.id, id("direct"), "member").await;
    for (tag, role) in [
        ("crew", "member"),
        ("crew_admin", "admin"),
        ("suspended", "member"),
        ("removed", "member"),
        ("removed_admin", "admin"),
    ] {
        grant_user(db, restricted.id, id(tag), role).await;
    }

    let open = seed_app(db, org.id, ws, "org").await;
    grant_user(db, open.id, id("direct"), "admin").await;
    grant_team(db, open.id, team1, "member").await;
    grant_user(db, open.id, id("crew"), "member").await;
    grant_user(db, open.id, id("removed"), "member").await;

    World {
        org_id: org.id,
        people,
        restricted,
        open,
    }
}

/// What the model says about one person and one app, with facts from the loader.
async fn model_says(
    db: &DatabaseConnection,
    user: &users::Model,
    app: &entity::apps::Model,
) -> (bool, bool) {
    let caller = Caller::without_credential(user.id, user.email.as_deref().unwrap_or_default());
    let facts = load_principal_facts(db, &caller).await.expect("facts load");
    let resource = Resource::app_with_visibility(app.id, app.org_id, app.visibility == "members");
    (
        allows(&facts, Action::AppAccess, &resource),
        allows(&facts, Action::AppAdmin, &resource),
    )
}

async fn assert_agrees(db: &DatabaseConnection, w: &World, app: &entity::apps::Model) {
    let audience = read_audience(db, app).await.expect("audience");
    assert!(!audience.truncated);
    for (tag, user) in &w.people {
        let (opens, administers) = model_says(db, user, app).await;
        let listed = audience.people.iter().find(|p| p.user_id == user.id);
        assert_eq!(
            listed.is_some(),
            opens,
            "{tag} on the {} app: listed={}, model opens={opens}",
            app.visibility,
            listed.is_some()
        );
        if let Some(p) = listed {
            assert_eq!(
                p.app_role == "admin",
                administers,
                "{tag} on the {} app: app_role={}, model administers={administers}",
                app.visibility,
                p.app_role
            );
            assert!(!p.via.is_empty(), "{tag} is listed with a reason");
        }
    }
    assert_eq!(audience.total as usize, audience.people.len());
}

#[tokio::test]
async fn the_audience_of_a_restricted_app_is_who_the_model_lets_in() {
    let db = test_db().await;
    let w = world(&db).await;
    assert_agrees(&db, &w, &w.restricted).await;
}

#[tokio::test]
async fn the_audience_of_an_org_wide_app_is_who_the_model_lets_in() {
    let db = test_db().await;
    let w = world(&db).await;
    assert_agrees(&db, &w, &w.open).await;
}

fn via_kinds(audience: &AudienceDto, user_id: Uuid) -> Vec<&'static str> {
    audience
        .people
        .iter()
        .find(|p| p.user_id == user_id)
        .map(|p| p.via.iter().map(|v| v.kind).collect())
        .unwrap_or_default()
}

/// The reasons, not just the verdict: an overlapping pair of teams, an officer
/// on a restricted app, a crew worker and a removed member's leftover row.
#[tokio::test]
async fn each_person_carries_the_reasons_they_get_in() {
    let db = test_db().await;
    let w = world(&db).await;
    let audience = read_audience(&db, &w.restricted).await.expect("audience");
    let id = |tag: &str| w.people[tag].id;

    assert_eq!(via_kinds(&audience, id("owner")), ["officer"]);
    assert_eq!(via_kinds(&audience, id("both")), ["team", "team"]);
    assert_eq!(via_kinds(&audience, id("direct")), ["direct"]);
    assert_eq!(via_kinds(&audience, id("crew")), ["direct"]);
    assert!(via_kinds(&audience, id("plain")).is_empty(), "not granted");
    assert!(
        via_kinds(&audience, id("removed")).is_empty(),
        "no longer a member"
    );
    assert!(
        via_kinds(&audience, id("suspended")).is_empty(),
        "suspended crew"
    );

    let both = audience
        .people
        .iter()
        .find(|p| p.user_id == id("both"))
        .unwrap();
    assert_eq!(both.app_role, "admin", "the stronger team grant wins");
    assert_eq!(both.kind, "member");
    let crew = audience
        .people
        .iter()
        .find(|p| p.user_id == id("crew"))
        .unwrap();
    assert_eq!((crew.kind, crew.org_role), ("frontline", None));
    let names: Vec<_> = audience
        .people
        .iter()
        .map(|p| p.name.to_lowercase())
        .collect();
    assert!(
        names.windows(2).all(|w| w[0] <= w[1]),
        "sorted by name: {names:?}"
    );

    let open = read_audience(&db, &w.open).await.expect("audience");
    assert_eq!(via_kinds(&open, id("plain")), ["open"]);
    assert_eq!(via_kinds(&open, id("direct")), ["open", "direct"]);
    assert_eq!(via_kinds(&open, id("owner")), ["officer", "open"]);
    let _ = w.org_id;
}

/// An org-wide app lists its first page by name and still counts everyone.
#[tokio::test]
async fn a_large_org_wide_audience_is_capped_and_still_counted() {
    let db = test_db().await;
    let org = seed_org(&db).await;
    let ws = seed_workspace(&db, org.id).await;
    let app = seed_app(&db, org.id, ws, "org").await;
    let extra = 5;
    let n = MAX_PEOPLE + extra;
    let mut rows = Vec::with_capacity(n);
    let mut members = Vec::with_capacity(n);
    for i in 0..n {
        let id = Uuid::new_v4();
        rows.push(users::ActiveModel {
            id: Set(id),
            email: Set(Some(format!("p{i:04}-{id}@cap.test"))),
            name: Set(format!("Person {i:04}")),
            picture: Set(None),
            email_verified: Set(true),
            status: Set(users::UserStatus::Active),
            ..Default::default()
        });
        members.push(org_members::ActiveModel {
            id: Set(Uuid::new_v4()),
            org_id: Set(org.id),
            user_id: Set(id),
            role: Set(OrgRole::Member),
            ..Default::default()
        });
    }
    users::Entity::insert_many(rows)
        .exec(&db)
        .await
        .expect("seed users");
    org_members::Entity::insert_many(members)
        .exec(&db)
        .await
        .expect("seed members");

    let audience = read_audience(&db, &app).await.expect("audience");
    assert_eq!(audience.total as usize, n);
    assert!(audience.truncated);
    assert_eq!(audience.people.len(), MAX_PEOPLE);
    assert_eq!(audience.people[0].name, "Person 0000");
    assert_eq!(
        audience.people[MAX_PEOPLE - 1].name,
        format!("Person {:04}", MAX_PEOPLE - 1)
    );
}
