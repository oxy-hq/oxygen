//! The switch that stops one custom app's functions (G3): the per-app twin
//! of the org's `pause_app_functions` flag, for an incident that one app
//! causes.
//!
//! `GET /api/customer-apps/{id}/functions-access` reads `apps.functions_paused`
//! and the pauses beside it (`apps.function_pauses`: the app-level note under
//! `"*"`, and one entry per paused function, which a `schedule` scope limits to
//! its cron fires, and an `until` ends by itself); `PUT` sets the app-level
//! switch, and `PUT …/{function}` one function's. While a pause holds, every run of the app's functions is refused
//! at admission (`FunctionsPaused`, a `503` with `Retry-After`: a call, a
//! schedule, a queued run), and its webhook deliveries are answered `503`
//! before they are queued, so a provider retries them once it is off. Runbook:
//! `internal-docs/feature-flags.md`, "Kill switches".
//!
//! A function's own pause also holds its queued runs, rather than letting them
//! be claimed and refused: every write mirrors the pauses in force into the
//! queue's pauses, in the same transaction (`agentic_runtime::function_hold`),
//! and the run selections pass over the function's queued runs until it is
//! resumed or its `until` passes. So does the app-level switch: the same write
//! mirrors it as one more row (scope `app_functions_paused`, target the app),
//! which holds every queued run of the app. A write that skipped the mirror (a
//! build without it, during a rolling deploy or after a revert) is healed
//! within a minute by [`super::function_hold_reconcile`], which every serve
//! process runs.
//!
//! **Resuming with a discard.** `PUT` `{"paused": false, "discardQueued":
//! true}` drops the queued runs the app-level pause held instead of starting
//! them: in the transaction that lifts it, before its row goes, each is
//! cancelled and ended `cancelled` with a reason
//! (`oxy_airconductor::crud::cancel_held_runs`, then
//! `agentic_runtime::function_hold::end_discarded`). Only runs the lift would
//! start: never a running one, nor one a function pause, the app's own hold,
//! the org's switch or a queue pause still holds. Refused with a pause
//! (`discard_needs_resume`); a no-op when nothing lifts.
//!
//! Both sit behind the console nest's staff layers and read or write Oxy's
//! Postgres alone (FleetOk). The PUT refuses a sandbox agent token
//! ([`RefuseSandboxAgent`]) and a publish token, as the model-calls switch
//! does, writes one audit row, `app.functions_access_changed` (`app.function_access_changed`
//! for a function), with the value before and after, and writes nothing when the value is unchanged. It drops
//! this replica's cached resolution of the app; another replica's expires
//! within `CACHE_TTL` (60 s), the `Retry-After` a refusal asks for.

use axum::extract::Path;
use axum::http::StatusCode;
use axum::{Extension, Json};
use chrono::{DateTime, Utc};
use entity::apps;
use entity::prelude::Apps;
use oxy_authn::types::AppPublishTokenAuth;
use oxy_custom_apps_runtime::function_pauses::{
    FunctionPauses, MAX_REASON_CHARS, Pause, PauseScope,
};
use oxy_platform::db::establish_connection;
use oxy_surface_core::agent_refusal::RefuseSandboxAgent;
use oxy_surface_core::audit::{self, AuditEntry, RequestActor};
use sea_orm::{
    ActiveModelTrait, ActiveValue, DatabaseConnection, EntityTrait, QuerySelect, TransactionTrait,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use uuid::Uuid;

use super::dto::{ApiErr, ErrorBody};
use super::ops::{api_err, internal};

/// The audit action of a change to the app-level switch.
pub const FUNCTIONS_ACCESS_CHANGED: &str = "app.functions_access_changed";
/// The audit action of a change to one function's pause.
pub const FUNCTION_ACCESS_CHANGED: &str = "app.function_access_changed";

#[derive(Debug, Default, Deserialize)]
pub struct FunctionsAccessRequest {
    pub paused: bool,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub until: Option<String>,
    /// With `paused: false`: drop the queued runs the pause held instead of
    /// starting them (see the module docs).
    #[serde(default, rename = "discardQueued")]
    pub discard_queued: bool,
}

#[derive(Debug, Default, Deserialize)]
pub struct FunctionAccessRequest {
    pub paused: bool,
    #[serde(default)]
    pub scope: Option<PauseScope>,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub until: Option<String>,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct FunctionsAccessResponse {
    /// The effective app-level state.
    pub paused: bool,
    /// The note on the app-level pause, if one is stored and holds.
    pub pause: Option<Pause>,
    /// The per-function pauses that still hold.
    pub functions: BTreeMap<String, Pause>,
    /// How many queued runs a resume with `discardQueued` dropped; absent
    /// otherwise.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub discarded: Option<usize>,
}

impl FunctionsAccessResponse {
    fn of(app: &apps::Model, now: DateTime<Utc>) -> Self {
        let pauses = FunctionPauses::from_json(&app.function_pauses);
        Self {
            paused: pauses.app_paused(app.functions_paused, now),
            pause: pauses.app_note(now).cloned(),
            functions: pauses
                .live_functions(now)
                .map(|(name, pause)| (name.to_string(), pause.clone()))
                .collect(),
            discarded: None,
        }
    }
}

/// The reason a run dropped by a resume with `discardQueued` ends with.
pub const DISCARDED_ON_RESUME: &str = "discarded: queued while the app's functions were paused, \
                                       and dropped when the pause was lifted";

fn coded(code: &'static str, message: &str) -> ApiErr {
    (
        StatusCode::BAD_REQUEST,
        Json(ErrorBody {
            message: message.to_string(),
            error: Some(code),
        }),
    )
}

async fn app_of(db: &DatabaseConnection, id: Uuid) -> Result<apps::Model, ApiErr> {
    Apps::find_by_id(id)
        .one(db)
        .await
        .map_err(internal)?
        .ok_or_else(|| api_err(StatusCode::NOT_FOUND, "App not found."))
}

/// `GET /api/customer-apps/{id}/functions-access`: the switch as it is.
pub async fn get_functions_access(
    Path(id): Path<Uuid>,
) -> Result<Json<FunctionsAccessResponse>, ApiErr> {
    let db = establish_connection().await.map_err(internal)?;
    let app = app_of(&db, id).await?;
    Ok(Json(FunctionsAccessResponse::of(&app, Utc::now())))
}

fn refuse_publish_token(marker: &Option<Extension<AppPublishTokenAuth>>) -> Result<(), ApiErr> {
    if marker.is_some() {
        return Err(api_err(
            StatusCode::FORBIDDEN,
            "a publish token cannot pause or resume an app's functions: sign in as a person",
        ));
    }
    Ok(())
}

/// The `until` a request names: an RFC 3339 instant in the future.
fn until_of(raw: Option<&str>, now: DateTime<Utc>) -> Result<Option<DateTime<Utc>>, ApiErr> {
    let Some(raw) = raw.filter(|r| !r.is_empty()) else {
        return Ok(None);
    };
    let until = DateTime::parse_from_rfc3339(raw)
        .map_err(|_| coded("invalid_until", "`until` is not an RFC 3339 instant"))?
        .with_timezone(&Utc);
    if until <= now {
        return Err(coded("until_in_past", "`until` is already past"));
    }
    Ok(Some(until))
}

/// The reason, trimmed; at most [`MAX_REASON_CHARS`].
fn reason_of(raw: Option<&str>, required: bool) -> Result<String, ApiErr> {
    let reason = raw.unwrap_or("").trim();
    if required && reason.is_empty() {
        return Err(coded("reason_required", "a reason is required to pause"));
    }
    if reason.chars().count() > MAX_REASON_CHARS {
        return Err(coded(
            "reason_too_long",
            "the reason is at most 500 characters",
        ));
    }
    Ok(reason.to_string())
}

/// `PUT /api/customer-apps/{id}/functions-access`: the switch as it now is.
pub async fn set_functions_access(
    _: RefuseSandboxAgent,
    actor: RequestActor,
    marker: Option<Extension<AppPublishTokenAuth>>,
    Path(id): Path<Uuid>,
    Json(req): Json<FunctionsAccessRequest>,
) -> Result<Json<FunctionsAccessResponse>, ApiErr> {
    refuse_publish_token(&marker)?;
    refuse_discard_on_pause(&req)?;
    let now = Utc::now();
    let want = AppWant {
        paused: req.paused,
        reason: reason_of(req.reason.as_deref(), false)?,
        until: until_of(req.until.as_deref(), now)?,
        by: actor.label().to_string(),
    };
    let discard = req
        .discard_queued
        .then(|| format!("{DISCARDED_ON_RESUME} (by {})", want.by));
    let db = establish_connection().await.map_err(internal)?;
    let edit = edit_locked(&db, id, discard.as_deref(), |app| {
        Ok(app_decision(app, &want, now))
    })
    .await?;
    let asked = req.discard_queued.then_some(edit.discarded);
    Ok(Json(answer_app(&db, &actor, edit, asked, now).await))
}

/// `discardQueued` is a choice made when the pause lifts: refused on a pause.
fn refuse_discard_on_pause(req: &FunctionsAccessRequest) -> Result<(), ApiErr> {
    if req.paused && req.discard_queued {
        return Err(coded(
            "discard_needs_resume",
            "`discardQueued` drops the runs a pause held when it is lifted: send it with \
             `paused: false`",
        ));
    }
    Ok(())
}

/// The switch as an app-level edit left it, with the runs it dropped when
/// `discardQueued` was asked; audited when something changed.
async fn answer_app(
    db: &DatabaseConnection,
    actor: &RequestActor,
    edit: Edit,
    asked: Option<usize>,
    now: DateTime<Utc>,
) -> FunctionsAccessResponse {
    let before = FunctionsAccessResponse::of(&edit.before, now);
    let Some(saved) = edit.after else {
        return FunctionsAccessResponse {
            discarded: asked,
            ..before
        };
    };
    let after = FunctionsAccessResponse {
        discarded: asked,
        ..FunctionsAccessResponse::of(&saved, now)
    };
    let mut after_state = app_state(after.paused, after.pause.as_ref());
    if let Some(discarded) = asked {
        after_state["discarded"] = json!(discarded);
    }
    audit::record_best_effort(
        db,
        AuditEntry::for_request(actor, FUNCTIONS_ACCESS_CHANGED)
            .org(saved.org_id)
            .target("app", id_of(&saved), label_of(&saved))
            .change(app_state(before.paused, before.pause.as_ref()), after_state),
    )
    .await;
    after
}

/// What the app-level audit rows carry: the state, why and until when (and,
/// after a resume with `discardQueued`, how many queued runs were dropped).
fn app_state(paused: bool, note: Option<&Pause>) -> Value {
    json!({
        "paused": paused,
        "reason": note.map(|p| p.reason.as_str()),
        "until": note.and_then(|p| p.until),
    })
}

/// What an app-level request asks for.
struct AppWant {
    paused: bool,
    reason: String,
    until: Option<DateTime<Utc>>,
    by: String,
}

/// The write an app-level request makes to `app` as it is now, or `None`
/// when it would change nothing.
fn app_decision(app: &apps::Model, want: &AppWant, now: DateTime<Utc>) -> Option<Decision> {
    let before = FunctionsAccessResponse::of(app, now);
    let pauses = FunctionPauses::from_json(&app.function_pauses);
    let named = !want.reason.is_empty() || want.until.is_some();
    let unchanged = match (before.paused, want.paused) {
        (true, true) => {
            !named
                || before
                    .pause
                    .as_ref()
                    .is_some_and(|p| p.reason == want.reason && p.until == want.until)
        }
        // Already running. A switch whose note ran out is still stored on,
        // though, and a resume is the request to store it off.
        (false, false) => !pauses.app_switch_lapsed(app.functions_paused, now),
        _ => false,
    };
    if unchanged {
        return None;
    }
    let next = if want.paused {
        let note = Pause {
            scope: PauseScope::All,
            reason: want.reason.clone(),
            by: want.by.clone(),
            at: now,
            until: want.until,
        };
        pauses.set_app_note(note, now)
    } else {
        pauses.clear_app_note(now)
    };
    Some((Some(want.paused), next))
}

fn id_of(app: &apps::Model) -> String {
    app.id.to_string()
}

fn label_of(app: &apps::Model) -> String {
    format!("{} ({})", app.name, app.slug)
}

/// What a request writes: the switch (when it sets one) and the pauses.
type Decision = (Option<bool>, FunctionPauses);

/// An app as it was under the lock, and as saved when something changed.
struct Edit {
    before: apps::Model,
    after: Option<apps::Model>,
    /// How many queued runs the lift dropped (`discardQueued`).
    discarded: usize,
}

/// Read the app with its row locked, let `decide` say what to write, write
/// it and commit, then drop this replica's cached resolution of the app
/// (another replica's expires within `CACHE_TTL`). The lock is what keeps two
/// operators pausing two functions of one app from overwriting each other.
///
/// With `discard` (the reason a dropped run ends with), a write that lifts the
/// app-level pause first drops the queued runs it held, on the same
/// transaction and before the mirror removes the row, so no selection can
/// claim one in between.
async fn edit_locked(
    db: &DatabaseConnection,
    id: Uuid,
    discard: Option<&str>,
    decide: impl FnOnce(&apps::Model) -> Result<Option<Decision>, ApiErr>,
) -> Result<Edit, ApiErr> {
    let txn = db.begin().await.map_err(internal)?;
    let app = Apps::find_by_id(id)
        .lock_exclusive()
        .one(&txn)
        .await
        .map_err(internal)?
        .ok_or_else(|| api_err(StatusCode::NOT_FOUND, "App not found."))?;
    let Some((flag, pauses)) = decide(&app)? else {
        // Nothing to store, but the queue's copy is rewritten from the map all
        // the same: a request that repeats a pause heals a copy gone stale at
        // once, without waiting for the reconcile pass.
        let stored = FunctionPauses::from_json(&app.function_pauses);
        mirror(&txn, id, app.functions_paused, &stored).await?;
        txn.commit().await.map_err(internal)?;
        return Ok(Edit {
            before: app,
            after: None,
            discarded: 0,
        });
    };
    let switch = flag.unwrap_or(app.functions_paused);
    let now = Utc::now();
    let discarded = match discard.filter(|_| lifts_app(&app, switch, &pauses, now)) {
        Some(reason) => discard_app_held(&txn, id, reason).await?,
        None => 0,
    };
    let saved = save(&txn, &app, flag, &pauses, now).await?;
    mirror(&txn, id, switch, &pauses).await?;
    txn.commit().await.map_err(internal)?;
    crate::custom_apps_cache::invalidate_app_resolution_cache_for_app(id);
    Ok(Edit {
        before: app,
        after: Some(saved),
        discarded,
    })
}

/// Whether storing `switch` and `pauses` on `app` lifts its app-level pause.
fn lifts_app(app: &apps::Model, switch: bool, pauses: &FunctionPauses, now: DateTime<Utc>) -> bool {
    FunctionPauses::from_json(&app.function_pauses).app_paused(app.functions_paused, now)
        && !pauses.app_paused(switch, now)
}

/// Write the switch (when the request sets one) and the pauses to `app`.
async fn save(
    txn: &sea_orm::DatabaseTransaction,
    app: &apps::Model,
    flag: Option<bool>,
    pauses: &FunctionPauses,
    now: DateTime<Utc>,
) -> Result<apps::Model, ApiErr> {
    let id = app.id;
    let mut active: apps::ActiveModel = app.clone().into();
    if let Some(flag) = flag {
        active.functions_paused = ActiveValue::Set(flag);
    }
    active.function_pauses = ActiveValue::Set(pauses.to_json());
    active.updated_at = ActiveValue::Set(now.fixed_offset());
    active.update(txn).await.map_err(|e| {
        tracing::error!("functions pauses of app {id} not saved: {e}");
        internal(e)
    })
}

/// Drop the queued runs app `id`'s own switch holds, on the transaction that
/// lifts it: how many.
async fn discard_app_held(
    txn: &sea_orm::DatabaseTransaction,
    id: Uuid,
    reason: &str,
) -> Result<usize, ApiErr> {
    use agentic_runtime::function_hold::{APP_SCOPE, end_discarded};
    let failed = |e: sea_orm::DbErr| {
        tracing::error!("queued runs of app {id} not discarded: {e}");
        internal(e)
    };
    let dropped = oxy_airconductor::crud::cancel_held_runs(txn, APP_SCOPE, &id.to_string())
        .await
        .map_err(failed)?;
    end_discarded(txn, &dropped, reason).await.map_err(failed)?;
    if !dropped.is_empty() {
        tracing::info!(app = %id, runs = dropped.len(), "app functions resumed: held queued runs discarded");
    }
    Ok(dropped.len())
}

/// Rewrite the queue's copy of app `id`'s pauses from its switch and
/// `pauses`, on the transaction that holds the app row's lock.
async fn mirror(
    txn: &sea_orm::DatabaseTransaction,
    id: Uuid,
    switch: bool,
    pauses: &FunctionPauses,
) -> Result<(), ApiErr> {
    agentic_runtime::function_hold::sync(txn, &id.to_string(), &queue_holds(switch, pauses))
        .await
        .map_err(|e| {
            tracing::error!("function pauses of app {id} not mirrored to the queue: {e}");
            internal(e)
        })
}

/// The pauses the queue holds, from the switch and the map about to be
/// stored: the app-level pause when it holds (as a pause of
/// `function_hold::APP_KEY`), and each function pause in force now
/// (`agentic_runtime::function_hold`). The map drops an expired entry on
/// every write, and the queue's copy lifts at the same `until`, so the two
/// agree on when a pause ends.
pub(super) fn queue_holds(
    switch: bool,
    pauses: &FunctionPauses,
) -> Vec<agentic_runtime::function_hold::FunctionPause> {
    use agentic_runtime::function_hold::{APP_KEY, FunctionPause};
    let now = Utc::now();
    let app = pauses.app_paused(switch, now).then(|| {
        let note = pauses.app_note(now);
        FunctionPause {
            function: APP_KEY.to_string(),
            cron_only: false,
            reason: note.map(|n| n.reason.clone()).unwrap_or_default(),
            paused_by: note.map(|n| n.by.clone()).unwrap_or_default(),
            paused_at: note.map_or(now, |n| n.at),
            until: note.and_then(|n| n.until),
        }
    });
    app.into_iter()
        .chain(
            pauses
                .live_functions(now)
                .map(|(function, pause)| FunctionPause {
                    function: function.to_string(),
                    cron_only: pause.scope == PauseScope::Schedule,
                    reason: pause.reason.clone(),
                    paused_by: pause.by.clone(),
                    paused_at: pause.at,
                    until: pause.until,
                }),
        )
        .collect()
}

/// The pause a function request asks for: `None` resumes.
fn wanted_pause(
    req: &FunctionAccessRequest,
    by: &str,
    now: DateTime<Utc>,
) -> Result<Option<Pause>, ApiErr> {
    if !req.paused {
        return Ok(None);
    }
    Ok(Some(Pause {
        scope: req.scope.unwrap_or(PauseScope::All),
        reason: reason_of(req.reason.as_deref(), true)?,
        by: by.to_string(),
        at: now,
        until: until_of(req.until.as_deref(), now)?,
    }))
}

/// The write one function's request makes to `app` as it is now, or `None`
/// when it would change nothing.
fn function_decision(
    app: &apps::Model,
    function: &str,
    wanted: Option<&Pause>,
    now: DateTime<Utc>,
) -> Result<Option<Decision>, ApiErr> {
    let pauses = FunctionPauses::from_json(&app.function_pauses);
    if same_pause(pauses.function_note(function, now), wanted) {
        return Ok(None);
    }
    let next = match wanted {
        Some(pause) => pauses
            .set_function(function, pause.clone(), now)
            .map_err(|e| coded(e.code(), &e.to_string()))?,
        None => pauses.clear_function(function, now),
    };
    // `next` no longer holds an app note that ran out, so the switch it kept
    // open is stored off in the same write.
    let switch = pauses
        .app_switch_lapsed(app.functions_paused, now)
        .then_some(false);
    Ok(Some((switch, next)))
}

/// `PUT /api/customer-apps/{id}/functions-access/{function}`: pause or resume
/// one function.
pub async fn set_function_access(
    _: RefuseSandboxAgent,
    actor: RequestActor,
    marker: Option<Extension<AppPublishTokenAuth>>,
    Path((id, function)): Path<(Uuid, String)>,
    Json(req): Json<FunctionAccessRequest>,
) -> Result<Json<FunctionsAccessResponse>, ApiErr> {
    refuse_publish_token(&marker)?;
    let now = Utc::now();
    let wanted = wanted_pause(&req, actor.label(), now)?;
    let db = establish_connection().await.map_err(internal)?;
    let edit = edit_locked(&db, id, None, |app| {
        function_decision(app, &function, wanted.as_ref(), now)
    })
    .await?;
    let Some(saved) = edit.after else {
        return Ok(Json(FunctionsAccessResponse::of(&edit.before, now)));
    };
    let before = FunctionPauses::from_json(&edit.before.function_pauses)
        .function_note(&function, now)
        .cloned();
    audit::record_best_effort(
        &db,
        AuditEntry::for_request(&actor, FUNCTION_ACCESS_CHANGED)
            .org(saved.org_id)
            .target("app", id_of(&saved), label_of(&saved))
            .change(
                json!({ "function": function, "pause": before }),
                json!({ "function": function, "pause": wanted }),
            ),
    )
    .await;
    Ok(Json(FunctionsAccessResponse::of(&saved, now)))
}

/// Whether a request would leave the function's pause as it is (who and when
/// do not count).
fn same_pause(before: Option<&Pause>, wanted: Option<&Pause>) -> bool {
    match (before, wanted) {
        (None, None) => true,
        (Some(b), Some(w)) => b.scope == w.scope && b.reason == w.reason && b.until == w.until,
        _ => false,
    }
}
