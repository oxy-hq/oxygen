//! The operating graph's cases that read a second surface crate: the
//! `ctx.org` directory (`oxy-api-custom-apps`' `org_directory`) and the two
//! `ctx.user.reach` compositions (`oxy-api-custom-apps`' `custom_apps_gates`
//! and the world-model adapter, `oxy_server::surface_contexts::world_model`).
//! They were
//! `oxy-api-operating-graph`'s until depth D5 moved `org_directory` up into a
//! surface; a surface's tests may not depend on another surface
//! (`internal-docs/domain-boundaries.md` S3), so they are the composition
//! root's. The fixture is that group's, included by path (`main.rs`).

use entity::app_members;
use oxy_api_custom_apps_functions::org_directory::{
    org_assignments_directory, org_places_directory,
};
use oxy_api_operating_graph::locations as places;
use oxy_surface_core::operating_graph::assignments;
use oxy_surface_core::operating_graph::dto::{AssignmentSpec, UpdateLocation};
use sea_orm::{ActiveModelTrait, ActiveValue, DatabaseConnection};
use uuid::Uuid;

use crate::common::{Schema, fresh_db};
use crate::operating_graph_fixture::*;

/// Notifications' audience rule, as production wires it
/// (`oxy_server::notifications_ports::app_notifications`), over the test's
/// own database.
fn audience() -> std::sync::Arc<
    dyn oxy_notifications_contracts::app::AppNotifications<sea_orm::DatabaseConnection>,
> {
    oxy_server::notifications_ports::app_notifications()
}

/// `ctx.org.assignments()` for `app` of `org`.
async fn assignments_of(db: &DatabaseConnection, org: Uuid, app: Uuid) -> serde_json::Value {
    org_assignments_directory((db, &*audience()), org, app)
        .await
        .expect("assignments")
}

/// `ctx.org.people()` for `app` of `org`.
async fn people_of(db: &DatabaseConnection, org: Uuid, app: Uuid) -> serde_json::Value {
    oxy_api_custom_apps_functions::org_directory::org_directory((db, &*audience()), org, app)
        .await
        .expect("people")
}

#[tokio::test]
async fn a_function_reads_the_registry_whole_and_the_roster_by_audience() {
    let (db, _url) = fresh_db(Schema::Central).await;
    let fx = seed(&db).await;
    let maria = member(&db, fx.org, "Maria").await;
    let granted = worker(&db, fx.org, "Nia", "active").await;
    let ungranted = worker(&db, fx.org, "Sam", "active").await;
    app_members::ActiveModel {
        id: ActiveValue::Set(Uuid::new_v4()),
        app_id: ActiveValue::Set(fx.app),
        user_id: ActiveValue::Set(granted),
        role: ActiveValue::Set("member".into()),
        ..Default::default()
    }
    .insert(&db)
    .await
    .expect("grant");
    for who in [maria, granted, ungranted] {
        assignments::assign(&db, fx.org, who, &at(fx.shift_lead, Some(fx.store)))
            .await
            .expect("rostered");
    }
    places::set_external_id(&db, fx.org, fx.store, "toast", "guid-1", None)
        .await
        .expect("mapped");

    // places(): the whole registry, this org's only, with the map.
    let v = org_places_directory(&db, fx.org).await.expect("places");
    assert_eq!(v["total"], 1);
    assert_eq!(v["places"][0]["name"], "Clovis");
    assert_eq!(v["places"][0]["kind"], "store");
    assert_eq!(v["places"][0]["external_ids"]["toast"], "guid-1");

    // assignments(): the member and the granted worker; not the ungranted one.
    let v = assignments_of(&db, fx.org, fx.app).await;
    let names: Vec<&str> = v["assignments"]
        .as_array()
        .expect("array")
        .iter()
        .map(|a| a["user_name"].as_str().unwrap_or(""))
        .collect();
    assert_eq!(v["total"], 2, "{names:?}");
    assert!(names.contains(&"Maria") && names.contains(&"Nia"));
    assert!(
        !names.contains(&"Sam"),
        "an ungranted worker is not this app's to name"
    );
}

/// The surfaces that answer `ctx.user.reach` compose the viewer's standing
/// (`oxy_custom_apps::reach::viewer_standing`) and positions (`held_by`) each
/// on their own since depth D5 (`reach_of_viewer` in `oxy-api-custom-apps`'
/// `custom_apps_gates`, in `oxy-server`'s world-model adapter
/// (`surface_contexts::world_model`, behind `oxy-api-world-model`'s
/// `CustomAppBoundaries` port since the custom-apps contracts wave), and, since
/// domain CA3, in `oxy-api-custom-apps-agent`'s `custom_apps_gates`, behind
/// `/semantic-query`). They must agree, for every viewer, and agree with the
/// rule over the same standing (`load_reach`): an app is named nowhere here,
/// so none is an app admin.
#[tokio::test]
async fn both_surfaces_compose_the_same_reach() {
    use oxy_surface_core::operating_graph::reach::{Caller, load_reach};
    let (db, _url) = fresh_db(Schema::Central).await;
    let fx = seed(&db).await;
    let office = member(&db, fx.org, "Office").await;
    let nia = worker(&db, fx.org, "Nia", "active").await;
    let boss = member(&db, fx.org, "Boss").await;
    assignments::assign(&db, fx.org, nia, &at(fx.shift_lead, Some(fx.store)))
        .await
        .expect("rostered");
    assignments::assign(&db, fx.org, boss, &at(fx.area_manager, None))
        .await
        .expect("org-wide");
    let as_member = Caller {
        system: false,
        app_admin: false,
        member: true,
    };
    let as_worker = Caller {
        member: false,
        ..as_member
    };
    // The membership port over this test's own database, as `AppState`
    // carries it over the process pool.
    let membership = oxy_tenancy::membership::OrgMembership::new(db.clone());
    let reads = oxy_custom_apps::reach::StandingReads {
        db: &db,
        tenancy: &membership,
    };
    for (who, standing) in [(office, as_member), (nia, as_worker), (boss, as_member)] {
        let viewer: oxy_authz::Caller =
            oxy_access::Caller::without_credential(who, "viewer@example.com").into();
        let gates = oxy_server::custom_apps_launcher_door::gates::reach_of_viewer(
            reads,
            fx.org,
            &viewer,
            Uuid::new_v4(),
            None,
        )
        .await;
        let world_model = oxy_server::surface_contexts::world_model::reach_of_viewer(
            reads,
            fx.org,
            &viewer,
            Uuid::new_v4(),
            None,
        )
        .await;
        let agent = oxy_api_custom_apps_agent::custom_apps_gates::reach_of_viewer(
            reads,
            fx.org,
            &viewer,
            Uuid::new_v4(),
            None,
        )
        .await;
        assert_eq!(gates, world_model, "the two surfaces disagree for {who}");
        assert_eq!(gates, agent, "the agent piece disagrees for {who}");
        let rule = load_reach(&db, fx.org, who, standing).await.expect("reach");
        assert_eq!(gates, rule, "the surfaces drifted from the rule for {who}");
    }
}

#[tokio::test]
async fn review_round_two_a_taken_name_a_changed_supervisor_and_a_supervisor_outside_the_audience()
{
    let (db, _url) = fresh_db(Schema::Central).await;
    let fx = seed(&db).await;

    // A taken name answers 409-shaped, not 500-shaped.
    let fresno = location(&db, fx.org, "Fresno").await;
    assert!(matches!(
        places::update_location(
            &db,
            fx.org,
            fresno,
            UpdateLocation {
                name: Some("Clovis".into()),
                ..Default::default()
            }
        )
        .await,
        Err(places::LocationError::NameTaken)
    ));

    // Re-posting the same position with a different supervisor updates it,
    // and re-posting it identically moves nothing.
    let boss = member(&db, fx.org, "Boss").await;
    let other_boss = member(&db, fx.org, "Other Boss").await;
    let nia = worker(&db, fx.org, "Nia", "active").await;
    let spec = AssignmentSpec {
        role_id: fx.shift_lead,
        location_id: Some(fx.store),
        supervisor_id: Some(boss),
    };
    let first = assignments::assign(&db, fx.org, nia, &spec)
        .await
        .expect("rostered");
    assert!(first.created && !first.updated);
    let moved = assignments::assign(
        &db,
        fx.org,
        nia,
        &AssignmentSpec {
            supervisor_id: Some(other_boss),
            ..spec.clone()
        },
    )
    .await
    .expect("supervisor changed");
    assert!(!moved.created && moved.updated);
    assert_eq!(moved.row.id, first.row.id);
    assert_eq!(moved.row.supervisor_id, Some(other_boss));
    let same = assignments::assign(
        &db,
        fx.org,
        nia,
        &AssignmentSpec {
            supervisor_id: Some(other_boss),
            ..spec.clone()
        },
    )
    .await
    .expect("identical re-post");
    assert!(!same.created && !same.updated);

    // `ctx.org.assignments()` withholds a supervisor the app may not name.
    // Other Boss is a member (in the audience); a granted worker's row names
    // them. Then a supervisor who is an ungranted WORKER is withheld.
    app_members::ActiveModel {
        id: ActiveValue::Set(Uuid::new_v4()),
        app_id: ActiveValue::Set(fx.app),
        user_id: ActiveValue::Set(nia),
        role: ActiveValue::Set("member".into()),
        ..Default::default()
    }
    .insert(&db)
    .await
    .expect("grant");
    let v = assignments_of(&db, fx.org, fx.app).await;
    let row = &v["assignments"][0];
    assert_eq!(row["user_name"], "Nia");
    assert_eq!(row["supervisor_name"], "Other Boss");
    let lead = worker(&db, fx.org, "Lead Nobody Granted", "active").await;
    assignments::assign(
        &db,
        fx.org,
        nia,
        &AssignmentSpec {
            supervisor_id: Some(lead),
            ..spec.clone()
        },
    )
    .await
    .expect("supervisor changed to an ungranted worker");
    let v = assignments_of(&db, fx.org, fx.app).await;
    let row = &v["assignments"][0];
    assert_eq!(row["user_name"], "Nia");
    assert_eq!(row["supervisor_id"], serde_json::Value::Null);
    assert_eq!(row["supervisor_name"], serde_json::Value::Null);

    // And `people()` is built on the same audience: Nia is named, Lead is not.
    let people = people_of(&db, fx.org, fx.app).await;
    let names: Vec<&str> = people["people"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["name"].as_str().unwrap())
        .collect();
    assert!(names.contains(&"Nia") && names.contains(&"Boss"));
    assert!(!names.contains(&"Lead Nobody Granted"));
}
