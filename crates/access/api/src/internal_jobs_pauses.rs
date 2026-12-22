//! `/admin/internal-jobs/pauses` — hold queued work back without losing it.
//!
//! A pause names a scope: everything (`all`), one run `source_type`, or one workspace.
//! While it stands (`expires_at` unset or in the future) the claim path leaves the
//! matching roots' queued tasks alone (`oxy_airconductor::crud::run_is_paused_sql`);
//! lifting it lets them run. A pause is a fleet-wide act on every tenant at once, so
//! all three routes refuse a bounded grant with the `404` a fleet-wide action gets.
//!
//! An app's hold of its own queued work is a row of the same table (scope `app`,
//! target `<app_id>/<environment>`), written by the app, not here: staff cannot create
//! one, but the list shows them apart (`app_holds`), with the runs each holds, and
//! `DELETE` lifts one like any pause.
//!
//! An operator's pause of one app function is a row too (scope `app_function`, or
//! `app_function_schedule` for its cron fires only; target `<app_id>/<function>`),
//! mirrored from `apps.function_pauses` by the app console's functions access, which
//! stays its home (`agentic_runtime::function_hold`). The list shows them apart
//! (`function_pauses`). `DELETE` removes the mirrored row like any pause, which lifts
//! the queue's hold only: the function stays paused at admission, so its queued runs
//! are claimed and refused as before function pauses held them, and the reconcile every
//! serve process runs (`oxy-api-custom-apps`' `function_hold_reconcile`) writes the row
//! back within a minute while the app holds the pause. A row the app no longer holds
//! that reconcile removes by itself; a pause is resumed in the app's console.
//!
//! An operator's pause of a whole app (scope `app_functions_paused`, mirrored from
//! `apps.functions_paused` by the same console write) and the org's functions kill
//! switch (scope `org_functions_paused`, one row per app of a stopped org, mirrored
//! from the `pause_app_functions` flag by the reconcile) are rows too, target
//! `<app_id>`. The list shows them apart (`app_pauses`), with the app's and the org's
//! names. `DELETE` lifts the queue's copy only, as for a function pause; the
//! reconcile writes it back while the app or the flag still holds.
//!
//! `POST /org-pauses/{org_id}/discard` drops the queued runs an org's switch holds,
//! while it holds them, instead of letting them start when the flag is turned off
//! (`oxy_airconductor::crud::cancel_held_runs`): the flag has no write of ours to
//! lift it in, so the order is discard, then lift. A run another pause still holds,
//! or one running, is never touched.

use axum::extract::Path;
use axum::http::StatusCode;
use axum::response::Response;
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use chrono::{DateTime, FixedOffset};
use sea_orm::{
    ConnectionTrait, DatabaseBackend, DatabaseConnection, DbErr, FromQueryResult, Statement,
    TransactionTrait,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use super::internal_jobs_audit::{QUEUE_PAUSED, QUEUE_RESUMED};
use super::internal_jobs_reach::deny_out_of_scope_fleet;
use oxy_access::staff::admin_scope::AdminScope;
use oxy_surface_core::admin_db::{connect, db_err, error_body};
use oxy_surface_core::audit::{AuditEntry, RequestActor, record_best_effort};

const MIN_REASON: usize = 3;
const MAX_REASON: usize = 500;
const MIN_EXPIRY_SECS: u64 = 60;
/// A week.
const MAX_EXPIRY_SECS: u64 = 604_800;
const MAX_SOURCE_TYPE: usize = 64;

// The row

/// A pause, with how many root runs it is holding right now.
#[derive(Debug, Serialize, FromQueryResult)]
pub struct PauseDto {
    pub id: Uuid,
    pub scope: String,
    /// `''` for `all`; the run source type; the workspace id; or, for an app's
    /// hold, `<app_id>/<environment>`.
    pub target: String,
    /// The workspace's name, for a workspace pause; the app's, for an app's hold, a
    /// function pause, an app pause or an org pause.
    pub target_label: Option<String>,
    /// The app's org, for an app or org pause.
    pub org_id: Option<Uuid>,
    /// The org's name, for an app or org pause.
    pub org_label: Option<String>,
    pub reason: String,
    pub paused_by: String,
    pub paused_at: DateTime<FixedOffset>,
    pub expires_at: Option<DateTime<FixedOffset>>,
    /// Root runs with a queued, non-scope-owned task that this pause matches.
    pub held_runs: i64,
}

#[derive(Debug, Serialize)]
pub struct PausesResponse {
    /// The operators' pauses.
    pub pauses: Vec<PauseDto>,
    /// Apps holding their own queued work: routine, and often days long, so
    /// apart from the pauses an operator set.
    pub app_holds: Vec<PauseDto>,
    /// Operators' pauses of one app function, set in the app's console and
    /// mirrored here so the queue holds the function's runs.
    pub function_pauses: Vec<PauseDto>,
    /// Operators' pauses of a whole app (set in the app's console), and the
    /// org kill switch's hold of each app of a stopped org (set on the
    /// `pause_app_functions` flag), mirrored here so the queue holds the app's
    /// runs.
    pub app_pauses: Vec<PauseDto>,
}

/// The pause SELECT: every column of [`PauseDto`], over alias `p`. What a
/// pause holds is the selections' own predicate
/// (`oxy_airconductor::crud::pause_matches_run_sql`).
fn pause_select() -> String {
    let matches = oxy_airconductor::crud::pause_matches_run_sql("p", "r");
    format!(
        "\
    SELECT p.id, p.scope, p.target, COALESCE(w.name, a.name) AS target_label, \
           CASE WHEN p.scope IN ({app_pause_scopes}) THEN a.org_id END AS org_id, \
           CASE WHEN p.scope IN ({app_pause_scopes}) THEN o.name END AS org_label, \
           p.reason, p.paused_by, p.paused_at, p.expires_at, \
           (SELECT COUNT(*) FROM agentic_runs r \
             WHERE r.parent_run_id IS NULL \
               AND {matches} \
               AND EXISTS (SELECT 1 FROM agentic_task_queue q \
                            WHERE q.root_task_id = r.id \
                              AND q.queue_status = 'queued' \
                              AND q.scope_owned = FALSE)) AS held_runs \
    FROM agentic_queue_pauses p \
    LEFT JOIN workspaces w ON p.scope = 'workspace' AND w.id::text = p.target \
    LEFT JOIN apps a ON p.scope IN ({app_scopes}) \
                    AND a.id::text = split_part(p.target, '/', 1) \
    LEFT JOIN organizations o ON o.id = a.org_id ",
        app_scopes = quoted(&oxy_airconductor::crud::APP_SCOPES),
        app_pause_scopes = quoted(&APP_PAUSE_SCOPES),
    )
}

/// The scopes of an operator's pause of a whole app, and of an org's.
const APP_PAUSE_SCOPES: [&str; 2] = [
    oxy_airconductor::crud::APP_FUNCTIONS_PAUSED_SCOPE,
    oxy_airconductor::crud::ORG_FUNCTIONS_PAUSED_SCOPE,
];

/// `'a', 'b'`, for an `IN` list of constants.
fn quoted(items: &[&str]) -> String {
    items
        .iter()
        .map(|s| format!("'{s}'"))
        .collect::<Vec<_>>()
        .join(", ")
}

async fn fetch_pause(db: &DatabaseConnection, id: Uuid) -> Result<Option<PauseDto>, DbErr> {
    PauseDto::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        format!("{} WHERE p.id = $1", pause_select()),
        [id.into()],
    ))
    .one(db)
    .await
}

/// The pause routes of `/admin/internal-jobs`, merged into its router: the list,
/// a staff pause and its lift, and the discard of what an org's switch holds.
pub(super) fn routes<S: Clone + Send + Sync + 'static>() -> Router<S> {
    Router::new()
        .route("/pauses", get(list_pauses).post(create_pause))
        .route("/pauses/{id}", delete(delete_pause))
        .route("/org-pauses/{org_id}/discard", post(discard_org_held))
}

// GET /pauses
/// The unexpired pauses, newest first, the operators' apart from the apps' holds.
pub async fn list_pauses(scope: AdminScope) -> Result<Json<PausesResponse>, Response> {
    deny_out_of_scope_fleet(&scope)?;
    let db = connect(&oxy_platform::ProcessPlatformDb).await?;
    let all = PauseDto::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        format!(
            "{} \
             WHERE p.expires_at IS NULL OR p.expires_at > now() \
             ORDER BY p.paused_at DESC, p.id",
            pause_select()
        ),
        Vec::<sea_orm::Value>::new(),
    ))
    .all(&db)
    .await
    .map_err(db_err)?;
    let mut listed = PausesResponse {
        pauses: Vec::new(),
        app_holds: Vec::new(),
        function_pauses: Vec::new(),
        app_pauses: Vec::new(),
    };
    for pause in all {
        match pause.scope.as_str() {
            oxy_airconductor::crud::APP_SCOPE => listed.app_holds.push(pause),
            oxy_airconductor::crud::APP_FUNCTION_SCOPE
            | oxy_airconductor::crud::APP_FUNCTION_SCHEDULE_SCOPE => {
                listed.function_pauses.push(pause)
            }
            oxy_airconductor::crud::APP_FUNCTIONS_PAUSED_SCOPE
            | oxy_airconductor::crud::ORG_FUNCTIONS_PAUSED_SCOPE => listed.app_pauses.push(pause),
            _ => listed.pauses.push(pause),
        }
    }
    Ok(Json(listed))
}

// POST /pauses

#[derive(Debug, Deserialize)]
pub struct PauseBody {
    pub scope: String,
    pub target: Option<String>,
    pub reason: String,
    pub expires_in_secs: Option<u64>,
}

/// A request that passed every check that needs no database.
#[derive(Debug, PartialEq)]
pub(super) struct ValidPause {
    pub scope: &'static str,
    /// Normalised: empty for `all`, a hyphenated lower-case uuid for a workspace.
    pub target: String,
    pub reason: String,
    pub expires_in_secs: Option<i64>,
}

fn scope_name(raw: &str) -> Option<&'static str> {
    match raw {
        "all" => Some("all"),
        "source_type" => Some("source_type"),
        "workspace" => Some("workspace"),
        _ => None,
    }
}

fn valid_source_type(target: &str) -> bool {
    !target.is_empty()
        && target.len() <= MAX_SOURCE_TYPE
        && target
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

/// The scope's target, checked against the scope and normalised.
fn validate_target(scope: &str, target: &str) -> Result<String, String> {
    match scope {
        "all" if target.is_empty() => Ok(String::new()),
        "all" => Err("an 'all' pause takes no target".into()),
        "source_type" if valid_source_type(target) => Ok(target.to_string()),
        "source_type" => Err(
            "a 'source_type' pause needs a target of 1 to 64 characters from a-z, 0-9 and _".into(),
        ),
        _ => Uuid::parse_str(target)
            .map(|id| id.to_string())
            .map_err(|_| "a 'workspace' pause needs a workspace id as its target".to_string()),
    }
}

fn validate_reason(raw: &str) -> Result<String, String> {
    let reason = raw.trim();
    let len = reason.chars().count();
    if (MIN_REASON..=MAX_REASON).contains(&len) {
        Ok(reason.to_string())
    } else {
        Err(format!(
            "reason must be {MIN_REASON} to {MAX_REASON} characters"
        ))
    }
}

fn validate_expiry(secs: Option<u64>) -> Result<Option<i64>, String> {
    match secs {
        None => Ok(None),
        Some(s) if (MIN_EXPIRY_SECS..=MAX_EXPIRY_SECS).contains(&s) => Ok(Some(s as i64)),
        Some(_) => Err(format!(
            "expires_in_secs must be {MIN_EXPIRY_SECS} to {MAX_EXPIRY_SECS} (a minute to a week)"
        )),
    }
}

/// Every check that needs no database. `Err` is the message of the `400`.
pub(super) fn validate_pause(body: &PauseBody) -> Result<ValidPause, String> {
    let scope = scope_name(body.scope.trim())
        .ok_or_else(|| "scope must be one of: all, source_type, workspace".to_string())?;
    let target = validate_target(scope, body.target.as_deref().unwrap_or_default().trim())?;
    Ok(ValidPause {
        scope,
        target,
        reason: validate_reason(&body.reason)?,
        expires_in_secs: validate_expiry(body.expires_in_secs)?,
    })
}

fn invalid_pause(message: String) -> Response {
    error_body(StatusCode::BAD_REQUEST, "invalid_pause", Some(message))
}

#[derive(Debug, FromQueryResult)]
struct ExistsRow {
    found: bool,
}

/// A workspace pause must name a workspace that exists.
async fn require_workspace(db: &DatabaseConnection, target: &str) -> Result<(), Response> {
    let id = Uuid::parse_str(target).map_err(|_| invalid_pause("invalid workspace id".into()))?;
    let found = ExistsRow::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT EXISTS (SELECT 1 FROM workspaces WHERE id = $1) AS found",
        [id.into()],
    ))
    .one(db)
    .await
    .map_err(db_err)?
    .is_some_and(|r| r.found);
    if found {
        Ok(())
    } else {
        Err(invalid_pause(format!("workspace {id} does not exist")))
    }
}

fn is_unique_violation(err: &DbErr) -> bool {
    matches!(
        err.sql_err(),
        Some(sea_orm::SqlErr::UniqueConstraintViolation(_))
    )
}

/// Insert the pause, first sweeping an EXPIRED one on the same (scope, target) in the
/// same transaction so a lapsed pause never blocks a new one. A live one still does:
/// that is the unique violation the caller answers `already_paused`.
async fn insert_pause(
    db: &DatabaseConnection,
    id: Uuid,
    pause: &ValidPause,
    paused_by: &str,
) -> Result<(), DbErr> {
    let txn = db.begin().await?;
    txn.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "DELETE FROM agentic_queue_pauses \
         WHERE scope = $1 AND target = $2 AND expires_at IS NOT NULL AND expires_at <= now()",
        [pause.scope.into(), pause.target.clone().into()],
    ))
    .await?;
    txn.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "INSERT INTO agentic_queue_pauses (id, scope, target, reason, paused_by, expires_at) \
         VALUES ($1, $2, $3, $4, $5, \
                 CASE WHEN $6::bigint IS NULL THEN NULL \
                      ELSE now() + make_interval(secs => $6::bigint) END)",
        [
            id.into(),
            pause.scope.into(),
            pause.target.clone().into(),
            pause.reason.clone().into(),
            paused_by.into(),
            pause.expires_in_secs.into(),
        ],
    ))
    .await?;
    txn.commit().await
}

fn already_paused(pause: &ValidPause) -> Response {
    error_body(
        StatusCode::CONFLICT,
        "already_paused",
        Some(format!(
            "'{}' is already paused{}; resume it first to change the pause.",
            pause.scope,
            if pause.target.is_empty() {
                String::new()
            } else {
                format!(" for '{}'", pause.target)
            }
        )),
    )
}

pub async fn create_pause(
    scope: AdminScope,
    actor: RequestActor,
    Json(body): Json<PauseBody>,
) -> Result<Json<PauseDto>, Response> {
    deny_out_of_scope_fleet(&scope)?;
    let pause = validate_pause(&body).map_err(invalid_pause)?;
    let db = connect(&oxy_platform::ProcessPlatformDb).await?;
    if pause.scope == "workspace" {
        require_workspace(&db, &pause.target).await?;
    }
    let id = Uuid::new_v4();
    match insert_pause(&db, id, &pause, actor.label()).await {
        Ok(()) => {}
        Err(e) if is_unique_violation(&e) => return Err(already_paused(&pause)),
        Err(e) => return Err(db_err(e)),
    }

    let entry = AuditEntry::for_request(&actor, QUEUE_PAUSED)
        .target("queue_pause", id.to_string(), pause.scope)
        .reason(pause.reason.clone())
        .metadata(json!({
            "scope": pause.scope,
            "target": pause.target,
            "expires_in_secs": pause.expires_in_secs,
        }));
    record_best_effort(&db, entry).await;

    let dto = fetch_pause(&db, id).await.map_err(db_err)?;
    dto.map(Json).ok_or_else(|| {
        error_body(
            StatusCode::INTERNAL_SERVER_ERROR,
            "db_error",
            Some("the pause was written but could not be read back".into()),
        )
    })
}

// DELETE /pauses/{id}

#[derive(Debug, FromQueryResult)]
struct LiftedPause {
    scope: String,
    target: String,
    reason: String,
}

pub async fn delete_pause(
    scope: AdminScope,
    actor: RequestActor,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, Response> {
    deny_out_of_scope_fleet(&scope)?;
    let db = connect(&oxy_platform::ProcessPlatformDb).await?;
    let lifted = LiftedPause::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        format!(
            "DELETE FROM agentic_queue_pauses WHERE id = $1 AND scope NOT IN ({}) \
             RETURNING scope, target, reason",
            quoted(&APP_PAUSE_SCOPES)
        ),
        [id.into()],
    ))
    .one(&db)
    .await
    .map_err(db_err)?;
    let Some(lifted) = lifted else {
        return Err(not_lifted_here(&db, id).await);
    };

    let entry = AuditEntry::for_request(&actor, QUEUE_RESUMED)
        .target("queue_pause", id.to_string(), lifted.scope.clone())
        .metadata(json!({
            "scope": lifted.scope,
            "target": lifted.target,
            "reason": lifted.reason,
        }));
    record_best_effort(&db, entry).await;
    Ok(StatusCode::NO_CONTENT)
}

/// Why `DELETE` removed nothing: no such pause, or an app or org pause.
///
/// Those are lifted where they are set (the app's console, the
/// `pause_app_functions` flag). Deleting the copy here would let the held runs
/// be claimed before the reconcile writes it back, and admission, which still
/// refuses them, would fail each one: the loss the hold is for.
async fn not_lifted_here(db: &DatabaseConnection, id: Uuid) -> Response {
    let found = db
        .query_one_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "SELECT scope FROM agentic_queue_pauses WHERE id = $1",
            [id.into()],
        ))
        .await;
    match found {
        Ok(Some(_)) => error_body(
            StatusCode::CONFLICT,
            "pause_lifted_at_its_source",
            Some(
                "an app pause is resumed in the app's console, an org's by turning \
                 pause_app_functions off for it"
                    .into(),
            ),
        ),
        Ok(None) => error_body(StatusCode::NOT_FOUND, "pause_not_found", None),
        Err(e) => db_err(e),
    }
}

// POST /org-pauses/{org_id}/discard

/// The reason a run dropped here ends with.
pub const DISCARDED_FROM_ORG_PAUSE: &str = "discarded: queued while the org's functions were \
                                            paused (pause_app_functions), and dropped by staff";

#[derive(Debug, Serialize)]
pub struct DiscardResponse {
    /// The org's apps the switch holds now.
    pub apps: usize,
    /// The queued runs dropped.
    pub discarded: usize,
}

#[derive(Debug, FromQueryResult)]
struct HeldApp {
    target: String,
}

/// Drop the queued runs org `org_id`'s functions kill switch holds, in one
/// transaction: each held app's, through the queue's own discard
/// (`oxy_airconductor::crud::cancel_held_runs`, then the run ledger's end). `404 org_not_held` when the
/// queue holds none of the org's apps for it (the flag does not stop it, or the
/// reconcile has not caught up yet).
pub async fn discard_org_held(
    scope: AdminScope,
    actor: RequestActor,
    Path(org_id): Path<Uuid>,
) -> Result<Json<DiscardResponse>, Response> {
    deny_out_of_scope_fleet(&scope)?;
    let db = connect(&oxy_platform::ProcessPlatformDb).await?;
    let txn = db.begin().await.map_err(db_err)?;
    let held = org_held_apps(&txn, org_id).await?;
    if held.is_empty() {
        return Err(error_body(
            StatusCode::NOT_FOUND,
            "org_not_held",
            Some(
                "the queue holds none of this org's apps for pause_app_functions: the flag does \
                 not stop it, or the reconcile has not caught up yet (up to 10 s)"
                    .into(),
            ),
        ));
    }
    let reason = format!("{DISCARDED_FROM_ORG_PAUSE} ({})", actor.label());
    let discarded = discard_each(&txn, &held, &reason).await?;
    txn.commit().await.map_err(db_err)?;

    let entry = AuditEntry::for_request(&actor, super::internal_jobs_audit::ORG_HELD_DISCARDED)
        .org(org_id)
        .target("org", org_id.to_string(), "pause_app_functions")
        .metadata(json!({ "apps": held.len(), "discarded": discarded }));
    record_best_effort(&db, entry).await;
    Ok(Json(DiscardResponse {
        apps: held.len(),
        discarded,
    }))
}

/// The org's apps its switch holds, their pause rows locked for the
/// transaction: the reconcile's lift of one waits for the discard to commit,
/// so no run of it is released while the discard is choosing.
async fn org_held_apps(
    txn: &sea_orm::DatabaseTransaction,
    org_id: Uuid,
) -> Result<Vec<HeldApp>, Response> {
    use agentic_runtime::function_hold::ORG_SCOPE;
    HeldApp::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        format!(
            "SELECT p.target FROM agentic_queue_pauses p \
             JOIN apps a ON a.id::text = p.target \
             WHERE p.scope = '{ORG_SCOPE}' AND a.org_id = $1 \
               AND (p.expires_at IS NULL OR p.expires_at > now()) \
             ORDER BY p.target \
             FOR UPDATE OF p"
        ),
        [org_id.into()],
    ))
    .all(txn)
    .await
    .map_err(db_err)
}

/// Drop what the org switch holds of each app, ending each run with
/// `reason`: how many.
async fn discard_each(
    txn: &sea_orm::DatabaseTransaction,
    held: &[HeldApp],
    reason: &str,
) -> Result<usize, Response> {
    use agentic_runtime::function_hold::{ORG_SCOPE, end_discarded};
    let mut discarded = 0;
    for app in held {
        let dropped = oxy_airconductor::crud::cancel_held_runs(txn, ORG_SCOPE, &app.target)
            .await
            .map_err(db_err)?;
        end_discarded(txn, &dropped, reason).await.map_err(db_err)?;
        discarded += dropped.len();
    }
    Ok(discarded)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn body(scope: &str, target: Option<&str>, reason: &str, expires: Option<u64>) -> PauseBody {
        PauseBody {
            scope: scope.into(),
            target: target.map(str::to_string),
            reason: reason.into(),
            expires_in_secs: expires,
        }
    }

    #[test]
    fn an_all_pause_takes_no_target() {
        assert_eq!(
            validate_pause(&body("all", None, "  incident 42  ", None)),
            Ok(ValidPause {
                scope: "all",
                target: String::new(),
                reason: "incident 42".into(),
                expires_in_secs: None,
            })
        );
        // A blank target is no target.
        assert!(validate_pause(&body("all", Some("  "), "incident", None)).is_ok());
        assert!(validate_pause(&body("all", Some("compile"), "incident", None)).is_err());
    }

    #[test]
    fn an_unknown_scope_is_refused_and_the_message_lists_the_three() {
        let err = validate_pause(&body("org", None, "incident", None)).unwrap_err();
        assert!(err.contains("all, source_type, workspace"), "{err}");
        assert!(validate_pause(&body("", None, "incident", None)).is_err());
        assert!(validate_pause(&body("ALL", None, "incident", None)).is_err());
    }

    #[test]
    fn a_source_type_pause_needs_a_snake_case_target() {
        let ok = validate_pause(&body("source_type", Some("analytics_2"), "incident", None));
        assert_eq!(ok.unwrap().target, "analytics_2");
        for bad in [None, Some(""), Some("Analytics"), Some("a-b"), Some("a b")] {
            assert!(
                validate_pause(&body("source_type", bad, "incident", None)).is_err(),
                "{bad:?}"
            );
        }
        let longest = "a".repeat(64);
        assert!(validate_pause(&body("source_type", Some(&longest), "incident", None)).is_ok());
        let too_long = "a".repeat(65);
        assert!(validate_pause(&body("source_type", Some(&too_long), "incident", None)).is_err());
    }

    #[test]
    fn a_workspace_pause_needs_a_uuid_and_normalises_it() {
        let id = Uuid::new_v4();
        let upper = id.to_string().to_uppercase();
        let ok = validate_pause(&body("workspace", Some(&upper), "incident", None)).unwrap();
        assert_eq!(ok.target, id.to_string());
        assert!(validate_pause(&body("workspace", Some("not-a-uuid"), "incident", None)).is_err());
        assert!(validate_pause(&body("workspace", None, "incident", None)).is_err());
    }

    #[test]
    fn the_reason_is_trimmed_and_bounded() {
        assert!(validate_pause(&body("all", None, "ab", None)).is_err());
        assert!(validate_pause(&body("all", None, "  ab  ", None)).is_err());
        assert!(validate_pause(&body("all", None, "abc", None)).is_ok());
        assert!(validate_pause(&body("all", None, &"x".repeat(500), None)).is_ok());
        assert!(validate_pause(&body("all", None, &"x".repeat(501), None)).is_err());
    }

    #[test]
    fn the_expiry_is_a_minute_to_a_week() {
        for (secs, ok) in [
            (59, false),
            (60, true),
            (3_600, true),
            (604_800, true),
            (604_801, false),
        ] {
            assert_eq!(
                validate_pause(&body("all", None, "incident", Some(secs))).is_ok(),
                ok,
                "{secs}"
            );
        }
        let kept = validate_pause(&body("all", None, "incident", Some(120))).unwrap();
        assert_eq!(kept.expires_in_secs, Some(120));
    }
}
