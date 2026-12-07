//! A decision lever has one owner per environment: every pointer move onto a
//! build whose `oxy-app.json` claims a lever another app's build already owns
//! there is refused `decision_lever_owned`, and an app's own build never
//! counts against it.
//!
//! The check sits in the moves themselves (`move_staging`, and production's
//! one move under the row lock), so Make Live, promote latest and rollback
//! reach it as well as publish.

use crate::app_environments::{seed_app, seed_build, seed_user, set_pointer};
use crate::common::test_db;
use entity::apps;
use oxy_api_custom_apps_publish::custom_apps_promote::staging::{StagingMove, move_staging};
use oxy_api_custom_apps_publish::custom_apps_promote::{
    ProductionMove, PromoteError, move_production,
};
use oxy_custom_apps::decision_uses;
use oxy_custom_apps::environments::{self as envs, EnvAction};
use oxy_surface_core::custom_app_environment::AppEnvironment;
use sea_orm::{
    ActiveModelTrait, ActiveValue, ConnectionTrait, DatabaseBackend, DatabaseConnection,
    EntityTrait, Statement,
};
use serde_json::json;
use uuid::Uuid;

const DECISION: &str = "ads_replenishment";
const LEVER: &str = "cover_days";

/// A second app in `first`'s workspace and org.
async fn sibling(conn: &DatabaseConnection, first: Uuid) -> apps::Model {
    let first = apps::Entity::find_by_id(first)
        .one(conn)
        .await
        .expect("read the first app")
        .expect("the first app");
    let id = Uuid::new_v4();
    apps::ActiveModel {
        id: ActiveValue::Set(id),
        slug: ActiveValue::Set(format!("lever-app-{}", id.simple())),
        name: ActiveValue::Set("Lever App".into()),
        org_id: ActiveValue::Set(first.org_id),
        project_id: ActiveValue::Set(first.project_id),
        branch: ActiveValue::Set("main".into()),
        source_repo: ActiveValue::Set("env/test".into()),
        status: ActiveValue::Set("active".into()),
        source_type: ActiveValue::Set("s3".into()),
        source_config: ActiveValue::Set(json!({})),
        ..Default::default()
    }
    .insert(conn)
    .await
    .expect("seed the sibling app")
}

/// A build of `app` whose manifest claims `levers` of the decision.
async fn claiming(conn: &DatabaseConnection, app: Uuid, label: &str, levers: &[&str]) -> Uuid {
    let build = seed_build(conn, app, label).await;
    let manifest = json!({ "decisions": { DECISION: { "levers": levers } } });
    conn.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "UPDATE app_builds SET manifest_json = $2 WHERE id = $1",
        [build.into(), manifest.into()],
    ))
    .await
    .expect("set the manifest");
    build
}

async fn app(conn: &DatabaseConnection, id: Uuid) -> apps::Model {
    apps::Entity::find_by_id(id)
        .one(conn)
        .await
        .expect("read the app")
        .expect("the app")
}

fn uses(levers: &[&str]) -> std::collections::BTreeMap<String, decision_uses::DecisionUse> {
    decision_uses::parse(Some(
        &json!({ "decisions": { DECISION: { "levers": levers } } }),
    ))
    .expect("a valid block")
}

fn assert_lever_owned(refused: &PromoteError, owner: &str) {
    let PromoteError::Blocked(blockers) = refused else {
        panic!("expected a blocker, got {refused:?}");
    };
    assert_eq!(blockers.len(), 1, "{blockers:?}");
    assert_eq!(blockers[0].code, "decision_lever_owned");
    assert!(
        blockers[0].message.contains(owner) && blockers[0].message.contains(LEVER),
        "names the owner and the lever: {}",
        blockers[0].message
    );
}

/// The owner is named to another app, never to itself, and only in the
/// environment its build is served in.
#[tokio::test]
async fn claim_conflicts_names_another_owner_in_the_same_environment() {
    let conn = test_db().await;
    let owner = app(&conn, seed_app(&conn).await).await;
    let other = sibling(&conn, owner.id).await;
    let live = claiming(&conn, owner.id, "owner-live", &[LEVER]).await;
    set_pointer(&conn, owner.id, &AppEnvironment::Production, Some(live)).await;
    let claim = uses(&[LEVER, "spend_scale"]);
    let conflicts = |app_id, environment| {
        decision_uses::claim_conflicts(&conn, owner.project_id, app_id, environment, &claim)
    };

    let theirs = conflicts(other.id, "production").await.expect("read");
    assert_eq!(
        theirs.len(),
        1,
        "only the lever the owner holds: {theirs:?}"
    );
    assert!(
        theirs[0].contains(&owner.slug) && theirs[0].contains(LEVER),
        "{theirs:?}"
    );
    assert!(
        conflicts(owner.id, "production")
            .await
            .expect("read")
            .is_empty(),
        "an app's own build never clashes with it"
    );
    assert!(
        conflicts(other.id, "staging")
            .await
            .expect("read")
            .is_empty(),
        "staging is owned separately"
    );
}

/// A staging move onto a build claiming a lever another app's staging build
/// owns is refused and moves nothing; the owner's own next build moves.
#[tokio::test]
async fn a_staging_move_onto_a_clashing_build_is_refused() {
    let conn = test_db().await;
    let owner = app(&conn, seed_app(&conn).await).await;
    let other = sibling(&conn, owner.id).await;
    let staged = claiming(&conn, owner.id, "owner-staged", &[LEVER]).await;
    set_pointer(&conn, owner.id, &AppEnvironment::Staging, Some(staged)).await;
    let clashing = claiming(&conn, other.id, "other-clash", &[LEVER]).await;

    let refused = move_staging(&conn, &staging_move(other.id, clashing))
        .await
        .expect_err("the lever has an owner in staging");
    assert_lever_owned(&refused, &owner.slug);
    let pointer = envs::pointer(&conn, other.id, &AppEnvironment::Staging).await;
    assert_eq!(pointer.expect("read staging"), None, "staging did not move");

    let next = claiming(&conn, owner.id, "owner-next", &[LEVER]).await;
    move_staging(&conn, &staging_move(owner.id, next))
        .await
        .expect("the owner's own build moves");
}

/// Production's one move (Make Live, promote, rollback) refuses a build whose
/// lever another app's production build owns, though staging served it.
#[tokio::test]
async fn a_production_move_onto_a_clashing_build_is_refused() {
    let conn = test_db().await;
    let owner = app(&conn, seed_app(&conn).await).await;
    let other = sibling(&conn, owner.id).await;
    let actor = seed_user(&conn).await;
    let live = claiming(&conn, owner.id, "owner-live", &[LEVER]).await;
    set_pointer(&conn, owner.id, &AppEnvironment::Production, Some(live)).await;
    let clashing = claiming(&conn, other.id, "other-clash", &[LEVER]).await;
    // Staging served it (no staging owner there), so only the lever stands in the way.
    move_staging(&conn, &staging_move(other.id, clashing))
        .await
        .expect("staging has no owner of the lever");

    let mv = ProductionMove {
        app_id: other.id,
        build: clashing.into(),
        action: EnvAction::Rollback,
        actor: Some(actor),
        actor_via: None,
        expect_current: None,
        refuse_same: true,
        break_listeners: false,
        checks: Default::default(),
    };
    let refused = move_production(&conn, &crate::publisher(), &mv)
        .await
        .expect_err("the lever has an owner in production");
    assert_lever_owned(&refused, &owner.slug);
    let pointer = envs::pointer(&conn, other.id, &AppEnvironment::Production).await;
    assert_eq!(
        pointer.expect("read production"),
        None,
        "production did not move"
    );
}

fn staging_move(app_id: Uuid, build: Uuid) -> StagingMove {
    StagingMove {
        app_id,
        build,
        action: EnvAction::Rollback,
        actor: None,
        expect_current: None,
    }
}

/// Two apps claiming one lever at once: the second move waits on the workspace's
/// lever lock, then reads the first's committed pointer and is refused, rather
/// than both reading "no owner" under their own app row locks.
#[tokio::test]
async fn a_racing_claim_waits_for_the_first_and_is_refused() {
    use sea_orm::TransactionTrait;
    use std::time::Duration;

    let conn = test_db().await;
    let owner = app(&conn, seed_app(&conn).await).await;
    let other = sibling(&conn, owner.id).await;
    let first = claiming(&conn, owner.id, "owner-first", &[LEVER]).await;
    let second = claiming(&conn, other.id, "other-second", &[LEVER]).await;

    // The first claim, mid-move: holding the lever lock, its pointer not yet committed.
    let txn = conn.begin().await.expect("begin");
    txn.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT pg_advisory_xact_lock(hashtextextended($1, 0))",
        [format!("decision_levers:{}:staging", owner.project_id).into()],
    ))
    .await
    .expect("take the lever lock");
    set_pointer(&txn, owner.id, &AppEnvironment::Staging, Some(first)).await;

    let racer = conn.clone();
    let racing =
        tokio::spawn(async move { move_staging(&racer, &staging_move(other.id, second)).await });
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(
        !racing.is_finished(),
        "the second claim waits for the first"
    );
    txn.commit().await.expect("the first claim lands");

    let refused = racing
        .await
        .expect("the move ran")
        .expect_err("the first claim owns the lever now");
    assert_lever_owned(&refused, &owner.slug);
}
