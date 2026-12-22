//! Bring the queue's copy of each app's function pauses back to the app's map
//! (`apps.function_pauses`) when a write skipped it. The app's own switch
//! (`apps.functions_paused`) is part of the same copy, as the map's `"*"`
//! note: a switch an older build stored on, or off, is healed here too. The
//! org kill switch's copy has its own pass ([`super::org_function_hold`]).
//!
//! The console's write mirrors the map in its own transaction
//! ([`super::functions_access`], `agentic_runtime::function_hold`). A build from
//! before the mirror writes the map alone: while one serves requests (a rolling
//! deploy, or a revert and a roll forward), a resume leaves the function held
//! in the queue with nothing in the console to show it, and a pause leaves its
//! queued runs to be claimed and refused. Pauses stored before the mirror
//! existed have no copy either. Nobody has to write anything for this to heal:
//! every serve process runs [`reconcile_all`] once at boot and then every
//! [`INTERVAL`] (`oxy-server`'s `drivers::function_hold_reconcile`, its boot
//! job `custom_app_function_hold_reconcile`), and a pass
//! walks every app that has a mirrored row or a stored pause and rewrites the
//! rows of each whose pauses in force differ from its map's pauses in force
//! ([`reconcile_app`]). An app that no longer exists loses its rows. A pause
//! that runs out is no difference: neither side holds it, and the queue's
//! purge removes its row as it does any pause's.
//!
//! The compare is read without a lock; only an app that differs is rewritten,
//! re-read under its row lock as the console's write does, so a reconcile
//! never overwrites a write it raced. An app in agreement costs two reads and
//! no write, so its rows keep their ids (Internal jobs addresses a row by id).
//! Idempotent, so every replica running it is harmless.

use std::time::Duration;

use agentic_runtime::function_hold::{FunctionPause, mirrored, mirrored_apps, same_holds, sync};
use entity::apps;
use entity::prelude::Apps;
use oxy_custom_apps_runtime::function_pauses::FunctionPauses;
use sea_orm::{
    DatabaseBackend, DatabaseConnection, DbErr, EntityTrait, FromQueryResult, QuerySelect,
    Statement, TransactionTrait,
};
use uuid::Uuid;

/// How often every serve process compares the maps with the queue's copy: the
/// longest a write that skipped the mirror stays wrong.
pub const INTERVAL: Duration = Duration::from_secs(60);

/// What the queue should hold for `app`: its map's function pauses in force,
/// or none for an app that is gone.
fn wanted(app: Option<&apps::Model>) -> Vec<FunctionPause> {
    app.map(|app| {
        super::functions_access::queue_holds(
            app.functions_paused,
            &FunctionPauses::from_json(&app.function_pauses),
        )
    })
    .unwrap_or_default()
}

/// Rewrite `app_id`'s mirrored pauses when they differ from its map (or the
/// app is gone). Whether anything was written.
pub async fn reconcile_app(db: &DatabaseConnection, app_id: &str) -> Result<bool, DbErr> {
    let id = Uuid::parse_str(app_id).ok();
    let read = match id {
        Some(id) => Apps::find_by_id(id).one(db).await?,
        None => None,
    };
    if same_holds(&mirrored(db, app_id).await?, &wanted(read.as_ref())) {
        return Ok(false);
    }
    let txn = db.begin().await?;
    let locked = match id {
        Some(id) => Apps::find_by_id(id).lock_exclusive().one(&txn).await?,
        None => None,
    };
    let want = wanted(locked.as_ref());
    if same_holds(&mirrored(&txn, app_id).await?, &want) {
        txn.rollback().await?;
        return Ok(false);
    }
    sync(&txn, app_id, &want).await?;
    txn.commit().await?;
    Ok(true)
}

/// Every app to compare: each with a mirrored row, each whose map is not
/// empty, and each whose switch is stored on (a pause stored before the
/// mirror existed has no row yet; an app switch can be on with no note).
pub async fn apps_to_reconcile(db: &DatabaseConnection) -> Result<Vec<String>, DbErr> {
    #[derive(FromQueryResult)]
    struct Row {
        id: String,
    }
    let mut ids: Vec<String> = Row::find_by_statement(Statement::from_string(
        DatabaseBackend::Postgres,
        "SELECT id::text AS id FROM apps \
         WHERE function_pauses <> '{}'::jsonb OR functions_paused",
    ))
    .all(db)
    .await?
    .into_iter()
    .map(|r| r.id)
    .collect();
    ids.extend(mirrored_apps(db).await?);
    ids.sort_unstable();
    ids.dedup();
    Ok(ids)
}

/// One pass over every app: how many were rewritten. An app that fails is
/// logged and skipped; the next pass tries it again.
pub async fn reconcile_all(db: &DatabaseConnection) -> Result<usize, DbErr> {
    let mut rewritten = 0;
    for app_id in apps_to_reconcile(db).await? {
        match reconcile_app(db, &app_id).await {
            Ok(true) => rewritten += 1,
            Ok(false) => {}
            Err(e) => tracing::warn!(app = %app_id, error = %e,
                "function hold reconcile: app skipped; will retry on the next pass"),
        }
    }
    Ok(rewritten)
}
