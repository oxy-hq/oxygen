//! The demo fixture: `pulse-demo` ("Pulse (demo fixture)"), a custom app with
//! Oxy Functions and a seven-day release history, in the Local org's demo
//! workspace. `oxy dev seed --fixtures` builds it; `just up` passes the flag. It
//! feeds the console's release timeline, Issues and function views with data
//! a fresh dev box otherwise lacks (`oxy-starter` has no functions).
//!
//! **What is real and what is seeded.**
//!
//! - Real: the five builds, their publishes and the four promotes — the
//!   production code paths, called in this process (`releases`); the schedules
//!   the promotes register; the audit rows; and the runs queued at the end
//!   (`RUNS`), which the server's worker executes on production's build.
//! - Seeded: the timestamps of the release history (`calendar`), and the
//!   traffic before the seed — invocation rows (`history`) and Web Vitals
//!   (`vitals`). No real path can make either happen in the past.
//!
//! **The end state** is the bad release live: r1, r2 and r3 promoted in turn,
//! r4 promoted six hours ago with a `store` that throws on a stale store id
//! and runs several times slower, and r5 — the fix — published to staging. The
//! demo is to roll back from r4 and then promote r5.
//!
//! **No OLTP.** The fixture never provisions a per-org OLTP database: doing so
//! from a seed every developer runs would change how the demo workspace's own
//! compile settles its `schemas/`, on every later `just up`. It prints the
//! command that would.
//!
//! **Idempotent.** The app's id is derived from the org (`fixture_app_id`), so
//! every path proves the row is the fixture's before touching it, and a
//! developer's own `local/pulse-demo` is left alone. A fixture whose five
//! builds exist and whose last-written row (the sentinel, `vitals::
//! sentinel_event_id`) is there is *present* and nothing is done, whatever the
//! presenter has since moved, for a day (`calendar::MAX_AGE`); anything less —
//! a seed that stopped part way, or history that has aged past the day — is
//! removed and rebuilt on the current time, so a long-lived database keeps
//! a release calendar that ends now. Two seeds in a row leave the same rows.
//!
//! The bundle is `customer-apps/examples/pulse-demo/` — outside the
//! `./examples` workspace the compile walks, and reviewable as plain files.

mod bundle;
mod calendar;
mod clear;
mod history;
mod releases;
mod runs;
mod vitals;

#[cfg(test)]
mod tests;

use std::collections::HashMap;

use airhouse::LOCAL_ORG_ID;
use chrono::{DateTime, Utc};
use entity::{app_builds, apps, custom_app_event, org_members, organizations, users, workspaces};
use oxy_authz::AuthenticatedUser;
use oxy_custom_apps::publisher::Publisher;
use oxy_custom_apps_runtime::function_runs::FunctionRuns;
use oxy_shared::theme::StyledText;
use oxy_surface_core::seams::DemoSeedFacts;
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, DatabaseConnection, DbErr, EntityTrait,
    QueryFilter, QueryOrder,
};
use uuid::Uuid;

use crate::seed::SeedMoves;
use oxy_custom_apps::cache as custom_apps_cache;

pub use bundle::{RELEASES, Release, releases as bundle_releases};
pub use calendar::{Calendar, LIVE, MAX_AGE, Stretch, is_aged};
pub use history::{R4_STORE_ERROR, Seeded, invocations as seeded_invocations};
pub use runs::QUEUED_RUNS;
pub use vitals::{MIN_SESSIONS, PageLoad, SCREENS, VITALS_KEYS, page_loads};

/// What the fixture's steps run through: the database, the publisher its
/// clear runs through, the run trigger, and the seed's moves through the
/// publish saga (custom-apps split C10a).
pub type Steps<'a> = (
    &'a DatabaseConnection,
    &'a Publisher,
    &'a dyn FunctionRuns,
    &'a dyn SeedMoves,
);

/// The fixture's slug.
pub const APP_SLUG: &str = "pulse-demo";
const APP_NAME: &str = "Pulse (demo fixture)";

/// The fixture's app id in `org_id`.
pub fn fixture_app_id(org_id: Uuid) -> Uuid {
    Uuid::new_v5(
        &Uuid::NAMESPACE_DNS,
        format!("oxy.app-fixture.{org_id}.{APP_SLUG}").as_bytes(),
    )
}

/// A step that failed, and why.
#[derive(Debug)]
pub struct FixtureError(String);

impl FixtureError {
    fn step(step: impl std::fmt::Display, cause: impl std::fmt::Display) -> Self {
        Self(format!("{step}: {cause}"))
    }
}

impl std::fmt::Display for FixtureError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<DbErr> for FixtureError {
    fn from(e: DbErr) -> Self {
        Self(format!("database: {e}"))
    }
}

/// What one run of the fixture did.
#[derive(Debug)]
pub enum Outcome {
    /// A gate said no; the reason.
    Skipped(String),
    /// `local/pulse-demo` exists with an id this seed did not give it.
    Foreign,
    /// Already built; nothing was done.
    Present,
    Built(Built),
}

#[derive(Debug)]
pub struct Built {
    pub app_id: Uuid,
    /// An earlier, partial or outdated fixture was removed first.
    pub rebuilt: bool,
    /// `app_builds.id` per release, r1 first.
    pub builds: Vec<Uuid>,
    pub invocations: usize,
    pub events: usize,
    /// The real runs queued, or why none were.
    pub queued: Result<usize, String>,
}

/// `oxy dev seed --fixtures`: build the fixture unless it is present, and say
/// what happened. Warns instead of failing, like the seed's other extras.
/// `facts` is what the seed knows (`ExampleAppsSeam::fixtures`).
///
/// `steps` carries the publisher its clear runs through (domain CA3), the
/// `FunctionRuns` port its real runs queue through (custom-apps split B4b) and
/// the seed's port its publishes and promotes go through (`SeedMoves`,
/// custom-apps split C10a), handed in by the seam.
pub async fn seed_demo_fixture(
    steps: Steps<'_>,
    workspace_id: Uuid,
    compiled: bool,
    facts: DemoSeedFacts,
) {
    match seed(steps, workspace_id, compiled, facts).await {
        Ok(outcome) => runs::print_outcome(&outcome),
        Err(e) => println!(
            "{} pulse-demo fixture not seeded: {e}\n  Re-run `oxy dev seed --fixtures` once the cause is fixed.",
            "⚠️".warning()
        ),
    }
}

/// [`seed_demo_fixture`] without the printing. `compiled` says the demo
/// workspace compiled, which the queued runs need (`ctx.query`); `facts` is
/// what the seed knows: whether the database is local, and who its App
/// Operator is.
pub async fn seed(
    steps: Steps<'_>,
    workspace_id: Uuid,
    compiled: bool,
    facts: DemoSeedFacts,
) -> Result<Outcome, FixtureError> {
    seed_at(steps, workspace_id, compiled, facts, Utc::now()).await
}

/// [`seed`] with the seed time given: the history's calendar is cut from
/// `now` ([`Calendar::at`]), so two seeds given the same `now` write the same
/// fixture, row for row, whichever minute each actually runs in.
pub async fn seed_at(
    (conn, publisher, runs, moves): Steps<'_>,
    workspace_id: Uuid,
    compiled: bool,
    facts: DemoSeedFacts,
    now: DateTime<Utc>,
) -> Result<Outcome, FixtureError> {
    if !(facts.is_local_db)() {
        return Ok(Outcome::Skipped(
            "OXY_DATABASE_URL does not look local".into(),
        ));
    }
    let Some(org) = organizations::Entity::find_by_id(LOCAL_ORG_ID)
        .one(conn)
        .await?
    else {
        return Ok(Outcome::Skipped("there is no Local org".into()));
    };
    if workspaces::Entity::find_by_id(workspace_id)
        .one(conn)
        .await?
        .is_none()
    {
        return Ok(Outcome::Skipped("the demo workspace does not exist".into()));
    }
    let Some(operator) = operator(conn, facts.unscoped_app_operator_email).await? else {
        return Ok(Outcome::Skipped(
            "the seeded App Operator does not exist".into(),
        ));
    };
    let app_id = fixture_app_id(org.id);
    let releases = bundle::releases();
    let rebuilt = match state(conn, org.id, app_id, &releases, now).await? {
        State::Foreign => return Ok(Outcome::Foreign),
        State::Present => return Ok(Outcome::Present),
        State::Stale(app) => clear::remove((conn, publisher), &app).await?,
        State::Absent => false,
    };
    let fixture = Fixture {
        conn,
        moves,
        runs,
        org: &org,
        workspace_id,
        operator: &operator,
        app_id,
    };
    let mut built = fixture.build(&releases, compiled, now).await?;
    built.rebuilt = rebuilt;
    Ok(Outcome::Built(built))
}

/// `oxy dev seed --clear`'s half: remove the fixture if this seed built it.
/// Answers how many apps were removed (0 or 1).
pub async fn clear_fixture(
    (conn, publisher): (&DatabaseConnection, &Publisher),
) -> Result<u64, FixtureError> {
    let app_id = fixture_app_id(LOCAL_ORG_ID);
    let Some(app) = apps::Entity::find_by_id(app_id).one(conn).await? else {
        return Ok(0);
    };
    if app.slug != APP_SLUG || app.org_id != LOCAL_ORG_ID {
        return Ok(0);
    }
    Ok(u64::from(clear::remove((conn, publisher), &app).await?))
}

enum State {
    Absent,
    Foreign,
    Present,
    /// The fixture's row, partial or out of date.
    Stale(Box<apps::Model>),
}

/// Present: the row carries the derived id, exactly the five builds of the
/// embedded bundle exist, the sentinel — the last row a build writes — is
/// there, and the history is no older than [`MAX_AGE`]. A seed interrupted
/// anywhere before the sentinel, or one a day old, is `Stale` and rebuilt.
async fn state(
    conn: &DatabaseConnection,
    org_id: Uuid,
    app_id: Uuid,
    releases: &[Release],
    now: DateTime<Utc>,
) -> Result<State, DbErr> {
    let Some(app) = apps::Entity::find()
        .filter(apps::Column::OrgId.eq(org_id))
        .filter(apps::Column::Slug.eq(APP_SLUG))
        .one(conn)
        .await?
    else {
        return Ok(State::Absent);
    };
    if app.id != app_id {
        return Ok(State::Foreign);
    }
    let builds: HashMap<String, Uuid> = app_builds::Entity::find()
        .filter(app_builds::Column::AppId.eq(app_id))
        .all(conn)
        .await?
        .into_iter()
        .map(|b| (b.build_id, b.id))
        .collect();
    let all =
        builds.len() == releases.len() && releases.iter().all(|r| builds.contains_key(&r.build_id));
    // Written last (`Fixture::build`): present only when the whole history is.
    let complete = custom_app_event::Entity::find_by_id(vitals::sentinel_event_id(app_id))
        .one(conn)
        .await?
        .is_some_and(|e| e.app_id == app_id);
    // Rows placed relative to a seed time stop looking current: past a day the
    // fixture is rebuilt, so its release calendar, traffic and vitals move forward.
    let aged = calendar::is_aged(app.last_promoted_at.map(|t| t.with_timezone(&Utc)), now);
    Ok(if all && complete && !aged {
        State::Present
    } else {
        State::Stale(Box::new(app))
    })
}

struct Fixture<'a> {
    conn: &'a DatabaseConnection,
    moves: &'a dyn SeedMoves,
    runs: &'a dyn FunctionRuns,
    org: &'a organizations::Model,
    workspace_id: Uuid,
    operator: &'a AuthenticatedUser,
    app_id: Uuid,
}

impl Fixture<'_> {
    async fn build(
        &self,
        releases: &[Release],
        compiled: bool,
        now: DateTime<Utc>,
    ) -> Result<Built, FixtureError> {
        let cal = Calendar::at(now);
        self.insert_app_row().await?;
        let builds = releases::run(
            (self.conn, self.moves),
            self.operator,
            self.org,
            self.workspace_id,
            self.app_id,
            releases,
        )
        .await?;
        calendar::redate(self.conn, self.app_id, &cal, &builds).await?;
        // The re-date rewrote the app row's stamps after the publishes cached
        // it. Process-local, so the server's own cache still expires by TTL.
        custom_apps_cache::invalidate_app_resolution_cache();
        let (viewer, email) = viewer(self.conn, self.org.id, self.operator).await?;
        let rows = history::invocations(self.app_id, &cal, viewer);
        let invocations =
            history::write_invocations(self.conn, self.app_id, &builds, &rows).await?;
        let queued = if compiled {
            runs::queue_real_runs((self.conn, self.runs), self.app_id).await
        } else {
            Err("the demo workspace was not compiled, and every function queries it".into())
        };
        // LAST: its final row is the sentinel `state` reads, so a seed that
        // stops anywhere before here is rebuilt by the next one.
        let loads = vitals::page_loads(self.app_id, &cal, &builds);
        let events =
            vitals::write_events(self.conn, self.app_id, (viewer, &email), &builds, &loads).await?;
        Ok(Built {
            app_id: self.app_id,
            rebuilt: false,
            builds,
            invocations,
            events,
            queued,
        })
    }

    /// The row the first publish then finds by `(org, slug)` and keeps: a
    /// publish would mint a random id, and the derived one is what proves the
    /// row is the fixture's.
    async fn insert_app_row(&self) -> Result<(), DbErr> {
        let now = Utc::now().fixed_offset();
        apps::ActiveModel {
            id: Set(self.app_id),
            slug: Set(APP_SLUG.to_string()),
            name: Set(APP_NAME.to_string()),
            org_id: Set(self.org.id),
            project_id: Set(self.workspace_id),
            branch: Set("main".to_string()),
            source_repo: Set("oxy-hq/oxygen".to_string()),
            status: Set("created".to_string()),
            source_type: Set("s3".to_string()),
            source_config: Set(serde_json::json!({})),
            repo_path: Set(Some(format!("{}/{APP_SLUG}", self.org.slug))),
            created_at: Set(now),
            updated_at: Set(now),
            ..Default::default()
        }
        .insert(self.conn)
        .await
        .map(|_| ())
    }
}

/// The seeded unscoped App Operator: the fixture's publisher and promoter.
/// `email` is the seed's (`DemoSeedFacts::unscoped_app_operator_email`).
async fn operator(
    conn: &DatabaseConnection,
    email: fn() -> Option<&'static str>,
) -> Result<Option<AuthenticatedUser>, DbErr> {
    let Some(email) = email() else {
        return Ok(None);
    };
    Ok(users::Entity::find()
        .filter(users::Column::Email.eq(email))
        .one(conn)
        .await?
        .map(oxy_authn::authenticated_user_from_row))
}

/// Who the seeded route calls and page loads belong to: the Local org's
/// first member (its Owner when there is one), else the operator.
async fn viewer(
    conn: &DatabaseConnection,
    org_id: Uuid,
    operator: &AuthenticatedUser,
) -> Result<(Uuid, String), DbErr> {
    let members = org_members::Entity::find()
        .filter(org_members::Column::OrgId.eq(org_id))
        .order_by_asc(org_members::Column::CreatedAt)
        .all(conn)
        .await?;
    let first = members
        .iter()
        .find(|m| m.role == org_members::OrgRole::Owner)
        .or(members.first());
    if let Some(member) = first
        && let Some(user) = users::Entity::find_by_id(member.user_id).one(conn).await?
        && let Some(email) = user.email
    {
        return Ok((user.id, email));
    }
    let email = operator.email.clone().unwrap_or_default();
    Ok((operator.id, email))
}
