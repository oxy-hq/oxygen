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
use oxy_api_operating_graph::locations as places;
use oxy_custom_apps_host::org_directory::{
    org_assignments_at, org_assignments_directory, org_places_at, org_places_directory,
};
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
    oxy_custom_apps_host::org_directory::org_directory((db, &*audience()), org, app)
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

/// `(user name, location name)` of each row of an `assignments()` answer,
/// sorted; an org-wide row's location is `None`.
fn held(v: &serde_json::Value) -> Vec<(String, Option<String>)> {
    let mut rows: Vec<_> = v["assignments"]
        .as_array()
        .expect("assignments")
        .iter()
        .map(|a| {
            (
                a["user_name"].as_str().unwrap_or_default().to_string(),
                a["location_name"].as_str().map(str::to_string),
            )
        })
        .collect();
    rows.sort();
    rows
}

/// The names in a `places()` answer, sorted.
fn place_names(v: &serde_json::Value) -> Vec<String> {
    let mut names: Vec<String> = v["places"]
        .as_array()
        .expect("places")
        .iter()
        .map(|p| p["name"].as_str().unwrap_or_default().to_string())
        .collect();
    names.sort();
    names
}

/// A frontline device's `ctx.org` places (edge-authorization P0): its own place
/// and that place's region, never a sibling store, in the same row shape as
/// the whole registry's.
#[tokio::test]
async fn a_device_reads_its_own_place_and_its_region_only() {
    let (db, _url) = fresh_db(Schema::Central).await;
    let fx = seed(&db).await;
    two_stores_rostered(&db, &fx).await;

    // places(): Clovis and its region; never Fresno.
    let v = org_places_at(&db, fx.org, fx.store).await.expect("places");
    assert_eq!(place_names(&v), ["Central Valley", "Clovis"]);
    assert_eq!(v["total"], 2);
    // The same row shape as the whole registry's.
    let whole = org_places_directory(&db, fx.org).await.expect("places");
    assert_eq!(place_names(&whole), ["Central Valley", "Clovis", "Fresno"]);
    let clovis = |v: &serde_json::Value| {
        v["places"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["name"] == "Clovis")
            .cloned()
    };
    assert_eq!(clovis(&v), clovis(&whole));
    // Another org's location answers nothing.
    let v = org_places_at(&db, fx.org, fx.other_store)
        .await
        .expect("places");
    assert_eq!(v["total"], 0);
}

/// A frontline device's `ctx.org` assignments (edge-authorization P0): the
/// assignments at its store plus the org-wide ones of the people rostered
/// there, never another store's people or an org-wide-only manager; and a
/// supervisor named only when rostered at the store too. A person's read of
/// the same org is unchanged: every audience row.
#[tokio::test]
async fn a_device_reads_its_own_store_and_the_org_wide_rows_of_the_people_there() {
    let (db, _url) = fresh_db(Schema::Central).await;
    let fx = seed(&db).await;
    let fresno = two_stores_rostered(&db, &fx).await;

    // assignments(): Clovis's rows and Maria's org-wide one.
    let v = org_assignments_at((&db, &*audience()), fx.org, fx.app, fx.store)
        .await
        .expect("assignments");
    let clovis = Some("Clovis".to_string());
    assert_eq!(
        held(&v),
        [
            ("Gia".to_string(), clovis.clone()),
            ("Kai".to_string(), clovis.clone()),
            ("Maria".to_string(), None),
            ("Maria".to_string(), clovis.clone()),
            ("Nia".to_string(), clovis.clone()),
        ],
        "a device at Clovis sees no one from Fresno, no org-wide-only manager and no \
         worker without a grant on the app"
    );
    assert_eq!(v["total"], 5);
    let row = |v: &serde_json::Value, name: &str| {
        v["assignments"]
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["user_name"] == name)
            .cloned()
            .expect(name)
    };
    // Fresno's Ana is not named through Nia's row; Clovis's Maria is through Kai's.
    assert_eq!(row(&v, "Nia")["supervisor_id"], serde_json::Value::Null);
    assert_eq!(row(&v, "Nia")["supervisor_name"], serde_json::Value::Null);
    assert_eq!(row(&v, "Kai")["supervisor_name"], "Maria");

    // At Fresno, the mirror image: Ana, Bo and Bo's org-wide row.
    let v = org_assignments_at((&db, &*audience()), fx.org, fx.app, fresno)
        .await
        .expect("assignments");
    let fresno_name = Some("Fresno".to_string());
    assert_eq!(
        held(&v),
        [
            ("Ana".to_string(), fresno_name.clone()),
            ("Bo".to_string(), None),
            ("Bo".to_string(), fresno_name.clone()),
        ]
    );

    // A person's read is unchanged: every audience row (Uma's is not one),
    // Nia's supervisor named.
    let v = assignments_of(&db, fx.org, fx.app).await;
    assert_eq!(v["total"], 9);
    assert_eq!(row(&v, "Nia")["supervisor_name"], "Ana");
}

/// Clovis (`fx.store`) and Fresno under one region, and who works where:
/// Maria at Clovis and org-wide; Ana at Fresno; Bo at Fresno and org-wide;
/// Area org-wide only; Nia (supervised by Ana) and Kai (by Maria) at Clovis;
/// and two workers at Clovis, Gia with a grant on the app and Uma without.
/// Answers Fresno.
async fn two_stores_rostered(db: &DatabaseConnection, fx: &Fx) -> Uuid {
    let fresno = two_stores_under_a_region(db, fx).await;
    let (maria, ana) = people_at_the_stores(db, fx, fresno).await;
    supervised_at_clovis(db, fx, ana, maria).await;
    workers_at_clovis(db, fx).await;
    fresno
}

/// Puts `fx.store` (Clovis) and a new Fresno under one new region; Fresno's id.
async fn two_stores_under_a_region(db: &DatabaseConnection, fx: &Fx) -> Uuid {
    // Clovis (A) and Fresno (B), two stores under one region.
    let region = location(db, fx.org, "Central Valley").await;
    let fresno = location(db, fx.org, "Fresno").await;
    for store in [fx.store, fresno] {
        places::update_location(
            db,
            fx.org,
            store,
            UpdateLocation {
                parent_id: Some(Some(region)),
                ..Default::default()
            },
        )
        .await
        .expect("under the region");
    }
    fresno
}

/// Maria, Ana, Bo and Area, as [`two_stores_rostered`] says; Maria's and Ana's ids.
async fn people_at_the_stores(db: &DatabaseConnection, fx: &Fx, fresno: Uuid) -> (Uuid, Uuid) {
    // Maria: a shift lead at Clovis who is also an org-wide area manager.
    let maria = member(db, fx.org, "Maria").await;
    assignments::assign(db, fx.org, maria, &at(fx.shift_lead, Some(fx.store)))
        .await
        .expect("maria at clovis");
    assignments::assign(db, fx.org, maria, &at(fx.area_manager, None))
        .await
        .expect("maria org-wide");
    // Ana works at Fresno only; Bo at Fresno and org-wide; Area is org-wide
    // only. None of them is rostered at Clovis.
    let ana = member(db, fx.org, "Ana").await;
    assignments::assign(db, fx.org, ana, &at(fx.shift_lead, Some(fresno)))
        .await
        .expect("ana at fresno");
    let bo = member(db, fx.org, "Bo").await;
    assignments::assign(db, fx.org, bo, &at(fx.shift_lead, Some(fresno)))
        .await
        .expect("bo at fresno");
    assignments::assign(db, fx.org, bo, &at(fx.area_manager, None))
        .await
        .expect("bo org-wide");
    let area = member(db, fx.org, "Area").await;
    assignments::assign(db, fx.org, area, &at(fx.area_manager, None))
        .await
        .expect("area org-wide");
    (maria, ana)
}

/// Nia at Clovis supervised by `ana`, Kai at Clovis supervised by `maria`.
async fn supervised_at_clovis(db: &DatabaseConnection, fx: &Fx, ana: Uuid, maria: Uuid) {
    // Nia at Clovis, supervised by Ana (Fresno's); Kai at Clovis, supervised
    // by Maria (rostered at Clovis).
    let nia = member(db, fx.org, "Nia").await;
    assignments::assign(
        db,
        fx.org,
        nia,
        &AssignmentSpec {
            supervisor_id: Some(ana),
            ..at(fx.shift_lead, Some(fx.store))
        },
    )
    .await
    .expect("nia at clovis");
    let kai = member(db, fx.org, "Kai").await;
    assignments::assign(
        db,
        fx.org,
        kai,
        &AssignmentSpec {
            supervisor_id: Some(maria),
            ..at(fx.shift_lead, Some(fx.store))
        },
    )
    .await
    .expect("kai at clovis");
}

/// Gia (granted the app) and Uma (not) at Clovis.
async fn workers_at_clovis(db: &DatabaseConnection, fx: &Fx) {
    // Two frontline workers at Clovis: Gia holds a grant on the app, Uma does
    // not. The device's read keeps the app-audience filter a person's has.
    let gia = worker(db, fx.org, "Gia", "active").await;
    let uma = worker(db, fx.org, "Uma", "active").await;
    app_members::ActiveModel {
        id: ActiveValue::Set(Uuid::new_v4()),
        app_id: ActiveValue::Set(fx.app),
        user_id: ActiveValue::Set(gia),
        role: ActiveValue::Set("member".into()),
        ..Default::default()
    }
    .insert(db)
    .await
    .expect("grant gia");
    for who in [gia, uma] {
        assignments::assign(db, fx.org, who, &at(fx.shift_lead, Some(fx.store)))
            .await
            .expect("worker at clovis");
    }
}
