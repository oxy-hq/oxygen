//! `GET /admin/users/{id}/access` — one person's access across every tier, as the
//! caller's grant reaches it.
//!
//! The seeded person is a plain member of org A who is also a Global Admin: a team
//! gives them a restricted app, a row on a workspace raises them there, and they hold
//! a position at a place. A grant bounded to org B sees none of it, and a grant
//! bounded to org A sees it without the orgs it does not reach.

use axum::extract::Path;
use axum::http::StatusCode;
use chrono::Utc;
use entity::org_members::OrgRole;
use entity::workspace_members::{self, WorkspaceRole};
use entity::{
    app_members, app_team_grants, apps, locations, org_role_members, org_roles, org_team_members,
    org_teams,
};
use oxy_api_identity::admin::users_admin::get_user_access;
use oxy_authz::AuthenticatedUser;
use sea_orm::{ActiveModelTrait, ActiveValue, DatabaseConnection};
use serde_json::Value;
use uuid::Uuid;

use super::fixture::{Reply, World, as_actor, grant, grant_as, member_of, reply, seed_user, world};

async fn access_as(actor: &AuthenticatedUser, user: Uuid) -> Reply {
    reply(get_user_access(as_actor(actor), Path(user)).await).await
}

async fn app(db: &DatabaseConnection, org: Uuid, workspace: Uuid, slug: &str, vis: &str) -> Uuid {
    let id = Uuid::new_v4();
    apps::ActiveModel {
        id: ActiveValue::Set(id),
        org_id: ActiveValue::Set(org),
        project_id: ActiveValue::Set(workspace),
        slug: ActiveValue::Set(slug.into()),
        name: ActiveValue::Set(format!("App {slug}")),
        branch: ActiveValue::Set("main".into()),
        source_repo: ActiveValue::Set("git@example.com:x/y.git".into()),
        status: ActiveValue::Set("active".into()),
        source_type: ActiveValue::Set("s3".into()),
        source_config: ActiveValue::Set(serde_json::json!({})),
        visibility: ActiveValue::Set(vis.into()),
        published_at: ActiveValue::Set(Some(Utc::now().fixed_offset())),
        ..Default::default()
    }
    .insert(db)
    .await
    .expect("seed app");
    id
}

struct Cast {
    person: AuthenticatedUser,
    restricted: Uuid,
    restricted_other: Uuid,
    open: Uuid,
    team: Uuid,
}

/// A workspace row that raises `user` to admin on one workspace.
async fn raise_on_workspace(db: &DatabaseConnection, workspace: Uuid, user: Uuid) {
    workspace_members::ActiveModel {
        id: ActiveValue::Set(Uuid::new_v4()),
        workspace_id: ActiveValue::Set(workspace),
        user_id: ActiveValue::Set(user),
        role: ActiveValue::Set(WorkspaceRole::Admin),
        created_at: ActiveValue::Set(Utc::now().fixed_offset()),
        updated_at: ActiveValue::Set(Utc::now().fixed_offset()),
    }
    .insert(db)
    .await
    .expect("seed workspace override");
}

/// A team in `org` with `user` as its one member.
async fn team_of(db: &DatabaseConnection, org: Uuid, user: Uuid) -> Uuid {
    let team = Uuid::new_v4();
    org_teams::ActiveModel {
        id: ActiveValue::Set(team),
        org_id: ActiveValue::Set(org),
        name: ActiveValue::Set("Store managers".into()),
        description: ActiveValue::Set(None),
        created_at: ActiveValue::Set(Utc::now().fixed_offset()),
        updated_at: ActiveValue::Set(Utc::now().fixed_offset()),
        created_by: ActiveValue::Set(None),
    }
    .insert(db)
    .await
    .expect("seed team");
    org_team_members::ActiveModel {
        id: ActiveValue::Set(Uuid::new_v4()),
        team_id: ActiveValue::Set(team),
        user_id: ActiveValue::Set(user),
        created_at: ActiveValue::Set(Utc::now().fixed_offset()),
        created_by: ActiveValue::Set(None),
    }
    .insert(db)
    .await
    .expect("seed team member");
    team
}

async fn grant_team_admin(db: &DatabaseConnection, app: Uuid, team: Uuid) {
    app_team_grants::ActiveModel {
        id: ActiveValue::Set(Uuid::new_v4()),
        app_id: ActiveValue::Set(app),
        team_id: ActiveValue::Set(team),
        role: ActiveValue::Set("admin".into()),
        created_at: ActiveValue::Set(Utc::now().fixed_offset()),
        created_by: ActiveValue::Set(None),
    }
    .insert(db)
    .await
    .expect("seed team grant");
}

async fn cast(w: &World) -> Cast {
    let db = &w.db;
    let person = seed_user(db, "person@tenant.test").await;
    grant(db, &person.email.clone().unwrap(), None).await;
    member_of(db, person.id, w.org_a, OrgRole::Member).await;
    raise_on_workspace(db, w.ws_a, person.id).await;

    // A team, granted a restricted app; another restricted app nobody granted them.
    let team = team_of(db, w.org_a, person.id).await;
    let restricted = app(db, w.org_a, w.ws_a, "ops", "members").await;
    let restricted_other = app(db, w.org_a, w.ws_a, "finance", "members").await;
    let open = app(db, w.org_a, w.ws_a, "wiki", "org").await;
    grant_team_admin(db, restricted, team).await;
    Cast {
        person,
        restricted,
        restricted_other,
        open,
        team,
    }
}

fn find<'a>(rows: &'a Value, key: &str, want: &str) -> &'a Value {
    rows.as_array()
        .expect("rows")
        .iter()
        .find(|r| r[key] == want)
        .unwrap_or_else(|| panic!("no row with {key}={want} in {rows}"))
}

#[tokio::test]
async fn one_person_across_every_tier() {
    let w = world().await;
    let c = cast(&w).await;
    let got = access_as(&w.unbounded, c.person.id).await;
    assert_eq!(got.status, StatusCode::OK, "{}", got.body);
    let body = &got.body;

    assert_eq!(body["user"]["email"], "person@tenant.test");
    assert_eq!(body["is_global_owner"], false);
    assert_eq!(body["platform"]["role"], "global_admin");
    assert_eq!(body["platform"]["role_label"], "Global Admin");
    assert_eq!(body["platform"]["scope_all"], true);
    assert_eq!(body["platform"]["expired"], false);
    assert!(
        body["platform"]["capabilities"]
            .as_array()
            .unwrap()
            .contains(&Value::from("manage_apps"))
    );

    let org = &body["orgs"][0];
    assert_eq!(org["org_id"], w.org_a.to_string());
    assert_eq!(org["role"], "member");
    assert_eq!(org["teams"][0]["id"], c.team.to_string());
    let ws = find(&org["workspaces"], "id", &w.ws_a.to_string());
    assert_eq!(
        (ws["role"].as_str(), ws["source"].as_str()),
        (Some("admin"), Some("override"))
    );

    // The team's grant reaches the restricted app, the ungranted one is not listed,
    // and the open one is open to a member with no role.
    let apps = &org["apps"];
    let ops = find(apps, "app_id", &c.restricted.to_string());
    assert_eq!(
        (ops["role"].as_str(), ops["visibility"].as_str()),
        (Some("admin"), Some("members"))
    );
    assert_eq!(ops["via"], serde_json::json!(["team"]));
    let wiki = find(apps, "app_id", &c.open.to_string());
    assert!(wiki["role"].is_null());
    assert_eq!(wiki["via"], serde_json::json!(["open"]));
    assert!(
        !apps
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a["app_id"] == c.restricted_other.to_string()),
        "a restricted app nobody granted them must not be listed"
    );

    assert_eq!(body["tokens"]["total"], 0);
    assert_eq!(body["assume"], serde_json::json!([]));
    assert_eq!(body["partners"], serde_json::json!([]));
    assert_eq!(body["frontline"], serde_json::json!([]));
}

/// The position "Shift lead", held by `user` at the place "Downtown".
async fn shift_lead_downtown(db: &DatabaseConnection, org: Uuid, user: Uuid) {
    let role = Uuid::new_v4();
    org_roles::ActiveModel {
        id: ActiveValue::Set(role),
        org_id: ActiveValue::Set(org),
        name: ActiveValue::Set("Shift lead".into()),
        scope: ActiveValue::Set("location".into()),
        created_at: ActiveValue::Set(Utc::now().fixed_offset()),
        updated_at: ActiveValue::Set(Utc::now().fixed_offset()),
    }
    .insert(db)
    .await
    .expect("seed position");
    let place = place_downtown(db, org).await;
    org_role_members::ActiveModel {
        id: ActiveValue::Set(Uuid::new_v4()),
        org_id: ActiveValue::Set(org),
        role_id: ActiveValue::Set(role),
        user_id: ActiveValue::Set(user),
        location_id: ActiveValue::Set(Some(place)),
        supervisor_id: ActiveValue::Set(None),
        created_at: ActiveValue::Set(Utc::now().fixed_offset()),
    }
    .insert(db)
    .await
    .expect("seed assignment");
}

async fn place_downtown(db: &DatabaseConnection, org: Uuid) -> Uuid {
    let place = Uuid::new_v4();
    locations::ActiveModel {
        id: ActiveValue::Set(place),
        org_id: ActiveValue::Set(org),
        name: ActiveValue::Set("Downtown".into()),
        status: ActiveValue::Set("open".into()),
        timezone: ActiveValue::Set("UTC".into()),
        external_id: ActiveValue::Set(None),
        parent_id: ActiveValue::Set(None),
        kind: ActiveValue::Set(None),
        created_at: ActiveValue::Set(Utc::now().fixed_offset()),
        updated_at: ActiveValue::Set(Utc::now().fixed_offset()),
    }
    .insert(db)
    .await
    .expect("seed place");
    place
}

async fn direct_member(db: &DatabaseConnection, app: Uuid, user: Uuid) {
    app_members::ActiveModel {
        id: ActiveValue::Set(Uuid::new_v4()),
        app_id: ActiveValue::Set(app),
        user_id: ActiveValue::Set(user),
        role: ActiveValue::Set("member".into()),
        created_at: ActiveValue::Set(Utc::now().fixed_offset()),
        created_by: ActiveValue::Set(None),
    }
    .insert(db)
    .await
    .expect("seed direct grant");
}

#[tokio::test]
async fn positions_direct_grants_and_officers_show_their_source() {
    let w = world().await;
    let c = cast(&w).await;
    shift_lead_downtown(&w.db, w.org_a, c.person.id).await;
    // A direct member row on the restricted app AND the team's admin grant: admin, both ways.
    direct_member(&w.db, c.restricted_other, c.person.id).await;

    let got = access_as(&w.unbounded, c.person.id).await;
    let org = &got.body["orgs"][0];
    let lead = &org["positions"][0];
    assert_eq!(
        (
            lead["name"].as_str(),
            lead["scope"].as_str(),
            lead["location_name"].as_str()
        ),
        (Some("Shift lead"), Some("location"), Some("Downtown"))
    );
    let finance = find(&org["apps"], "app_id", &c.restricted_other.to_string());
    assert_eq!(
        (finance["role"].as_str(), finance["via"].clone()),
        (Some("member"), serde_json::json!(["direct"]))
    );

    // An org owner is an officer on every app, whatever the grants say.
    let boss = seed_user(&w.db, "boss@tenant.test").await;
    member_of(&w.db, boss.id, w.org_a, OrgRole::Owner).await;
    let got = access_as(&w.unbounded, boss.id).await;
    let ops = find(
        &got.body["orgs"][0]["apps"],
        "app_id",
        &c.restricted.to_string(),
    );
    assert_eq!(
        (ops["role"].as_str(), ops["via"].clone()),
        (Some("admin"), serde_json::json!(["officer"]))
    );
}

#[tokio::test]
async fn a_bounded_grant_sees_only_the_orgs_in_its_reach() {
    let w = world().await;
    let c = cast(&w).await;
    // The person is also a member of org B, which the bounded grant does not reach.
    member_of(&w.db, c.person.id, w.org_b, OrgRole::Admin).await;

    let all = access_as(&w.unbounded, c.person.id).await;
    assert_eq!(all.body["orgs"].as_array().unwrap().len(), 2);

    let narrowed = access_as(&w.bounded, c.person.id).await;
    assert_eq!(narrowed.status, StatusCode::OK, "{}", narrowed.body);
    let orgs = narrowed.body["orgs"].as_array().unwrap();
    assert_eq!(orgs.len(), 1);
    assert_eq!(orgs[0]["org_id"], w.org_a.to_string());

    // A person the grant cannot see at all answers what a missing one does.
    let in_b_only = seed_user(&w.db, "only-b@tenant.test").await;
    member_of(&w.db, in_b_only.id, w.org_b, OrgRole::Member).await;
    let refused = access_as(&w.bounded, in_b_only.id).await;
    assert_eq!(refused.status, StatusCode::NOT_FOUND);
    let missing = access_as(&w.bounded, Uuid::new_v4()).await;
    assert_eq!(refused.body, missing.body);
}

/// Which orgs another person's bounded grant names is itself tenant data: a caller
/// bounded to org A learns that the grant reaches A, and nothing about B.
#[tokio::test]
async fn another_grants_scope_is_narrowed_to_the_callers_reach() {
    let w = world().await;
    let peer = seed_user(&w.db, "peer@tenant.test").await;
    grant_as(
        &w.db,
        "peer@tenant.test",
        "app_operator",
        Some(&[w.org_a, w.org_b]),
    )
    .await;
    member_of(&w.db, peer.id, w.org_a, OrgRole::Member).await;
    let scope_ids = |got: &Reply| -> Vec<String> {
        let mut ids: Vec<String> = got.body["platform"]["scope_orgs"]
            .as_array()
            .expect("scope_orgs")
            .iter()
            .map(|o| o["id"].as_str().expect("id").to_string())
            .collect();
        ids.sort();
        ids
    };

    let all = access_as(&w.unbounded, peer.id).await;
    assert_eq!(all.status, StatusCode::OK, "{}", all.body);
    assert_eq!(all.body["platform"]["role"], "app_operator");
    assert_eq!(all.body["platform"]["scope_all"], false);
    let mut both = vec![w.org_a.to_string(), w.org_b.to_string()];
    both.sort();
    assert_eq!(scope_ids(&all), both);

    let narrowed = access_as(&w.bounded, peer.id).await;
    assert_eq!(narrowed.status, StatusCode::OK, "{}", narrowed.body);
    assert_eq!(scope_ids(&narrowed), vec![w.org_a.to_string()]);
}
