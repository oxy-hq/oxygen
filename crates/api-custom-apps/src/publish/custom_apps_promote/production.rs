//! **The one function that moves production's pointer** (environments design
//! §5.5a, rulings 3 and 4). Every writer goes through it: `oxyc promote` and
//! `oxyc rollback`, the console's *Make Live* (`custom_apps_console_moves::publish_one`,
//! which the partner console and batch publish call too), the console's
//! rollback (`rollback_app`), *promote latest*, and a promoting publish
//! (`custom_apps_publish::set_pointers`, through [`move_locked`] after it has
//! recorded its own staging event in the same transaction).
//!
//! In order:
//!
//! 1. **Admit, unlocked** — so nothing is applied for a build that cannot go
//!    live: a build a sandbox agent token published is `409
//!    draft_published_by_agent`; one staging never served is
//!    `staging_never_served` (invariant 1: *production only ever serves a
//!    build staging has served*, its evidence any `staging` event for the
//!    build); one whose validation is not `passed` is
//!    `validation_not_passed`; a promote by the build's own publisher, while
//!    the app requires a second person, is `same_person_promote` — and so is
//!    their rollback to a build production never served (`second_person`).
//!    Where the org's `promote_checks_gate` flag is on, a promote the checks
//!    the app requires hold is `checks_not_passed`, `checks_running` or
//!    `changes_not_seen` unless the move carries an accepted override
//!    (`checks_gate`, `checks_override`); a rollback to a build production
//!    served before is exempt.
//!    Then the event gate ([`event_gate`], the `EventGate` port), once per
//!    move: a promote that breaks a production listener is `409
//!    event_listeners_broken` unless `break_listeners`; a rollback only warns.
//! 2. **Migrations, before the pointer** — the build's pending OLTP files,
//!    then its Airhouse files, re-read from the stored bundle and applied
//!    through `apply_on_promote` / `apply_airhouse_on_promote` unchanged,
//!    with change capture installed between the two on the tables the build
//!    declares under `oltpChanges` (`oltp_changes::install`). A failure leaves
//!    the pointer where it was and is answered with the migration's own
//!    status. A file already applied is a no-op, so a rollback to a build
//!    whose files all ran applies nothing; nothing is ever reversed.
//! 3. **Move, under the app's row lock** — in one transaction holding
//!    `apps` `FOR UPDATE`, everything in 1 is asked again of the database as
//!    it is now — and, for a promote, the app's four-eyes rule
//!    (`second_person`), read from the locked row — then production's pointer
//!    moves (`custom_apps_environments::record_move`, the one writer of it)
//!    with the app's `published_at` and promotion stamps.
//! 4. **After the commit**, where the app's org has the `promote_checks_gate`
//!    flag on and the app checks production: a production attempt of the
//!    build's checks is queued (`custom_apps_build_checks::queue`), for every
//!    move to another build, a rollback included. A promoting publish, which
//!    moves through [`move_locked`], queues its own once it has committed.

use chrono::Utc;
use entity::{app_builds, apps};
use oxy_custom_apps::manifest::oltp_changes_from_manifest;
use oxy_surface_core::custom_app_environment::AppEnvironment;
use sea_orm::{
    ActiveModelTrait, ActiveValue, ConnectionTrait, DatabaseConnection, EntityTrait, QuerySelect,
    TransactionTrait,
};
use serde::Serialize;
use uuid::Uuid;

use super::audit::{MoveAudit, MoveRow, promoted_entry, published_entry};
use super::blockers::{Act, staging_never_served, validation_not_passed};
use super::checks_gate::{self, Checks};
use super::checks_override::{self, AcceptedOverride, ChecksAsk};
use super::error::PromoteError;
use super::second_person;
use super::target::BuildRef;
use crate::custom_apps_agent_built::AgentBuilt;
use crate::custom_apps_build_history as history;
use oxy_custom_apps::app_migrations::oltp_install::InstallSummary;
use oxy_custom_apps::app_migrations::types::MigrationError;
use oxy_custom_apps::build_checks::queue as build_checks;
use oxy_custom_apps::build_state::{BuildState, PromoteRefusal};
use oxy_custom_apps::cache as custom_apps_cache;
use oxy_custom_apps::declared_migrations::declared_in_build;
use oxy_custom_apps::environments::{self as custom_apps_environments, EnvAction};
use oxy_custom_apps::publisher::{GateScope, PromotedBuild, Publisher};

/// The read plane's `source` for an invalidation a migration sends.
pub(crate) const MIGRATION_SOURCE: &str = "migration";

/// One move of production's pointer.
#[derive(Debug, Clone)]
pub struct ProductionMove {
    pub app_id: Uuid,
    /// The build production moves to: an `app_builds.id` (`.into()`), or the
    /// draft / newest build, resolved under the row lock (`target`).
    pub build: BuildRef,
    /// `Promote` or `Rollback`: what the `production` event records.
    pub action: EnvAction,
    pub actor: Option<Uuid>,
    /// The machine identity moving production, beside `actor`: a trusted
    /// publisher's workflow or a CI token's name, as `app_builds.published_via`
    /// records one. With `actor`, what the four-eyes rule compares against
    /// the build's publisher (`second_person`).
    pub actor_via: Option<String>,
    /// `Some(b)`: refuse `409 target_moved` unless production still serves
    /// `b` (`None` inside: serves nothing) when the row is locked.
    pub expect_current: Option<Option<Uuid>>,
    /// Refuse `409 already_serving` for the build production already serves.
    /// Off for the console's *Make Live*, whose "Re-publish" re-stamps the
    /// live build.
    pub refuse_same: bool,
    /// `--break-listeners`, as the request sent it: a [`EnvAction::Promote`]
    /// through [`move_production_audited`] goes ahead over the production
    /// event listeners its build breaks (`app_events::gate`), reported in
    /// [`Moved::broken_listeners`] for the caller to audit. A rollback is never
    /// refused, so ignores it. Only that function reads it: [`move_locked`]'s
    /// callers (the promoting publish, the seed) gate with [`event_gate`]
    /// themselves before they apply anything, and leave it `false`.
    pub break_listeners: bool,
    /// How the promote checks gate applies ([`admissible`]): held by it (the
    /// default), or carrying a request's accepted override
    /// (`checks_override::ask`), which the move audits.
    pub checks: ChecksAsk,
}

/// The files a production move applied, per store.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize)]
pub struct MigrationsApplied {
    pub oltp: Vec<String>,
    pub airhouse: Vec<String>,
}

/// A move that happened: the app row as it now is, and what it applied.
#[derive(Debug)]
pub struct Moved {
    pub app: apps::Model,
    pub applied: MigrationsApplied,
    /// Listener problems that did not stop the move (other environments', a
    /// rollback's, an override's).
    pub warnings: Vec<String>,
    /// The production listeners this move broke because `break_listeners` said to.
    pub broken_listeners: Vec<String>,
    /// What could not be done after the move, which stands: production's own
    /// check of the build was not queued
    /// (`custom_apps_build_checks::queue::after_production_move`).
    pub after: Vec<String>,
}

/// How many times a move starts over for a build its name came to mean
/// something else while it admitted and migrated the previous one.
const MAX_RESOLVES: usize = 3;

/// Admit, migrate, then move under the row lock (module docs). Drops the
/// serve path's resolution cache once committed.
///
/// A move aimed at the draft or the newest build ([`BuildRef`]) names it again
/// under the lock. When that is not the build it admitted — a draft publish
/// landed meanwhile — the transaction is dropped and the move starts over, so
/// the newer build is admitted and migrated like any other and wins.
pub async fn move_production(
    db: &DatabaseConnection,
    publisher: &Publisher,
    mv: &ProductionMove,
) -> Result<Moved, PromoteError> {
    move_production_audited(db, publisher, mv, None).await
}

/// [`move_production`] that also writes `audit`'s row (`audit`) in the move's
/// transaction: a refused move leaves no row, and a row that cannot be
/// written leaves no move. `publisher` runs the steps around the move: the
/// OLTP store's change capture and the catalog installs' migrations.
pub async fn move_production_audited(
    db: &DatabaseConnection,
    publisher: &Publisher,
    mv: &ProductionMove,
    audit: Option<&MoveAudit<'_>>,
) -> Result<Moved, PromoteError> {
    let mut last = None;
    for _ in 0..MAX_RESOLVES {
        let app = apps::Entity::find_by_id(mv.app_id)
            .one(db)
            .await
            .map_err(|e| PromoteError::internal("load the app", e))?
            .ok_or(PromoteError::AppNotFound)?;
        let build = mv.build.resolve(db, &app).await?;
        unlocked_checks(db, &app, &build, mv).await?;
        // Last of the unlocked checks: the one refusal `break_listeners`
        // overrides, still before any migration applies.
        let (warnings, broken_listeners) =
            event_gate((db, publisher), &app, &build, mv.action, mv.break_listeners).await?;
        let applied = apply_migrations((db, publisher), &app, &build).await?;
        let txn = db
            .begin()
            .await
            .map_err(|e| PromoteError::internal("begin the move", e))?;
        let row = lock_app(&txn, mv.app_id).await?;
        let named = mv.build.resolve(&txn, &row).await?;
        if named.id != build.id {
            last = Some((build.id, named.id));
            continue;
        }
        let (app, previous) = move_resolved(&txn, row, mv, named, audit).await?;
        txn.commit()
            .await
            .map_err(|e| PromoteError::internal("commit the move", e))?;
        custom_apps_cache::invalidate_app_resolution_cache();
        // A pointer move drops every cached function result of the project
        // (read plane, rule 11), now that the move is committed.
        publisher
            .announce_project_wide(app.project_id, mv.action.as_str())
            .await;
        // Production serves the build now: where the app's org holds promotes
        // on its checks, production is checked too (never awaited).
        let after = check_production(db, &app, &build, previous).await;
        return Ok(Moved {
            app,
            applied,
            warnings,
            broken_listeners,
            after,
        });
    }
    let (expected, actual) = last.unwrap_or_default();
    Err(mv.build.moved(expected, actual))
}

/// The checks a move asks before it locks anything: production's pointer, the build's
/// admissibility, the second person, and the decision levers it would own.
async fn unlocked_checks(
    db: &DatabaseConnection,
    app: &apps::Model,
    build: &app_builds::Model,
    mv: &ProductionMove,
) -> Result<(), PromoteError> {
    let previous = check_pointer(db, app, build, mv).await?;
    admissible(db, app, build, mv, previous).await?;
    second_person::refuse_same_person(db, app, build, mv, previous).await?;
    super::levers::lever_clash(db, app, build, &AppEnvironment::Production).await
}

/// Queue production's check of `build`, which it now serves
/// (`oxy_custom_apps::build_checks::queue::after_production_move`), boxed as
/// that function hands it back so the mover's frame holds a pointer.
fn check_production<'a>(
    db: &'a DatabaseConnection,
    app: &'a entity::apps::Model,
    build: &'a entity::app_builds::Model,
    previous: Option<Uuid>,
) -> futures::future::BoxFuture<'a, Vec<String>> {
    let by = crate::publish::build_checks_producer();
    build_checks::after_production_move(db, by, app, build, previous)
}

/// The one gate every production move passes (`app_events::gate`), before
/// anything is migrated, locked or moved: a promote that breaks a production
/// listener is refused unless `break_listeners`; a rollback only warns.
/// Answers the warnings, and the listeners broken on purpose.
/// [`move_production_audited`] runs it; [`move_locked`] is crate-private and
/// its two callers (the promoting publish, before its migrations, and the
/// seed) run it themselves, so each move is checked once.
pub(crate) async fn event_gate(
    (db, publisher): (&DatabaseConnection, &Publisher),
    app: &apps::Model,
    build: &app_builds::Model,
    action: EnvAction,
    break_listeners: bool,
) -> Result<(Vec<String>, Vec<String>), PromoteError> {
    let scope = match action {
        EnvAction::Rollback => GateScope::Rollback,
        _ => GateScope::Ship { break_listeners },
    };
    let report = publisher
        .event_gate
        .check(db, app, build, scope)
        .await
        .map_err(|e| PromoteError::internal("check the event listeners", e))?;
    let mut warnings = report.warnings;
    if report.refusals.is_empty() {
        return Ok((warnings, Vec::new()));
    }
    if !break_listeners {
        return Err(PromoteError::EventListenersBroken(report.refusals));
    }
    warnings.extend(report.refusals.iter().cloned());
    Ok((warnings, report.refusals))
}

/// The app's row, held `FOR UPDATE` until the caller's transaction ends.
pub async fn lock_app<C: ConnectionTrait>(
    conn: &C,
    app_id: Uuid,
) -> Result<apps::Model, PromoteError> {
    apps::Entity::find_by_id(app_id)
        .lock_exclusive()
        .one(conn)
        .await
        .map_err(|e| PromoteError::internal("lock the app", e))?
        .ok_or(PromoteError::AppNotFound)
}

/// Step 3 alone, in the caller's transaction with `row` already locked
/// ([`lock_app`]): ask everything again, then move. A promoting publish calls
/// this after recording its own staging event in the same transaction, which
/// is the evidence invariant 1 then finds.
pub(crate) async fn move_locked<C: ConnectionTrait>(
    conn: &C,
    row: apps::Model,
    mv: &ProductionMove,
) -> Result<apps::Model, PromoteError> {
    let build = mv.build.resolve(conn, &row).await?;
    // Boxed: a promoting publish polls this inside the whole publish pipeline's future,
    // and inline it pushes that future past a test thread's stack.
    let (app, _) = Box::pin(move_resolved(conn, row, mv, build, None)).await?;
    Ok(app)
}

/// [`move_locked`] once the locked `row` has named its `build`. Answers the
/// app's row as it now is, and the build production served before the move.
async fn move_resolved<C: ConnectionTrait>(
    conn: &C,
    row: apps::Model,
    mv: &ProductionMove,
    build: app_builds::Model,
    audit: Option<&MoveAudit<'_>>,
) -> Result<(apps::Model, Option<Uuid>), PromoteError> {
    let previous = check_pointer(conn, &row, &build, mv).await?;
    let overridden = admissible(conn, &row, &build, mv, previous).await?;
    super::levers::refuse_lever_clash(conn, &row, &build, &AppEnvironment::Production).await?;
    second_person::refuse_same_person(conn, &row, &build, mv, previous).await?;
    let now = Utc::now().fixed_offset();
    let mut active: apps::ActiveModel = row.into();
    active.published_at = ActiveValue::Set(Some(now));
    active.last_promoted_by = ActiveValue::Set(mv.actor);
    active.last_promoted_at = ActiveValue::Set(Some(now));
    active.updated_at = ActiveValue::Set(now);
    let updated = active
        .update(conn)
        .await
        .map_err(|e| PromoteError::internal("move production's pointer", e))?;
    custom_apps_environments::record_move(
        conn,
        mv.app_id,
        &AppEnvironment::Production,
        Some(build.id),
        mv.action,
        mv.actor,
    )
    .await
    .map_err(|e| PromoteError::internal("record production's event", e))?;
    if let Some(audit) = audit {
        let entry = match audit.row {
            MoveRow::Published => published_entry(audit.actor, &updated),
            MoveRow::Promoted => promoted_entry(
                audit.actor,
                Act::Promote,
                (&updated, &AppEnvironment::Production),
                None,
                (build.id, previous),
                &[],
            ),
        };
        oxy_surface_core::audit::record_in_txn(conn, entry)
            .await
            .map_err(|e| PromoteError::internal("record the audit row", e))?;
    }
    // An override that cleared a check blocker is recorded with the move.
    if let Some((accepted, checks)) = overridden {
        let entry = checks_override::entry(&accepted, &updated, &build, &checks);
        oxy_surface_core::audit::record_in_txn(conn, entry)
            .await
            .map_err(|e| PromoteError::internal("record the override", e))?;
    }
    Ok((updated, previous))
}

/// The build `build_pk` of `app_id`; another app's build is no build of this one.
pub async fn load_build<C: ConnectionTrait>(
    conn: &C,
    app_id: Uuid,
    build_pk: Uuid,
) -> Result<app_builds::Model, PromoteError> {
    app_builds::Entity::find_by_id(build_pk)
        .one(conn)
        .await
        .map_err(|e| PromoteError::internal("load the build", e))?
        .filter(|build| build.app_id == app_id)
        .ok_or_else(|| PromoteError::BuildNotFound(build_pk.to_string()))
}

/// `target_moved` and `already_serving`, against the pointer production's row
/// holds as `conn` sees it: for a move's final answer, `conn` is the
/// transaction holding `row` locked. Answers that pointer: the build
/// production serves before the move.
async fn check_pointer<C: ConnectionTrait>(
    conn: &C,
    row: &apps::Model,
    build: &app_builds::Model,
    mv: &ProductionMove,
) -> Result<Option<Uuid>, PromoteError> {
    let current = custom_apps_environments::pointer(conn, row.id, &AppEnvironment::Production)
        .await
        .map_err(|e| PromoteError::internal("read production's pointer", e))?;
    if let Some(expected) = mv.expect_current
        && expected != current
    {
        return Err(PromoteError::TargetMoved {
            environment: AppEnvironment::Production.name(),
            expected: describe(expected),
            actual: describe(current),
        });
    }
    if mv.refuse_same && current == Some(build.id) {
        return Err(PromoteError::AlreadyServing {
            environment: AppEnvironment::Production.name(),
            build: build.build_id.clone(),
        });
    }
    Ok(current)
}

/// A pointer, for a sentence: its build id, or `nothing`.
pub fn describe(pointer: Option<Uuid>) -> String {
    pointer.map_or_else(|| "nothing".to_string(), |b| b.to_string())
}

/// May `mv` make production serve `build`: not a build a sandbox agent token
/// published, and — every blocker it fails, listed — one staging has served
/// whose validation passed and, where the promote checks gate is on, whose
/// required checks do not hold the move (`checks_gate::at_move`; `previous`
/// is what production serves before it). Answers the override that cleared
/// the checks, for the move's audit row.
pub async fn admissible<C: ConnectionTrait>(
    conn: &C,
    row: &apps::Model,
    build: &app_builds::Model,
    mv: &ProductionMove,
    previous: Option<Uuid>,
) -> Result<Option<(AcceptedOverride, Checks)>, PromoteError> {
    let unvalidated = match BuildState::of(build).promotable() {
        Ok(()) => None,
        Err(PromoteRefusal::AgentBuilt { token_id }) => {
            return Err(agent_built_refusal(conn, build, token_id).await);
        }
        Err(PromoteRefusal::ValidationNotPassed { status }) => Some(status),
    };
    let mut blockers = Vec::new();
    let staging = AppEnvironment::Staging;
    let served = history::has_served(conn, build.app_id, &staging, build.id)
        .await
        .map_err(|e| PromoteError::internal("read staging's history", e))?;
    if !served {
        blockers.push(staging_never_served(&build.build_id));
    }
    if let Some(status) = unvalidated {
        blockers.push(validation_not_passed(&build.build_id, &status));
    }
    let gate = checks_gate::at_move(conn, row, build, mv, previous).await?;
    blockers.extend(gate.blockers);
    if blockers.is_empty() {
        Ok(gate.overridden)
    } else {
        Err(PromoteError::Blocked(blockers))
    }
}

/// `409 draft_published_by_agent` when a sandbox agent token published
/// `build` — the refusal every promote path makes before it plans or moves.
pub async fn refuse_agent_built<C: ConnectionTrait>(
    conn: &C,
    build: &app_builds::Model,
) -> Result<(), PromoteError> {
    match BuildState::of(build).provenance.check() {
        Err(PromoteRefusal::AgentBuilt { token_id }) => {
            Err(agent_built_refusal(conn, build, token_id).await)
        }
        _ => Ok(()),
    }
}

/// The refusal for a build `token_id` published, with the token's name, its
/// minter and where the build went.
async fn agent_built_refusal<C: ConnectionTrait>(
    conn: &C,
    build: &app_builds::Model,
    token_id: Uuid,
) -> PromoteError {
    match AgentBuilt::describe(conn, build, token_id).await {
        Ok(built) => built.into(),
        Err(e) => PromoteError::internal("read the build's publisher", e),
    }
}

/// Step 2: the build's pending files, OLTP then Airhouse, applied to
/// production before the pointer moves, and change capture installed on the
/// tables it declares between the two.
async fn apply_migrations(
    (db, publisher): (&DatabaseConnection, &Publisher),
    app: &apps::Model,
    build: &app_builds::Model,
) -> Result<MigrationsApplied, PromoteError> {
    let result = apply_files((db, publisher), app, build).await;
    // The data's shape changed: every cached function result of the project
    // may now be wrong (read plane, rule 11). A failure may follow files that
    // applied and are never rolled back, so it announces too.
    let applied_nothing = matches!(&result, Ok(m) if m.oltp.is_empty() && m.airhouse.is_empty());
    if !applied_nothing {
        publisher
            .announce_project_wide(app.project_id, MIGRATION_SOURCE)
            .await;
    }
    result
}

/// [`apply_migrations`]' steps.
async fn apply_files(
    (db, publisher): (&DatabaseConnection, &Publisher),
    app: &apps::Model,
    build: &app_builds::Model,
) -> Result<MigrationsApplied, PromoteError> {
    let declared = declared_in_build(build, &app.slug).await?;
    let promoted = PromotedBuild {
        app_id: app.id,
        app_slug: &app.slug,
        org_id: app.org_id,
        workspace_id: app.project_id,
        build_pk: build.id,
    };
    let oltp = publisher
        .migrations
        .apply_oltp(
            db,
            promoted,
            &declared.oltp,
            oxy_custom_apps_data::oltp_changes::signs(build.manifest_json.as_ref()),
        )
        .await?;
    let captured = install_capture((db, publisher), app, build).await?;
    publisher
        .migrations
        .nudge_after_install(
            db,
            app.org_id,
            oxy_custom_apps_data::oltp_changes::signs(build.manifest_json.as_ref()),
        )
        .await;
    let airhouse = publisher
        .migrations
        .apply_airhouse(db, promoted, &declared.airhouse)
        .await?;
    for summary in [oltp.summary(), captured.summary(), airhouse.summary()] {
        if !summary.is_empty() {
            tracing::info!(app_id = %app.id, build = %build.build_id, "promote: {summary}");
        }
    }
    // A listed catalog app's installs, each in its own org (`install`).
    publisher.oltp.migrate_installs(db, app.id, build.id).await;
    Ok(MigrationsApplied {
        oltp: oltp.applied,
        airhouse: airhouse.applied,
    })
}

/// Change capture on the tables the stored build declares under
/// `oltpChanges`, read from its manifest strictly, as the publish that stored
/// it read it (`oltp_changes::install`). A refusal is answered as a
/// migration's: the author's `422`, a retryable `409`.
async fn install_capture(
    (db, publisher): (&DatabaseConnection, &Publisher),
    app: &apps::Model,
    build: &app_builds::Model,
) -> Result<InstallSummary, PromoteError> {
    let declared = build
        .manifest_json
        .as_ref()
        .map(oltp_changes_from_manifest)
        .transpose()
        .map_err(|e| MigrationError::BadManifest(e.to_string()))?
        .flatten();
    publisher
        .oltp
        .install_on_promote(db, app.org_id, &app.slug, declared.as_ref())
        .await
        .map_err(|e| PromoteError::Migration(e.into()))
}
