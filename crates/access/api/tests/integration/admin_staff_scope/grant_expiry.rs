//! A platform grant's end date: an ended grant is no standing, the write refuses a
//! time that is not in the future, and the grant list says who has not been using
//! theirs.

use axum::Json;
use axum::http::StatusCode;
use chrono::{Duration, Utc};
use entity::{app_admins, audit_events};
use oxy_access::globals;
use oxy_access::staff::grant_expiry::set_expiry;
use oxy_access::staff::stored_grant::stored_grant_of;
use oxy_api_admin::app_admins::{CreateAppAdminBody, create_app_admin, list_app_admins};
use oxy_authz::{Cap, PlatformRole};
use oxy_surface_core::audit::RequestActor;
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};
use serde_json::{Value, json};

use super::fixture::{World, as_actor, grant_as, reply, seed_user, world};

async fn grant_id(w: &World, email: &str) -> uuid::Uuid {
    app_admins::Entity::find()
        .filter(app_admins::Column::Email.eq(email))
        .one(&w.db)
        .await
        .expect("read grant")
        .expect("the grant exists")
        .id
}

fn body(value: Value) -> Json<CreateAppAdminBody> {
    Json(serde_json::from_value(value).expect("a create body"))
}

async fn create(w: &World, value: Value) -> crate::admin_staff_scope::fixture::Reply {
    let actor = RequestActor::session(w.owner.clone());
    reply(create_app_admin(actor, body(value)).await).await
}

async fn listed(w: &World, email: &str) -> Value {
    let rows = reply(list_app_admins(as_actor(&w.owner)).await).await;
    assert_eq!(rows.status, StatusCode::OK);
    rows.body
        .as_array()
        .expect("a row array")
        .iter()
        .find(|row| row["email"] == email)
        .unwrap_or_else(|| panic!("{email} is not listed"))
        .clone()
}

#[tokio::test]
async fn an_ended_grant_is_no_standing_through_the_real_read_path() {
    let w = world().await;
    let ended = "ended@staff-scope.test";
    let live = "live@staff-scope.test";
    let never = "never@staff-scope.test";
    for email in [ended, live, never] {
        grant_as(&w.db, email, "global_admin", None).await;
    }
    set_expiry(
        &w.db,
        grant_id(&w, ended).await,
        Some(Utc::now() - Duration::minutes(1)),
    )
    .await
    .expect("end the grant");
    set_expiry(
        &w.db,
        grant_id(&w, live).await,
        Some(Utc::now() + Duration::hours(1)),
    )
    .await
    .expect("date the grant");
    globals::invalidate_admin_cache();

    assert!(
        globals::grant_of_email(&w.db, ended)
            .await
            .unwrap()
            .is_none(),
        "an ended grant must read as no standing"
    );
    assert!(
        globals::grant_of_email(&w.db, live)
            .await
            .unwrap()
            .is_some()
    );
    assert!(
        globals::grant_of_email(&w.db, never)
            .await
            .unwrap()
            .is_some()
    );

    // The other readers of the table agree.
    let staff = globals::staff_holding(&w.db, Cap::ManageApps)
        .await
        .unwrap();
    let addresses: Vec<_> = staff.iter().map(|s| s.email.as_str()).collect();
    assert!(!addresses.contains(&ended) && addresses.contains(&live));
    assert!(stored_grant_of(&w.db, ended).await.unwrap().is_none());
    assert!(stored_grant_of(&w.db, live).await.unwrap().is_some());
}

#[tokio::test]
async fn the_write_refuses_a_time_that_is_not_in_the_future() {
    let w = world().await;
    let past = (Utc::now() - Duration::minutes(5)).to_rfc3339();
    let refused = create(
        &w,
        json!({"email": "late@staff-scope.test", "role": "app_operator", "expires_at": past}),
    )
    .await;
    assert_eq!(refused.status, StatusCode::BAD_REQUEST);
    assert_eq!(refused.body["code"], "expires_at_not_in_future");
    let stored = app_admins::Entity::find()
        .filter(app_admins::Column::Email.eq("late@staff-scope.test"))
        .one(&w.db)
        .await
        .unwrap();
    assert!(stored.is_none(), "a refused write must leave no grant");
}

#[tokio::test]
async fn an_end_date_is_written_kept_cleared_and_audited() {
    let w = world().await;
    let email = "dated@staff-scope.test";
    let at = (Utc::now() + Duration::days(7)).to_rfc3339();

    let made = create(
        &w,
        json!({"email": email, "role": "app_operator", "expires_at": at}),
    )
    .await;
    assert_eq!(made.status, StatusCode::OK);
    assert!(made.body["expires_at"].is_string());
    assert_eq!(made.body["expired"], false);

    // A re-grant that says nothing about the date keeps it.
    let kept = create(&w, json!({"email": email, "role": "app_operator"})).await;
    assert_eq!(kept.body["expires_at"], made.body["expires_at"]);
    assert_eq!(
        listed(&w, email).await["expires_at"],
        made.body["expires_at"]
    );

    // `null` clears it.
    let cleared = create(
        &w,
        json!({"email": email, "role": "app_operator", "expires_at": null}),
    )
    .await;
    assert!(cleared.body["expires_at"].is_null());
    assert!(listed(&w, email).await["expires_at"].is_null());

    // The audit rows carry the date on both sides of the change.
    let rows = audit_events::Entity::find()
        .filter(audit_events::Column::Action.eq("platform.grant.updated"))
        .all(&w.db)
        .await
        .unwrap();
    let clearing = rows
        .iter()
        .find(|r| r.after.as_ref().is_some_and(|a| a["expires_at"].is_null()))
        .expect("the clearing write is audited");
    assert!(clearing.before.as_ref().unwrap()["expires_at"].is_string());
    let created = audit_events::Entity::find()
        .filter(audit_events::Column::Action.eq("platform.grant.created"))
        .one(&w.db)
        .await
        .unwrap()
        .expect("the first write is audited");
    assert!(created.after.unwrap()["expires_at"].is_string());
}

/// A grant that ends cannot write one that outlasts it: without this an end date is
/// not a control, because its holder issues a permanent grant to a second address
/// before their own lapses.
#[tokio::test]
async fn a_grant_that_ends_cannot_write_one_that_outlasts_it() {
    let w = world().await;
    let actor_email = "unbounded@staff-scope.test";
    let mine = Utc::now() + Duration::hours(1);
    set_expiry(&w.db, grant_id(&w, actor_email).await, Some(mine))
        .await
        .expect("date the actor's grant");
    globals::invalidate_admin_cache();
    let as_dated = |value: Value| {
        let actor = RequestActor::session(w.unbounded.clone());
        async move { reply(create_app_admin(actor, body(value)).await).await }
    };
    let stored = |email: &'static str| {
        let db = w.db.clone();
        async move {
            app_admins::Entity::find()
                .filter(app_admins::Column::Email.eq(email))
                .one(&db)
                .await
                .unwrap()
        }
    };

    // No end at all, and an end after the actor's own: both refused, nothing written.
    let second = "second-account@staff-scope.test";
    let forever = as_dated(json!({"email": second, "role": "app_operator"})).await;
    assert_eq!(forever.status, StatusCode::FORBIDDEN, "{}", forever.body);
    assert_eq!(forever.body["denial"], "expiry_not_contained");
    let later = (mine + Duration::hours(1)).to_rfc3339();
    let outlasting =
        as_dated(json!({"email": second, "role": "app_operator", "expires_at": later})).await;
    assert_eq!(outlasting.status, StatusCode::FORBIDDEN);
    assert_eq!(outlasting.body["denial"], "expiry_not_contained");
    assert!(
        stored(second).await.is_none(),
        "a refused write left a grant"
    );

    // An end inside the actor's own is theirs to write.
    let sooner = (mine - Duration::minutes(30)).to_rfc3339();
    let made =
        as_dated(json!({"email": second, "role": "app_operator", "expires_at": sooner})).await;
    assert_eq!(made.status, StatusCode::OK, "{}", made.body);

    // Clearing that end would make it permanent: refused, and the date stays.
    let cleared =
        as_dated(json!({"email": second, "role": "app_operator", "expires_at": null})).await;
    assert_eq!(cleared.status, StatusCode::FORBIDDEN);
    let kept = grant_id(&w, second).await;
    assert!(
        oxy_access::staff::grant_expiry::expiry_of(&w.db, kept)
            .await
            .unwrap()
            .is_some(),
        "a refused clear removed the end date"
    );

    // A grant that already never ends is judged by what the write leaves: an edit that
    // says nothing about the date keeps "never", which outlasts the actor.
    let permanent = "permanent@staff-scope.test";
    grant_as(&w.db, permanent, "app_operator", Some(&[w.org_a])).await;
    let widen = as_dated(json!({"email": permanent, "role": "app_operator"})).await;
    assert_eq!(widen.status, StatusCode::FORBIDDEN);
    assert_eq!(widen.body["denial"], "expiry_not_contained");
    assert!(
        !stored(permanent).await.unwrap().scope_all,
        "a refused edit widened the grant"
    );

    // The Global Owner holds no row and so no end: unaffected.
    let by_owner = create(&w, json!({"email": permanent, "role": "app_operator"})).await;
    assert_eq!(by_owner.status, StatusCode::OK, "{}", by_owner.body);
}

#[tokio::test]
async fn the_list_marks_an_ended_grant_and_says_who_has_been_active() {
    let w = world().await;
    let email = "ended-listed@staff-scope.test";
    seed_user(&w.db, email).await;
    grant_as(&w.db, email, "app_operator", None).await;
    set_expiry(
        &w.db,
        grant_id(&w, email).await,
        Some(Utc::now() - Duration::minutes(1)),
    )
    .await
    .unwrap();
    // The unbounded admin does something on the console: one audited write.
    let actor = RequestActor::session(w.unbounded.clone());
    let did = reply(
        create_app_admin(
            actor,
            body(json!({"email": "someone@staff-scope.test", "role": "app_operator"})),
        )
        .await,
    )
    .await;
    assert_eq!(did.status, StatusCode::OK, "{}", did.body);

    let row = listed(&w, email).await;
    assert_eq!(row["expired"], true);
    assert!(row["expires_at"].is_string());
    assert!(row["last_login_at"].is_string(), "they have a user row");
    assert!(row["last_action_at"].is_null(), "and have done nothing");

    let busy = listed(&w, "unbounded@staff-scope.test").await;
    assert!(
        busy["last_action_at"].is_string(),
        "the grantee who wrote a grant"
    );
    let unseen = listed(&w, "someone@staff-scope.test").await;
    assert!(unseen["last_login_at"].is_null(), "never signed in");
    assert!(PlatformRole::from_str(row["role"].as_str().unwrap()).is_some());
}
