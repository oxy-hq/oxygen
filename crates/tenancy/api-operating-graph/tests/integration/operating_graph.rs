//! The operating graph against a real database: who may hold a position
//! where, the hierarchy, what each integration calls a place, and the two
//! `ctx.org` reads a function gets.
//!
//! `org_role_members` shipped with readers and no writer; every rule a writer
//! has to enforce lives in `assignments::assign`, and each case here removes
//! one ingredient and asserts the answer flips.
//!
//! The fixture is `operating_graph_fixture`. The cases that also read
//! `oxy-api-custom-apps` (the `ctx.org` directory, the reach compositions) are
//! `oxy-server`'s `operating_graph_surfaces` since depth D5: a surface's tests
//! may not depend on another surface.

use uuid::Uuid;

use crate::common::{Schema, fresh_db};
use oxy_api_operating_graph::locations as places;
use oxy_api_operating_graph::positions;
use oxy_surface_core::operating_graph::assignments::{self, AssignError};
use oxy_surface_core::operating_graph::dto::{AssignmentSpec, AssignmentsQuery, UpdateLocation};

use crate::operating_graph_fixture::*;

#[tokio::test]
async fn a_member_or_an_active_worker_can_hold_a_position_and_nobody_else() {
    let (db, _url) = fresh_db(Schema::Central).await;
    let fx = seed(&db).await;

    let maria = member(&db, fx.org, "Maria").await;
    let first = assignments::assign(&db, fx.org, maria, &at(fx.shift_lead, Some(fx.store)))
        .await
        .expect("a member is rostered");
    assert!(first.created);

    // Idempotent: the same position at the same place is the same row.
    let again = assignments::assign(&db, fx.org, maria, &at(fx.shift_lead, Some(fx.store)))
        .await
        .expect("re-rostering is not an error");
    assert!(
        !again.created,
        "a second identical write must not duplicate"
    );
    assert_eq!(again.row.id, first.row.id);

    let nia = worker(&db, fx.org, "Nia", "active").await;
    assert!(
        assignments::assign(&db, fx.org, nia, &at(fx.shift_lead, Some(fx.store)))
            .await
            .expect("an active worker is rostered")
            .created
    );

    let suspended = worker(&db, fx.org, "Sam", "suspended").await;
    assert!(matches!(
        assignments::assign(&db, fx.org, suspended, &at(fx.shift_lead, Some(fx.store))).await,
        Err(AssignError::NoStanding)
    ));

    let stranger = user(&db, "Stranger", Some("s@example.com".into())).await;
    assert!(matches!(
        assignments::assign(&db, fx.org, stranger, &at(fx.shift_lead, Some(fx.store))).await,
        Err(AssignError::NoStanding)
    ));

    // The other org's member has no standing here either.
    let foreign = member(&db, fx.other_org, "Foreign").await;
    assert!(matches!(
        assignments::assign(&db, fx.org, foreign, &at(fx.shift_lead, Some(fx.store))).await,
        Err(AssignError::NoStanding)
    ));
}

#[tokio::test]
async fn the_scope_rule_and_the_org_boundary_are_checked_before_the_person() {
    let (db, _url) = fresh_db(Schema::Central).await;
    let fx = seed(&db).await;

    // A location-scope position needs a place; an org-wide one refuses one.
    assert!(matches!(
        assignments::validate_targets(&db, fx.org, &at(fx.shift_lead, None)).await,
        Err(AssignError::LocationRequired)
    ));
    assert!(matches!(
        assignments::validate_targets(&db, fx.org, &at(fx.area_manager, Some(fx.store))).await,
        Err(AssignError::LocationForbidden)
    ));
    // Another org's place, another org's position: not found, not confirmed.
    assert!(matches!(
        assignments::validate_targets(&db, fx.org, &at(fx.shift_lead, Some(fx.other_store))).await,
        Err(AssignError::NoSuchLocation)
    ));
    let foreign_role = role(&db, fx.other_org, "Shift Lead", "location").await;
    assert!(matches!(
        assignments::validate_targets(&db, fx.org, &at(foreign_role, Some(fx.store))).await,
        Err(AssignError::NoSuchRole)
    ));
    // A supervisor must have standing too.
    let ghost = Uuid::new_v4();
    let spec = AssignmentSpec {
        role_id: fx.shift_lead,
        location_id: Some(fx.store),
        supervisor_id: Some(ghost),
    };
    assert!(matches!(
        assignments::validate_targets(&db, fx.org, &spec).await,
        Err(AssignError::NoSuchSupervisor)
    ));
    // And the happy shapes pass.
    assignments::validate_targets(&db, fx.org, &at(fx.shift_lead, Some(fx.store)))
        .await
        .expect("a position at its place");
    assignments::validate_targets(&db, fx.org, &at(fx.area_manager, None))
        .await
        .expect("an org-wide position with no place");
}

#[tokio::test]
async fn the_roster_reads_back_with_names_and_a_removed_row_is_gone() {
    let (db, _url) = fresh_db(Schema::Central).await;
    let fx = seed(&db).await;
    let boss = member(&db, fx.org, "Boss").await;
    let nia = worker(&db, fx.org, "Nia", "active").await;
    let spec = AssignmentSpec {
        role_id: fx.shift_lead,
        location_id: Some(fx.store),
        supervisor_id: Some(boss),
    };
    let held = assignments::assign(&db, fx.org, nia, &spec)
        .await
        .expect("rostered");
    assignments::assign(&db, fx.org, boss, &at(fx.area_manager, None))
        .await
        .expect("org-wide");

    let rows =
        oxy_surface_core::operating_graph::readers::rows(&db, fx.org, &AssignmentsQuery::default())
            .await
            .expect("rows");
    assert_eq!(rows.len(), 2);
    let nia_row = rows.iter().find(|r| r.user_id == nia).expect("nia's row");
    assert_eq!(nia_row.user_name, "Nia");
    assert_eq!(nia_row.user_kind, "frontline");
    assert_eq!(nia_row.role_name, "Shift Lead");
    assert_eq!(nia_row.location_name.as_deref(), Some("Clovis"));
    assert_eq!(nia_row.supervisor_name.as_deref(), Some("Boss"));
    let boss_row = rows.iter().find(|r| r.user_id == boss).expect("boss's row");
    assert_eq!(boss_row.user_kind, "member");
    assert!(boss_row.location_id.is_none());

    // Narrowed to the store: only the store's row.
    let at_store = oxy_surface_core::operating_graph::readers::rows(
        &db,
        fx.org,
        &AssignmentsQuery {
            user_id: None,
            location_id: Some(fx.store),
        },
    )
    .await
    .expect("rows");
    assert_eq!(at_store.len(), 1);

    // Removing from the other org finds nothing; from this org, it is gone.
    assert!(
        assignments::remove(&db, fx.other_org, held.row.id)
            .await
            .expect("query")
            .is_none()
    );
    assert!(
        assignments::remove(&db, fx.org, held.row.id)
            .await
            .expect("query")
            .is_some()
    );
    let by_user = oxy_surface_core::operating_graph::readers::by_user(&db, fx.org)
        .await
        .expect("grouped");
    assert!(!by_user.contains_key(&nia));
    assert_eq!(by_user.get(&boss).map(Vec::len), Some(1));
}

#[tokio::test]
async fn the_hierarchy_refuses_a_loop_and_a_foreign_parent() {
    let (db, _url) = fresh_db(Schema::Central).await;
    let fx = seed(&db).await;
    let region = location(&db, fx.org, "West").await;
    let district = location(&db, fx.org, "Central Valley").await;

    let patch = |parent: Option<Uuid>| UpdateLocation {
        parent_id: Some(parent),
        ..Default::default()
    };
    places::update_location(&db, fx.org, district, patch(Some(region)))
        .await
        .expect("district under region");
    places::update_location(&db, fx.org, fx.store, patch(Some(district)))
        .await
        .expect("store under district");

    // Closing the loop from the top is refused; so is being one's own parent.
    assert!(matches!(
        places::update_location(&db, fx.org, region, patch(Some(fx.store))).await,
        Err(places::LocationError::Cycle)
    ));
    assert!(matches!(
        places::update_location(&db, fx.org, region, patch(Some(region))).await,
        Err(places::LocationError::Cycle)
    ));
    // Another org's place is not a parent here.
    assert!(matches!(
        places::update_location(&db, fx.org, region, patch(Some(fx.other_store))).await,
        Err(places::LocationError::NoSuchParent)
    ));
    // Detaching works, and the kind is a lowercase word.
    let detached = places::update_location(
        &db,
        fx.org,
        fx.store,
        UpdateLocation {
            parent_id: Some(None),
            kind: Some(Some("  Store ".into())),
            ..Default::default()
        },
    )
    .await
    .expect("detach");
    assert!(detached.parent_id.is_none());
    assert_eq!(detached.kind.as_deref(), Some("store"));
    // A bad zone and an unknown status are refused before the database sees them.
    assert!(matches!(
        places::update_location(
            &db,
            fx.org,
            fx.store,
            UpdateLocation {
                timezone: Some("Mars/Olympus".into()),
                ..Default::default()
            }
        )
        .await,
        Err(places::LocationError::BadTimezone)
    ));
    assert!(matches!(
        places::update_location(
            &db,
            fx.org,
            fx.store,
            UpdateLocation {
                status: Some("closed".into()),
                ..Default::default()
            }
        )
        .await,
        Err(places::LocationError::BadStatus)
    ));
}

#[tokio::test]
async fn the_tenants_own_id_is_patchable_and_one_per_org() {
    let (db, _url) = fresh_db(Schema::Central).await;
    let fx = seed(&db).await;
    let second = location(&db, fx.org, "Fresno").await;
    let patch = |value: Option<&str>| UpdateLocation {
        external_id: Some(value.map(str::to_string)),
        ..Default::default()
    };

    // Stored trimmed, and read back on the row every client sees.
    let row = places::update_location(&db, fx.org, fx.store, patch(Some("  santa-clara ")))
        .await
        .expect("set");
    assert_eq!(row.external_id.as_deref(), Some("santa-clara"));
    let rows = oxy_surface_core::operating_graph::readers::location_rows(&db, fx.org)
        .await
        .expect("rows");
    let store = rows.iter().find(|r| r.id == fx.store).expect("store row");
    assert_eq!(store.external_id.as_deref(), Some("santa-clara"));

    // Another place of the org may not take it; the same place may re-send it;
    // another org's registry is that org's business.
    assert!(matches!(
        places::update_location(&db, fx.org, second, patch(Some("santa-clara"))).await,
        Err(places::LocationError::ExternalIdTaken)
    ));
    places::update_location(&db, fx.org, fx.store, patch(Some("santa-clara")))
        .await
        .expect("its own id is not a collision");
    places::update_location(
        &db,
        fx.other_org,
        fx.other_store,
        patch(Some("santa-clara")),
    )
    .await
    .expect("another org may reuse the id");

    // Blank clears it, as null does; an absent field leaves it alone.
    let cleared = places::update_location(&db, fx.org, fx.store, patch(Some("   ")))
        .await
        .expect("blank clears");
    assert!(cleared.external_id.is_none());
    places::update_location(&db, fx.org, fx.store, patch(Some("santa-clara")))
        .await
        .expect("set again");
    let renamed = places::update_location(
        &db,
        fx.org,
        fx.store,
        UpdateLocation {
            name: Some("Clovis North".into()),
            ..Default::default()
        },
    )
    .await
    .expect("rename");
    assert_eq!(renamed.external_id.as_deref(), Some("santa-clara"));
    let nulled = places::update_location(&db, fx.org, fx.store, patch(None))
        .await
        .expect("null clears");
    assert!(nulled.external_id.is_none());
    // Freed, the id may move to the other place.
    places::update_location(&db, fx.org, second, patch(Some("santa-clara")))
        .await
        .expect("freed id moves");
}

#[tokio::test]
async fn an_external_id_names_one_place_per_system_per_org() {
    let (db, _url) = fresh_db(Schema::Central).await;
    let fx = seed(&db).await;
    let second = location(&db, fx.org, "Fresno").await;

    places::set_external_id(&db, fx.org, fx.store, "toast", " guid-1 ", None)
        .await
        .expect("mapped");
    // Re-mapping is an upsert, not a conflict.
    let remapped = places::set_external_id(&db, fx.org, fx.store, "toast", "guid-2", None)
        .await
        .expect("re-mapped");
    assert_eq!(remapped.external_id, "guid-2");
    // The same id on another place of the org is refused.
    assert!(matches!(
        places::set_external_id(&db, fx.org, second, "toast", "guid-2", None).await,
        Err(places::LocationError::ExternalIdTaken)
    ));
    // But the same id in another org's registry is that org's business.
    places::set_external_id(&db, fx.other_org, fx.other_store, "toast", "guid-2", None)
        .await
        .expect("another org may reuse the id");
    // Shape rules.
    assert!(matches!(
        places::set_external_id(&db, fx.org, second, "Toast", "x", None).await,
        Err(places::LocationError::BadSystem)
    ));
    assert!(matches!(
        places::set_external_id(&db, fx.org, second, "toast", "   ", None).await,
        Err(places::LocationError::BadExternalId)
    ));
    assert!(matches!(
        places::set_external_id(&db, fx.org, fx.other_store, "toast", "x", None).await,
        Err(places::LocationError::NotFound)
    ));

    // The registry read carries the map, and a removed id is gone.
    let rows = oxy_surface_core::operating_graph::readers::location_rows(&db, fx.org)
        .await
        .expect("rows");
    let clovis = rows.iter().find(|r| r.id == fx.store).expect("clovis");
    assert_eq!(
        clovis.external_ids.get("toast").map(String::as_str),
        Some("guid-2")
    );
    assert!(
        places::remove_external_id(&db, fx.org, fx.store, "toast")
            .await
            .expect("removed")
    );
    assert!(
        !places::remove_external_id(&db, fx.org, fx.store, "toast")
            .await
            .expect("nothing to remove")
    );
}

#[tokio::test]
async fn a_held_position_cannot_be_deleted_and_a_rename_keeps_names_unique() {
    let (db, _url) = fresh_db(Schema::Central).await;
    let fx = seed(&db).await;
    let maria = member(&db, fx.org, "Maria").await;
    assignments::assign(&db, fx.org, maria, &at(fx.shift_lead, Some(fx.store)))
        .await
        .expect("rostered");

    assert!(matches!(
        positions::delete_role(&db, fx.org, fx.shift_lead).await,
        Err(positions::RoleError::Held(1))
    ));
    positions::delete_role(&db, fx.org, fx.area_manager)
        .await
        .expect("an unheld position goes");
    assert!(matches!(
        positions::rename_role(&db, fx.org, fx.shift_lead, "   ").await,
        Err(positions::RoleError::BadName)
    ));
    let cook = role(&db, fx.org, "Cook", "location").await;
    assert!(matches!(
        positions::rename_role(&db, fx.org, cook, "Shift Lead").await,
        Err(positions::RoleError::NameTaken)
    ));
    assert!(matches!(
        positions::rename_role(&db, fx.other_org, cook, "Chef").await,
        Err(positions::RoleError::NotFound)
    ));
    assert_eq!(
        positions::rename_role(&db, fx.org, cook, "Line Cook")
            .await
            .expect("renamed")
            .name,
        "Line Cook"
    );
}

#[tokio::test]
async fn reach_follows_the_assignments_and_the_standing() {
    use oxy_surface_core::operating_graph::reach::{Caller, Reach, load_reach};
    let (db, _url) = fresh_db(Schema::Central).await;
    let fx = seed(&db).await;
    let office = member(&db, fx.org, "Office").await;
    let nia = worker(&db, fx.org, "Nia", "active").await;
    let boss = member(&db, fx.org, "Boss").await;
    let as_member = Caller {
        system: false,
        app_admin: false,
        member: true,
    };
    let as_worker = Caller {
        member: false,
        ..as_member
    };

    // Unassigned: the office reaches everywhere, the crew nowhere.
    assert_eq!(
        load_reach(&db, fx.org, office, as_member)
            .await
            .expect("reach"),
        Reach::everywhere("org-member", vec![])
    );
    assert_eq!(
        load_reach(&db, fx.org, nia, as_worker)
            .await
            .expect("reach"),
        Reach::nowhere()
    );

    // Assigned at Clovis: exactly Clovis, for either standing.
    assignments::assign(&db, fx.org, nia, &at(fx.shift_lead, Some(fx.store)))
        .await
        .expect("rostered");
    assignments::assign(&db, fx.org, office, &at(fx.shift_lead, Some(fx.store)))
        .await
        .expect("rostered");
    for (who, caller) in [(nia, as_worker), (office, as_member)] {
        let r = load_reach(&db, fx.org, who, caller).await.expect("reach");
        assert!(!r.everywhere);
        assert_eq!(r.locations, vec![fx.store]);
    }

    // An org-wide position reaches everywhere and still names the store.
    assignments::assign(&db, fx.org, boss, &at(fx.area_manager, None))
        .await
        .expect("org-wide");
    assignments::assign(&db, fx.org, boss, &at(fx.shift_lead, Some(fx.store)))
        .await
        .expect("also at the store");
    let r = load_reach(&db, fx.org, boss, as_member)
        .await
        .expect("reach");
    assert_eq!(r.via, Some("org-wide-position"));
    assert_eq!(r.locations, vec![fx.store]);

    // Another org's assignments are not this org's reach.
    assert_eq!(
        load_reach(&db, fx.other_org, nia, as_worker)
            .await
            .expect("reach"),
        Reach::nowhere()
    );
    // The system reads nothing and reaches everywhere.
    let system = Caller {
        system: true,
        ..as_worker
    };
    assert_eq!(
        load_reach(&db, fx.org, nia, system).await.expect("reach"),
        Reach::everywhere("system", vec![])
    );
}

/// `ctx.user.positions` comes from the read reach is decided from: the
/// positions a person holds, named as the org names them, name-sorted, this
/// org's only. A rename is read on the next call (it is the org's data), and
/// someone assigned nowhere holds none.
#[tokio::test]
async fn positions_held_names_what_the_caller_holds_in_this_org_only() {
    use oxy_surface_core::operating_graph::reach::{held_by, positions_held};
    let (db, _url) = fresh_db(Schema::Central).await;
    let fx = seed(&db).await;
    let boss = member(&db, fx.org, "Boss").await;
    let nobody = member(&db, fx.org, "Nobody").await;
    assert!(
        positions_held(&db, fx.org, nobody)
            .await
            .expect("read")
            .is_empty()
    );

    assignments::assign(&db, fx.org, boss, &at(fx.shift_lead, Some(fx.store)))
        .await
        .expect("rostered");
    assignments::assign(&db, fx.org, boss, &at(fx.area_manager, None))
        .await
        .expect("org-wide");
    let held = positions_held(&db, fx.org, boss).await.expect("read");
    let names: Vec<_> = held.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["Area Manager", "Shift Lead"], "name-sorted");
    let area = &held[0];
    assert_eq!(
        (area.scope.as_str(), area.location_id),
        ("franchisor", None)
    );
    assert_eq!(area.id, fx.area_manager);
    let lead = &held[1];
    assert_eq!(lead.scope, "location");
    assert_eq!(lead.location_id, Some(fx.store));
    // Someone else's assignments are not theirs.
    assert!(
        positions_held(&db, fx.org, nobody)
            .await
            .expect("read")
            .is_empty()
    );
    // The same read decides reach: `held_by` is these positions, as the rule
    // wants them.
    assert_eq!(
        held_by(&db, fx.org, boss).await.expect("read"),
        held.iter().map(|p| p.held()).collect::<Vec<_>>()
    );

    // Another org's roster is not this org's positions.
    assert!(
        positions_held(&db, fx.other_org, boss)
            .await
            .expect("read")
            .is_empty()
    );
    // A rename is the org's data and is read as it stands.
    positions::rename_role(&db, fx.org, fx.shift_lead, "Duty Lead")
        .await
        .expect("renamed");
    let renamed = positions_held(&db, fx.org, boss).await.expect("read");
    assert_eq!(renamed[1].name, "Duty Lead");
}

#[tokio::test]
async fn a_bound_view_resolves_keys_to_places_and_scopes_a_query_to_reach() {
    use oxy_surface_core::operating_graph::binding::{
        NO_REACH_SENTINEL, ScopeError, apply_reach_scope, external_ids_for_locations,
        locations_by_external_ids,
    };
    use oxy_surface_core::operating_graph::reach::Reach;
    let (db, _url) = fresh_db(Schema::Central).await;
    let fx = seed(&db).await;
    let fresno = location(&db, fx.org, "Fresno").await;
    places::set_external_id(&db, fx.org, fx.store, "toast", "guid-clovis", None)
        .await
        .expect("mapped");
    places::set_external_id(&db, fx.org, fresno, "toast", "guid-fresno", None)
        .await
        .expect("mapped");

    // key → place, unknown keys absent, another org's registry invisible.
    let found = locations_by_external_ids(
        &db,
        fx.org,
        "toast",
        &["guid-clovis".into(), "guid-nobody".into()],
    )
    .await
    .expect("lookup");
    assert_eq!(found.len(), 1);
    assert_eq!(found["guid-clovis"].name, "Clovis");
    assert_eq!(found["guid-clovis"].kind.as_deref(), Some("store"));
    assert!(
        locations_by_external_ids(&db, fx.other_org, "toast", &["guid-clovis".into()])
            .await
            .expect("lookup")
            .is_empty()
    );

    // places → keys, sorted; a place with no key in the system contributes nothing.
    let unmapped = location(&db, fx.org, "Reedley").await;
    assert_eq!(
        external_ids_for_locations(&db, fx.org, "toast", &[fresno, fx.store, unmapped])
            .await
            .expect("keys"),
        vec!["guid-clovis".to_string(), "guid-fresno".to_string()]
    );

    // A layer with one bound view and one plain view.
    let sales = oxy_airlayer_compat::parse_view_yaml(
        "name: sales\ntable: sales\nentities:\n  - name: store\n    type: primary\n    key: restaurant_id\n    binding: { registry: locations, system: toast }\nmeasures:\n  - name: total\n    type: sum\n    sql: amount\n",
    )
    .expect("bound view");
    let weather = oxy_airlayer_compat::parse_view_yaml(
        "name: weather\ntable: weather\nmeasures:\n  - name: temp\n    type: average\n    sql: temp\n",
    )
    .expect("plain view");
    let layer = oxy_airlayer_compat::SemanticLayer {
        views: vec![sales, weather],
        topics: None,
        motifs: None,
        saved_queries: None,
        metadata: None,
    };
    let query = |members: &[&str]| -> oxy_airlayer_compat::query::config::SemanticQueryConfig {
        serde_json::from_value(serde_json::json!({ "topic": "sales", "measures": members }))
            .unwrap()
    };

    // Scoped to Clovis: one `in` filter on the bound key with Clovis's GUID.
    let scoped = Reach {
        everywhere: false,
        via: None,
        locations: vec![fx.store],
    };
    let mut q = query(&["sales.total"]);
    apply_reach_scope(&db, fx.org, &layer, &scoped, &mut q)
        .await
        .expect("scoped");
    assert_eq!(q.filters.len(), 1);
    assert_eq!(q.filters[0].field, "sales.restaurant_id");
    let json = serde_json::to_value(&q.filters[0]).unwrap();
    assert_eq!(json["op"], "in");
    assert_eq!(json["values"], serde_json::json!(["guid-clovis"]));

    // Scoped to an unmapped place: a list that names nothing.
    let nowhere_mapped = Reach {
        everywhere: false,
        via: None,
        locations: vec![unmapped],
    };
    let mut q = query(&["sales.total"]);
    apply_reach_scope(&db, fx.org, &layer, &nowhere_mapped, &mut q)
        .await
        .expect("scoped");
    let json = serde_json::to_value(&q.filters[0]).unwrap();
    assert_eq!(json["values"], serde_json::json!([NO_REACH_SENTINEL]));

    // Everywhere: untouched. Naming no bound view: refused, for everyone.
    let everywhere = Reach::everywhere("org-member", vec![]);
    let mut q = query(&["sales.total"]);
    apply_reach_scope(&db, fx.org, &layer, &everywhere, &mut q)
        .await
        .expect("everywhere");
    assert!(q.filters.is_empty());
    for reach in [&everywhere, &scoped] {
        let mut q = query(&["weather.temp"]);
        assert!(matches!(
            apply_reach_scope(&db, fx.org, &layer, reach, &mut q).await,
            Err(ScopeError::NoBoundView)
        ));
    }
}
