//! The lake's half of correctness rule 14: a write to the workspace's
//! Airhouse that no function made (a pipeline, a rollup, a person's SQL)
//! reaches the result caches within one sweep
//! (`internal-docs/custom-app-function-read-plane.md`, "Fan-out").
//!
//! A fleet job ([`SWEEP_JOB`], every [`SWEEP_EVERY`]): one process per
//! interval reads, for each project whose production or staging build has a
//! `reactive` function in an org the `fn_read_plane` flag serves, which tables
//! the lake's snapshots changed since the last one announced, and sends one
//! `Scope::Lake` invalidation naming them. An org with the flag off is never
//! read.
//!
//! - **Per table, never per snapshot id.** The platform writes the lake too —
//!   the usage drain appends to `oxy_custom_app_usage`, the event log mirror to
//!   `oxy_event_log` — so a new snapshot id alone says nothing about an app's
//!   tables. Those are dropped, and a range that changed nothing else sends
//!   nothing.
//! - **Stateless across instances.** `since` is the newest snapshot this
//!   process's sweep announced for the project when that was under [`LOOKBACK`] ago,
//!   else the newest snapshot taken [`LOOKBACK`] before now. The claim moves
//!   between processes, so a range can be announced twice; announcing more
//!   only drops more, while a range announced by nobody (no process claimed
//!   for longer than [`LOOKBACK`]) waits out the function's `maxAgeSeconds`.
//! - **When the tables cannot be listed** (the range's snapshots expired, the
//!   catalog went back), the invalidation says so (`changed: None`): every
//!   lake relation of the project.

use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use futures::StreamExt;
use oxy_custom_apps::planes::read_plane_notify::read_plane_on;
use oxy_shared::feature_flags::FeatureFlags;
use oxy_shared::read_plane::{
    INVALIDATION_VERSION, Invalidation, Plane, RelationInvalidator, RelationKey, Scope,
};
use sea_orm::{ConnectionTrait, DatabaseBackend, DatabaseConnection, DbErr, Statement};
use sentry::SentryFutureExt;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use oxy_custom_apps_data::events::table_reader::{ReadError, TableReader};

/// The fleet job's name in `fleet_job_claims`.
pub const SWEEP_JOB: &str = "custom_app_read_plane_lake_sweep";
/// How often one process of the fleet sweeps.
pub const SWEEP_EVERY: Duration = Duration::from_secs(15);
/// How far back a sweep reads when this process announced nothing for the
/// project lately: two intervals, so one missed claim loses nothing.
pub const LOOKBACK: Duration = Duration::from_secs(30);
/// The invalidation's `source`.
pub const SOURCE: &str = "lake_sweep";

/// A lake relation's home (`RelationKey::home`), for every writer that
/// names one.
pub const LAKE_HOME: &str = "lake";
/// Projects swept at once.
const PARALLEL: usize = 8;

/// The projects whose production or staging build has a `reactive` function,
/// each with its org, joined on the build alone (a catalog install serves
/// another app's build). `reactive` is an object or absent: the host reads any
/// other value as absent.
const REACTIVE_PROJECTS: &str = "SELECT DISTINCT a.project_id, a.org_id FROM app_environments e \
     JOIN app_functions f ON f.build_id = e.build_id \
     JOIN apps a ON a.id = e.app_id \
     WHERE e.kind IN ('production', 'staging') AND e.deleting_at IS NULL \
       AND jsonb_typeof(f.manifest_json -> 'reactive') = 'object'";

/// Start the sweep: claimed per interval, so the fleet sweeps once. It has
/// no request hub; it reads apps' lake tables, so it gets one tagged as a
/// custom-app surface and Sentry's custom-app filter applies to it. `flags`
/// is asked per org on every pass, and so is `reader` (the process's table
/// reader, `app_events::table_watch::reader::reader`, which `oxy-server` hands
/// in since custom-apps split C5-prep, so a test's installed reader is read as
/// before).
pub fn spawn_sweep(
    db: DatabaseConnection,
    shutdown: CancellationToken,
    invalidator: Arc<dyn RelationInvalidator>,
    flags: &'static dyn FeatureFlags,
    reader: fn() -> Arc<dyn TableReader>,
) {
    let pass_db = db.clone();
    let announced = Arc::new(Announced::default());
    let sweep = oxy_host_dispatch::fleet_claim::run_claimed(
        db,
        SWEEP_JOB,
        SWEEP_EVERY,
        shutdown.cancelled_owned(),
        move || {
            let db = pass_db.clone();
            let (invalidator, announced) = (invalidator.clone(), announced.clone());
            async move {
                let pass = sweep_once(&db, flags, invalidator.as_ref(), &announced, reader());
                if let Err(e) = pass.await {
                    tracing::warn!(error = %e, "read plane: the lake sweep failed");
                }
            }
        },
    );
    tokio::spawn(sweep.bind_hub(oxy_telemetry::sentry_filter::custom_app_hub()));
}

/// One sweep of every project with a `reactive` function in an org the read
/// plane is on for, through `reader`, this process's table reader. Answers how
/// many invalidations it sent.
pub async fn sweep_once(
    db: &DatabaseConnection,
    flags: &dyn FeatureFlags,
    invalidator: &dyn RelationInvalidator,
    announced: &Announced,
    reader: Arc<dyn TableReader>,
) -> Result<usize, DbErr> {
    let projects = reactive_projects(db, flags).await?;
    let now = Utc::now();
    let sent = futures::stream::iter(projects)
        .map(|project_id| {
            let reader = reader.clone();
            async move { sweep_one(reader.as_ref(), invalidator, announced, project_id, now).await }
        })
        .buffer_unordered(PARALLEL)
        .filter(|sent| std::future::ready(*sent))
        .count()
        .await;
    Ok(sent)
}

/// The projects [`REACTIVE_PROJECTS`] names whose org the `fn_read_plane`
/// flag serves.
pub async fn reactive_projects(
    db: &impl ConnectionTrait,
    flags: &dyn FeatureFlags,
) -> Result<Vec<Uuid>, DbErr> {
    let rows = db
        .query_all_raw(Statement::from_string(
            DatabaseBackend::Postgres,
            REACTIVE_PROJECTS,
        ))
        .await?;
    let mut projects = Vec::new();
    for row in &rows {
        let (project_id, org_id): (Uuid, Uuid) =
            (row.try_get("", "project_id")?, row.try_get("", "org_id")?);
        if read_plane_on(flags, org_id) {
            projects.push(project_id);
        }
    }
    Ok(projects)
}

/// Sweep one project within one interval, remember how far it got, and send
/// what it found. Whether it sent.
async fn sweep_one(
    reader: &dyn TableReader,
    invalidator: &dyn RelationInvalidator,
    announced: &Announced,
    project_id: Uuid,
    now: DateTime<Utc>,
) -> bool {
    let last = announced.last(project_id, Instant::now());
    let swept = tokio::time::timeout(SWEEP_EVERY, sweep_project(reader, project_id, last, now));
    match swept.await {
        Ok(Ok(swept)) => {
            announced.remember(project_id, swept.newest, Instant::now());
            let Some(invalidation) = swept.invalidation else {
                return false;
            };
            invalidator.invalidate(invalidation).await;
            true
        }
        Ok(Err(ReadError::NotConfigured)) => false,
        Ok(Err(e)) => {
            tracing::warn!(%project_id, error = %e, "read plane: a project's lake sweep failed");
            false
        }
        Err(_) => {
            tracing::warn!(%project_id, "read plane: a project's lake sweep timed out");
            false
        }
    }
}

/// What a project's sweep found: the newest snapshot it read up to, and the
/// invalidation to send, if any.
#[derive(Debug, PartialEq)]
pub struct Swept {
    pub newest: i64,
    pub invalidation: Option<Invalidation>,
}

/// One project: the snapshots after `last` (or after the newest one taken
/// [`LOOKBACK`] before `now`), and the app tables they changed.
pub async fn sweep_project(
    reader: &dyn TableReader,
    project_id: Uuid,
    last: Option<i64>,
    now: DateTime<Utc>,
) -> Result<Swept, ReadError> {
    let range = reader.snapshots(project_id).await?;
    let floor = range.oldest - 1;
    let since = match last {
        Some(last) => last,
        None => {
            let back =
                now - chrono::TimeDelta::from_std(LOOKBACK).unwrap_or(chrono::TimeDelta::zero());
            reader.snapshot_at(project_id, back).await?.unwrap_or(floor)
        }
    };
    if since == range.newest {
        return Ok(Swept {
            newest: range.newest,
            invalidation: None,
        });
    }
    // Behind the oldest snapshot kept, or ahead of the newest (the catalog went
    // back): what changed in between cannot be read.
    let changed = if since < floor || since > range.newest {
        None
    } else {
        match reader.changed_tables(project_id, since, range.newest).await {
            Ok(tables) => Some(app_tables(tables)),
            Err(ReadError::SnapshotGone(_)) => None,
            Err(e) => return Err(e),
        }
    };
    let invalidation = match changed {
        Some(keys) if keys.is_empty() => None,
        changed => Some(Invalidation {
            v: INVALIDATION_VERSION,
            project_id,
            source: SOURCE.to_string(),
            scope: Scope::Lake {
                since: since.min(range.newest),
                newest: range.newest,
                changed,
            },
        }),
    };
    Ok(Swept {
        newest: range.newest,
        invalidation,
    })
}

/// The changed tables an app may have read, as lake relations: every table
/// but the ones only the platform writes.
fn app_tables(tables: Vec<(String, String)>) -> Vec<RelationKey> {
    let keys: BTreeSet<RelationKey> = tables
        .iter()
        .filter(|(schema, table)| !platform_table(schema, table))
        .map(|(schema, table)| RelationKey::new(Plane::Lake, LAKE_HOME, Some(schema), Some(table)))
        .collect();
    keys.into_iter().collect()
}

/// A table the platform writes and no app does: the usage drain's, in
/// whichever schema the workspace's default is, and the event log mirror's.
fn platform_table(schema: &str, table: &str) -> bool {
    table.eq_ignore_ascii_case(oxy_custom_apps::usage_airhouse::TABLE)
        || schema.eq_ignore_ascii_case(oxy_custom_apps_data::events::LOG_COPY_SCHEMA)
}

/// The newest snapshot a process's sweep announced per project, and when:
/// owned by the sweep [`spawn_sweep`] starts, and handed to each pass.
#[derive(Default)]
pub struct Announced(Mutex<HashMap<Uuid, (i64, Instant)>>);

impl Announced {
    /// What this sweep last read the project up to, if under [`LOOKBACK`] ago.
    fn last(&self, project_id: Uuid, now: Instant) -> Option<i64> {
        let map = self.0.lock().unwrap_or_else(|p| p.into_inner());
        map.get(&project_id)
            .filter(|(_, at)| now.saturating_duration_since(*at) < LOOKBACK)
            .map(|(newest, _)| *newest)
    }

    fn remember(&self, project_id: Uuid, newest: i64, now: Instant) {
        let mut map = self.0.lock().unwrap_or_else(|p| p.into_inner());
        map.insert(project_id, (newest, now));
    }
}

#[cfg(test)]
#[path = "lake_sweep_tests.rs"]
mod tests;
