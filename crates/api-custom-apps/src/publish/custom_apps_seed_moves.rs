//! The dev seed's moves through the publish saga (custom-apps split C10a):
//! the example app made live ([`point_live`]), and the demo fixture's release
//! history published and promoted ([`publish_release`], [`promote_release`]).
//!
//! Moved here verbatim from `admin::seed_apps::point_app_at` and
//! `admin::seed_fixture::releases::run`, so the seed names none of the saga's
//! functions. The seed reaches them through its own port
//! (`admin::seed::SeedMoves`), which `oxy-server` implements over these: an
//! implementation here would make the saga name the admin group.

use chrono::Utc;
use entity::prelude::Apps;
use oxy_authz::AuthenticatedUser;
use oxy_custom_apps::publisher::Publisher;
use oxy_shared::errors::OxyError;
use oxy_surface_core::audit::RequestActor;
use sea_orm::{
    ActiveModelTrait, ActiveValue, DatabaseConnection, EntityTrait, IntoActiveModel,
    TransactionTrait,
};
use uuid::Uuid;

use crate::custom_apps_promote::ProductionMove;
use crate::custom_apps_promote::act;
use crate::custom_apps_promote::production::{lock_app, move_locked};
use crate::custom_apps_promote::resolve::PromoteRequest;
use crate::custom_apps_publish::{OrgRef, PublishInput, PublishTarget, publish_to};
use crate::custom_apps_publish_audit;

/// Make the seeded example app's build `build_pk` live.
///
/// `published_at` is what the launcher filters on. Without it the app still
/// serves on a direct URL — `resolve_channel` falls back to the draft channel —
/// but never appears on the home grid. That half-state reads as "the launcher is
/// broken" rather than "the app isn't published", so the seed always sets it.
///
/// Production moves through [`move_locked`], the locked half of the one
/// production move (`custom_apps_promote`): the seed records staging's own
/// `publish` event first, in the same transaction, as a promoting publish does
/// — the evidence invariant 1 then finds — and production's pointer and
/// `published_at` are written by that one function rather than here. Not [`move_production`](crate::custom_apps_promote::move_production):
/// that applies the build's declared migrations to the org's stores, which a
/// seed must not do, and the seed's build is validated and a person's by
/// construction, so the admission it asks again cannot refuse it.
pub async fn point_live(
    (conn, publisher): (&DatabaseConnection, &Publisher),
    app_id: Uuid,
    build_pk: Uuid,
) -> Result<(), OxyError> {
    let db_err = |what: &str, e: &dyn std::fmt::Display| {
        OxyError::DBError(format!("{what} for app {app_id}: {e}"))
    };
    // The seed goes live through the same gate as every production move, before
    // it writes anything (no override: a seed never breaks a listener).
    let gated = async {
        let app = Apps::find_by_id(app_id).one(conn).await?;
        let build = entity::app_builds::Entity::find_by_id(build_pk)
            .one(conn)
            .await?;
        Ok::<_, sea_orm::DbErr>(app.zip(build))
    }
    .await
    .map_err(|e| db_err("read the app and build to gate", &e))?;
    if let Some((app, build)) = gated {
        crate::custom_apps_promote::production::event_gate(
            (conn, publisher),
            &app,
            &build,
            crate::custom_apps_environments::EnvAction::Promote,
            false,
        )
        .await
        .map_err(|e| db_err("gate the build", &e))?;
    }
    let txn = conn
        .begin()
        .await
        .map_err(|e| db_err("begin pointer move", &e))?;
    let row = lock_app(&txn, app_id)
        .await
        .map_err(|e| OxyError::RuntimeError(format!("app {app_id} vanished mid-deploy: {e}")))?;
    let mut active = row.into_active_model();
    active.updated_at = ActiveValue::Set(Utc::now().fixed_offset());
    let row = active
        .update(&txn)
        .await
        .map_err(|e| db_err("stamp the app", &e))?;
    crate::custom_apps_environments::record_move(
        &txn,
        app_id,
        &oxy_surface_core::custom_app_environment::AppEnvironment::Staging,
        Some(build_pk),
        crate::custom_apps_environments::EnvAction::Publish,
        None,
    )
    .await
    .map_err(|e| db_err("point staging at the build", &e))?;
    move_locked(&txn, row, &seed_promote(app_id, build_pk))
        .await
        .map_err(|e| db_err("make the build live", &e))?;
    txn.commit()
        .await
        .map_err(|e| db_err("commit pointer move", &e))?;
    Ok(())
}

/// The seed's move of production to `build_pk`: a promote by nobody.
fn seed_promote(app_id: Uuid, build_pk: Uuid) -> ProductionMove {
    ProductionMove {
        app_id,
        build: build_pk.into(),
        action: crate::custom_apps_environments::EnvAction::Promote,
        actor: None,
        actor_via: None,
        expect_current: None,
        refuse_same: false,
        break_listeners: false,
        // The platform's own example app: nobody promotes it and no runner
        // checks it, so the promote checks gate does not hold it.
        checks: crate::custom_apps_promote::ChecksAsk::fixture(),
    }
}

/// One fixture release published to staging by `actor`: `publish_to` (which
/// admits, inflates, validates, stores, records the build and its functions,
/// moves staging and reconciles staging's schedules), then the publish audit
/// row the HTTP handler writes. `org` is `(org_id, workspace_id)`; `bundle` is
/// `(app_slug, build_id, tarball)`. A refusal is its sentence.
pub async fn publish_release(
    (db, publisher): (&DatabaseConnection, &Publisher),
    actor: &RequestActor,
    org: (Uuid, Uuid),
    bundle: (&str, &str, Vec<u8>),
) -> Result<(), String> {
    let input = input(&actor.user, org, bundle);
    let published = publish_to(publisher, input, PublishTarget::Channels)
        .await
        .map_err(|e| e.to_string())?;
    custom_apps_publish_audit::published(db, actor, None, &published).await;
    Ok(())
}

/// One fixture release promoted to production by `actor`, through the plan
/// routes' own act (`custom_apps_promote::act::promote`: plan, blockers, the
/// one production function, production's schedule reconcile, the audit row).
/// `release` is `(build_id, expect_current)`: what production must serve now.
/// A refusal is its sentence.
pub async fn promote_release(
    (db, publisher): (&DatabaseConnection, &Publisher),
    actor: &RequestActor,
    app_id: Uuid,
    (build_id, production): (&str, Option<Uuid>),
) -> Result<(), String> {
    let request = PromoteRequest {
        from: "staging".to_string(),
        build: Some(build_id.to_string()),
        expect_current: Some(production),
        ..Default::default()
    };
    act::promote((db, publisher), actor, app_id, "production", &request)
        .await
        .map_err(|e| e.to_string())?;
    Ok(())
}

fn input(
    operator: &AuthenticatedUser,
    (org_id, workspace_id): (Uuid, Uuid),
    (app_slug, build_id, tarball): (&str, &str, Vec<u8>),
) -> PublishInput {
    PublishInput {
        org_ref: Some(OrgRef::Id(org_id)),
        app_slug: app_slug.to_string(),
        project_id: workspace_id,
        branch: None,
        build_id: build_id.to_string(),
        name: None,
        promote: false,
        tarball,
        manifest: None,
        source_repo: None,
        commit_sha: None,
        published_by: Some(operator.id),
        published_by_email: operator.email.clone(),
        publisher: Some(oxy_access::Caller::from_user(operator)),
        machine_app_id: None,
        published_via: None,
        semantic_revision_id: None,
        confirm_schedule_removals: Vec::new(),
        sdk_version: None,
    }
}
