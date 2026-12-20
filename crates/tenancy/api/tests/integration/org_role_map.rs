//! The org's role map (`oxy_tenancy::org_teams::role_map`) and the staff route
//! that serves it.
//!
//! The map states reasons (an officer, an org-wide app, a grant) and a reader
//! puts them together with `reasons`. Expanded that way it must equal
//! `read_audience` for every app and every person, which
//! `app_audience_differential` in turn holds to `oxy_authz::allows`. The world
//! is that suite's: officers, overlapping teams, a direct grant, removed
//! members with leftover rows, crew and suspended crew.
//!
//! The org's own route (`GET /orgs/{id}/role-map`, Settings → Roles) serves the
//! same map behind the gate the app access routes take.
//!
//! Run with:
//! `cargo nextest run -p oxy-api-tenancy --test integration -E 'test(org_role_map)'`

use axum::extract::Path;
use axum::http::StatusCode;
use entity::apps;
use entity::workspace_members::{self, WorkspaceRole};
use oxy_access::org_rows;
use oxy_access::role_guards::OrgAdmin;
use oxy_api_tenancy::admin::orgs::get_org_roles;
use oxy_api_tenancy::org_teams::app_access::get_org_role_map;
use oxy_authz::AuthenticatedUser;
use oxy_authz::org_context::OrgContext;
use oxy_tenancy::org_teams::audience::read_audience;
use oxy_tenancy::org_teams::role_map::{
    MAX_MAP_APPS, MapPerson, RoleMapDto, app_role, read_role_map, reasons,
};
use sea_orm::{ActiveModelTrait, ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter, Set};
use uuid::Uuid;

use crate::access_fixture::{actor_of, seed_app};
use crate::admin_staff_scope_directories::fixture::{self, Reply, as_actor, reply, scope_of};
use crate::app_audience_differential::{World, world};
use crate::common::test_db;

fn person(map: &RoleMapDto, id: Uuid) -> Option<&MapPerson> {
    map.people.iter().find(|p| p.user_id == id)
}

/// For one app: the map, expanded, says what the audience read says, person
/// by person, and lists nobody the audience does not explain.
async fn assert_expands_to_audience(
    db: &DatabaseConnection,
    map: &RoleMapDto,
    app: &entity::apps::Model,
) {
    let audience = read_audience(db, app).await.expect("audience");
    let column = map
        .apps
        .iter()
        .find(|a| a.id == app.id)
        .expect("app listed");
    for listed in &audience.people {
        let p = person(map, listed.user_id)
            .unwrap_or_else(|| panic!("{} is in the audience and not on the map", listed.name));
        let via = reasons(p, column);
        assert_eq!(via, listed.via, "{} on {}", listed.name, app.visibility);
        assert_eq!(app_role(&via), Some(listed.app_role), "{}", listed.name);
        assert_eq!((p.kind, p.org_role), (listed.kind, listed.org_role));
    }
    for p in &map.people {
        let in_audience = audience.people.iter().any(|a| a.user_id == p.user_id);
        let via = reasons(p, column);
        assert_eq!(
            !via.is_empty(),
            in_audience,
            "{} on {}",
            p.name,
            app.visibility
        );
    }
}

#[tokio::test]
async fn the_map_expands_to_each_apps_audience() {
    let db = test_db().await;
    let w = world(&db).await;
    let map = read_role_map(&db, w.org_id).await.expect("role map");
    assert_eq!(map.apps.len(), 2);
    assert_expands_to_audience(&db, &map, &w.restricted).await;
    assert_expands_to_audience(&db, &map, &w.open).await;
}

async fn raise_on_workspace(db: &DatabaseConnection, ws: Uuid, user: Uuid, role: WorkspaceRole) {
    let now = chrono::Utc::now();
    workspace_members::ActiveModel {
        id: Set(Uuid::new_v4()),
        workspace_id: Set(ws),
        user_id: Set(user),
        role: Set(role),
        created_at: Set(now.into()),
        updated_at: Set(now.into()),
    }
    .insert(db)
    .await
    .expect("seed workspace row");
}

fn id_of(w: &World, tag: &str) -> Uuid {
    w.people[tag].id
}

/// The list of apps stops at the cap; the counts do not. The restricted app
/// that sorts last is past the cap, so a count over the list would miss it.
#[tokio::test]
async fn restricted_apps_are_counted_past_the_cap() {
    let db = test_db().await;
    let w = world(&db).await;
    let ws = read_role_map(&db, w.org_id)
        .await
        .expect("role map")
        .workspaces[0]
        .id;
    for _ in 0..MAX_MAP_APPS {
        seed_app(&db, w.org_id, ws, "org").await;
    }
    let last = seed_app(&db, w.org_id, ws, "members").await;
    let mut last: apps::ActiveModel = last.into();
    last.name = Set("zzz, sorts last".into());
    let last = last.update(&db).await.expect("rename app");

    let map = read_role_map(&db, w.org_id).await.expect("role map");
    assert_eq!(map.apps.len(), MAX_MAP_APPS);
    assert!(map.apps.iter().all(|a| a.id != last.id), "past the cap");
    assert_eq!(map.counts.apps, MAX_MAP_APPS as u64 + 3);
    assert_eq!(map.apps_total, map.counts.apps);
    assert_eq!(map.counts.restricted_apps, 2);
}

/// The parts the audience read has no word for: the org role, what it gives
/// on the workspace, the teams, the counts and the order.
#[tokio::test]
async fn the_map_states_org_roles_workspace_roles_teams_and_counts() {
    let db = test_db().await;
    let w = world(&db).await;
    let first = read_role_map(&db, w.org_id).await.expect("role map");
    let ws = first.workspaces[0].id;
    raise_on_workspace(&db, ws, id_of(&w, "plain"), WorkspaceRole::Admin).await;
    raise_on_workspace(&db, ws, id_of(&w, "admin"), WorkspaceRole::Viewer).await;
    let map = read_role_map(&db, w.org_id).await.expect("role map");

    let c = &map.counts;
    assert_eq!((c.owners, c.admins, c.members), (1, 1, 5));
    assert_eq!(
        (c.crew, c.teams, c.apps),
        (2, 2, 2),
        "suspended crew is not counted"
    );
    assert_eq!(map.apps_total, 2);
    assert_eq!(c.restricted_apps, 1);

    // Seven members and the two active crew who hold a grant. Removed members,
    // the suspended worker and the outsider hold nothing and are not people here.
    assert_eq!(map.people.len(), 9);
    assert_eq!(map.people_total, 9);
    for gone in ["removed", "removed_admin", "suspended", "outsider"] {
        assert!(person(&map, id_of(&w, gone)).is_none(), "{gone}");
    }
    let order: Vec<_> = map.people.iter().map(|p| (p.kind, p.org_role)).collect();
    assert_eq!(order[0], ("member", Some("owner")));
    assert_eq!(order[1], ("member", Some("admin")));
    assert!(order[2..7].iter().all(|o| *o == ("member", Some("member"))));
    assert!(order[7..].iter().all(|o| *o == ("frontline", None)));

    let owner = person(&map, id_of(&w, "owner")).unwrap();
    assert_eq!(owner.every_app_role, Some("admin"));
    assert_eq!(
        (owner.workspaces[0].role, owner.workspaces[0].source),
        ("owner", "org")
    );
    let plain = person(&map, id_of(&w, "plain")).unwrap();
    assert_eq!(plain.every_app_role, None);
    assert_eq!(
        (plain.workspaces[0].role, plain.workspaces[0].source),
        ("admin", "override"),
        "a row on the workspace raises a member"
    );
    let admin = person(&map, id_of(&w, "admin")).unwrap();
    assert_eq!(
        (admin.workspaces[0].role, admin.workspaces[0].source),
        ("admin", "org"),
        "a row never lowers the org's role"
    );
    let crew = person(&map, id_of(&w, "crew")).unwrap();
    assert!(crew.workspaces.is_empty(), "crew hold no workspace role");

    let names: Vec<_> = map.teams.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(names, ["Finance", "Ops"]);
    assert_eq!((map.teams[0].members, map.teams[1].members), (3, 2));
    let both = person(&map, id_of(&w, "both")).unwrap();
    assert_eq!(both.teams, [map.teams[0].id, map.teams[1].id]);
    assert!(plain.teams.is_empty());
}

/// An org with nobody and nothing answers an empty map, not an error.
#[tokio::test]
async fn an_empty_org_has_an_empty_map() {
    let db = test_db().await;
    let org = crate::access_fixture::seed_org(&db).await;
    let map = read_role_map(&db, org.id).await.expect("role map");
    assert!(map.people.is_empty() && map.apps.is_empty() && map.teams.is_empty());
    assert_eq!(map.people_total, 0);
    assert_eq!(map.counts, Default::default());
}

async fn roles_as(db: &DatabaseConnection, actor: &AuthenticatedUser, org: Uuid) -> Reply {
    reply(get_org_roles(as_actor(actor), scope_of(db, actor).await, Path(org)).await).await
}

/// The route is fenced as the org's detail is: a bounded grant reads its own
/// orgs and gets a missing org's 404 for any other.
#[tokio::test]
async fn a_bounded_grant_reads_the_roles_of_its_own_orgs_only() {
    let w = fixture::world().await;
    let member = fixture::seed_user(&w.db, "member@staff-scope.test").await;
    fixture::member_of(
        &w.db,
        member.id,
        w.org_a,
        entity::org_members::OrgRole::Owner,
    )
    .await;

    let own = roles_as(&w.db, &w.bounded, w.org_a).await;
    assert_eq!(own.status, StatusCode::OK);
    assert_eq!(own.body["counts"]["owners"], 1);
    assert_eq!(own.body["people"][0]["org_role"], "owner");
    assert_eq!(
        roles_as(&w.db, &w.bounded, w.org_b).await.status,
        StatusCode::NOT_FOUND
    );
    for (who, actor) in w.everything_readers() {
        let other = roles_as(&w.db, actor, w.org_b).await;
        assert_eq!(other.status, StatusCode::OK, "{who}");
        let missing = roles_as(&w.db, actor, Uuid::new_v4()).await;
        assert_eq!(missing.status, StatusCode::NOT_FOUND, "{who}");
    }
}

/// The context `org_middleware` resolves for one of the org's own people.
async fn context_of(db: &DatabaseConnection, w: &World, tag: &str) -> OrgContext {
    let org = entity::organizations::Entity::find_by_id(w.org_id)
        .one(db)
        .await
        .expect("read org")
        .expect("org");
    let membership = entity::org_members::Entity::find()
        .filter(entity::org_members::Column::OrgId.eq(w.org_id))
        .filter(entity::org_members::Column::UserId.eq(id_of(w, tag)))
        .one(db)
        .await
        .expect("read membership")
        .expect("membership");
    OrgContext {
        org: org_rows::org_row(org),
        membership: org_rows::membership(membership),
        is_global_override: false,
    }
}

async fn own_map_as(
    db: &DatabaseConnection,
    w: &World,
    tag: &str,
) -> Result<RoleMapDto, StatusCode> {
    let ctx = context_of(db, w, tag).await;
    let map = get_org_role_map(OrgAdmin(ctx), actor_of(&w.people[tag])).await?;
    Ok(map.0)
}

/// The org's own route answers the map the staff route answers, for the org
/// the request resolved, to an owner and to an admin.
#[tokio::test]
async fn an_org_officer_reads_their_own_orgs_map() {
    let db = test_db().await;
    let w = world(&db).await;
    let other = world(&db).await;
    let expected = read_role_map(&db, w.org_id).await.expect("role map");
    assert_eq!(expected.people.len(), 9);
    for officer in ["owner", "admin"] {
        let got = own_map_as(&db, &w, officer).await.expect(officer);
        assert_eq!(got, expected, "{officer}");
        assert!(
            person(&got, id_of(&other, "owner")).is_none(),
            "another org's people are not on the map"
        );
    }
}

/// The extractor in front admits more than may manage access, so the handler
/// narrows it: a plain member who got past it is still refused.
#[tokio::test]
async fn a_plain_member_is_refused_the_orgs_map() {
    let db = test_db().await;
    let w = world(&db).await;
    for tag in ["plain", "both"] {
        assert_eq!(
            own_map_as(&db, &w, tag).await.err(),
            Some(StatusCode::FORBIDDEN),
            "{tag}"
        );
    }
}
