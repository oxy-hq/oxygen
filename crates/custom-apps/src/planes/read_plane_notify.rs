//! The read plane's fan-out, sending half: an [`Invalidation`] as one
//! `pg_notify` on [`NOTIFY_CHANNEL`], which every process's listener
//! (`oxy_api_custom_apps::serve::fn_events::listener`) hears and applies to its
//! result cache (`internal-docs/custom-app-function-read-plane.md`, "Fan-out").
//!
//! - **One `NOTIFY` per call.** A run hands every relation it wrote to one
//!   [`RelationInvalidator::invalidate`] after its writes committed, and that
//!   is one statement here.
//! - **Identifiers only.** The payload is [`Invalidation::notify_payload`]: the
//!   project, what wrote, and relation names. Never a row or a result. One that
//!   would not fit under Postgres's limit is widened to `Scope::Project`.
//! - **Gated.** A `NOTIFY` serialises its transaction's commit on a
//!   database-wide lock, so only a project that can hold a cached result sends
//!   one: one whose production or staging build declares a `readOnly`
//!   function, in an org the `fn_read_plane` flag serves (`observe` or
//!   `serve`). This process reads the projects at most once every
//!   [`GATE_REFRESH_EVERY`], as the tail's producers read their watcher table
//!   (`custom_apps_tail::gate`); between reads the answer is a map lookup and
//!   a read of the process's flag cache. A sender that finds the map stale
//!   waits for the one read in flight rather than answering from the old one,
//!   so no send is gated by a map whose read began more than
//!   [`GATE_REFRESH_EVERY`] before it. A refresh that fails keeps the last map.
//!
//! The gate's two windows:
//!
//! - A function whose first `readOnly` build went live less than
//!   [`GATE_SETTLE`] ago may be in a process's cache before every writer's next
//!   read admits its project. The cache must not store a result of such a
//!   build before then.
//! - Each process's flag cache refreshes on its own clock, so an org's flag
//!   does not change everywhere at once: a process that reads it on may cache
//!   a result that a writer still reading it off did not announce. So an org
//!   moves one step at a time, waiting out the flag refresh between: `off`,
//!   `observe`, `serve`, and back. `observe` sends as `serve` does and never
//!   answers from the cache, so the one step that changes what is sent
//!   (`off` to `observe` and back) is one where nothing is served; the cache
//!   must never serve an entry it stored before its org had been on in its
//!   process for a flag refresh and [`GATE_SETTLE`].

use std::collections::HashMap;
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use oxy_shared::feature_flags::{FN_READ_PLANE, FeatureFlags, FlagScope};
use oxy_shared::read_plane::{Invalidation, NOTIFY_CHANNEL, RelationInvalidator};
use sea_orm::{ConnectionTrait, DatabaseBackend, DatabaseConnection, DbErr, Statement};
use uuid::Uuid;

/// The longest a sending process goes between reads of the projects that
/// declare a `readOnly` function.
pub const GATE_REFRESH_EVERY: Duration = Duration::from_secs(1);

/// How long after a build that first declares a `readOnly` function goes live
/// every sender admits its project: one refresh and a margin.
pub const GATE_SETTLE: Duration = Duration::from_millis(1_100);

const _: () = assert!(GATE_SETTLE.as_millis() > GATE_REFRESH_EVERY.as_millis());

/// The projects whose production or staging build declares a `readOnly`
/// function, each with its org. Joined on the build alone: a catalog install
/// serves the build of another app, whose function rows carry that app's id.
const READ_ONLY_PROJECTS: &str = "SELECT DISTINCT a.project_id, a.org_id FROM app_environments e \
     JOIN app_functions f ON f.build_id = e.build_id \
     JOIN apps a ON a.id = e.app_id \
     WHERE e.kind IN ('production', 'staging') AND e.deleting_at IS NULL \
       AND (f.manifest_json -> 'readOnly') = 'true'::jsonb";

/// [`RelationInvalidator`] over `pg_notify` on the platform database, gated to
/// the projects that declare a `readOnly` function in an org the read plane
/// is on for. The composition root builds one per process and hands it to
/// every writer, with the flag port it reads.
pub struct PgNotifyInvalidator {
    db: DatabaseConnection,
    flags: &'static dyn FeatureFlags,
    gate: Gate,
}

impl PgNotifyInvalidator {
    pub fn new(db: DatabaseConnection, flags: &'static dyn FeatureFlags) -> Self {
        Self {
            db,
            flags,
            gate: Gate::default(),
        }
    }

    /// Send `i` when its project passes the gate. `Ok(false)`: gated, nothing
    /// sent.
    pub async fn send(&self, i: &Invalidation) -> Result<bool, DbErr> {
        if !self.gate.admits(&self.db, self.flags, i.project_id).await {
            return Ok(false);
        }
        notify(&self.db, i).await?;
        Ok(true)
    }
}

#[async_trait::async_trait]
impl RelationInvalidator for PgNotifyInvalidator {
    async fn invalidate(&self, i: Invalidation) {
        if let Err(e) = self.send(&i).await {
            // Lost: the caches it would have reached keep their results until
            // their `maxAgeSeconds`, as for any write outside the platform.
            tracing::warn!(
                project_id = %i.project_id,
                source = %i.source,
                error = %e,
                "read plane: the invalidation NOTIFY failed"
            );
        }
    }
}

/// One `NOTIFY` of `i`, ungated: [`Invalidation::notify_payload`], widened to
/// the whole project when it would not fit.
pub async fn notify(db: &impl ConnectionTrait, i: &Invalidation) -> Result<(), DbErr> {
    db.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT pg_notify($1, $2)",
        [NOTIFY_CHANNEL.into(), i.notify_payload().into()],
    ))
    .await
    .map(|_| ())
}

/// The projects that declare a `readOnly` function, each with its org, as the
/// gate reads them.
pub async fn read_only_projects(db: &impl ConnectionTrait) -> Result<HashMap<Uuid, Uuid>, DbErr> {
    let rows = db
        .query_all_raw(Statement::from_string(
            DatabaseBackend::Postgres,
            READ_ONLY_PROJECTS,
        ))
        .await?;
    rows.iter()
        .map(|row| Ok((row.try_get("", "project_id")?, row.try_get("", "org_id")?)))
        .collect()
}

/// Whether the `fn_read_plane` flag serves `org_id` anything but `off`.
pub fn read_plane_on(flags: &dyn FeatureFlags, org_id: Uuid) -> bool {
    flags.enabled(FN_READ_PLANE, FlagScope::Org(org_id))
}

/// This process's copy of [`read_only_projects`], read again when older than
/// [`GATE_REFRESH_EVERY`] by one caller at a time while the others wait.
#[derive(Default)]
struct Gate {
    state: RwLock<GateState>,
    /// Held for one read; a caller cancelled mid-read releases it on drop.
    refresh: tokio::sync::Mutex<()>,
}

#[derive(Default)]
struct GateState {
    read_at: Option<Instant>,
    /// Project to org.
    projects: Arc<HashMap<Uuid, Uuid>>,
}

impl Gate {
    /// Whether `project_id` declares a `readOnly` function and its org's flag
    /// is on. The flag is read at each send, from the process's flag cache.
    async fn admits(
        &self,
        db: &impl ConnectionTrait,
        flags: &dyn FeatureFlags,
        project_id: Uuid,
    ) -> bool {
        self.refresh_if_stale(db, Instant::now()).await;
        let projects = {
            let state = self.state.read().unwrap_or_else(|p| p.into_inner());
            Arc::clone(&state.projects)
        };
        projects
            .get(&project_id)
            .is_some_and(|org_id| read_plane_on(flags, *org_id))
    }

    fn stale(&self, now: Instant) -> bool {
        let state = self.state.read().unwrap_or_else(|p| p.into_inner());
        state
            .read_at
            .is_none_or(|at| now.duration_since(at) >= GATE_REFRESH_EVERY)
    }

    /// Read again when stale, one caller at a time: a caller that finds a read
    /// in flight waits for it, then reads again only if that one began too
    /// long ago. The copy is stamped with the time its read began, so it is
    /// never thought fresher than it is, however long the query took.
    async fn refresh_if_stale(&self, db: &impl ConnectionTrait, now: Instant) {
        if !self.stale(now) {
            return;
        }
        let _one = self.refresh.lock().await;
        let now = Instant::now();
        if !self.stale(now) {
            return;
        }
        let read = read_only_projects(db).await;
        let mut state = self.state.write().unwrap_or_else(|p| p.into_inner());
        state.read_at = Some(now);
        match read {
            Ok(projects) => state.projects = Arc::new(projects),
            Err(e) => tracing::warn!(
                error = %e,
                "read plane: reading the readOnly projects failed; keeping the last set"
            ),
        }
    }

    /// Set the map: each project in `org`.
    #[cfg(test)]
    fn set(&self, projects: impl IntoIterator<Item = Uuid>, org: Uuid, at: Instant) {
        let mut state = self.state.write().unwrap_or_else(|p| p.into_inner());
        state.read_at = Some(at);
        state.projects = Arc::new(projects.into_iter().map(|p| (p, org)).collect());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oxy_shared::read_plane::{
        INVALIDATION_VERSION, MAX_NOTIFY_BYTES, Plane, RelationKey, Scope,
    };

    /// The read plane on for the orgs listed, off for every other.
    struct OnFor(Vec<Uuid>);

    impl FeatureFlags for OnFor {
        fn enabled(&self, key: &'static str, scope: FlagScope) -> bool {
            key == FN_READ_PLANE && matches!(scope, FlagScope::Org(org) if self.0.contains(&org))
        }
        fn rollout_on(&self, _flag: &'static str) -> bool {
            false
        }
    }

    fn on_for(orgs: &[Uuid]) -> &'static OnFor {
        Box::leak(Box::new(OnFor(orgs.to_vec())))
    }

    fn invalidation(project_id: Uuid, relations: usize) -> Invalidation {
        Invalidation {
            v: INVALIDATION_VERSION,
            project_id,
            source: "function".into(),
            scope: Scope::Relations(
                (0..relations)
                    .map(|n| {
                        RelationKey::new(
                            Plane::Oltp,
                            "production",
                            Some("app_x"),
                            Some(&format!("t{n}")),
                        )
                    })
                    .collect(),
            ),
        }
    }

    /// A project in the map passes and any other does not; a map read just
    /// now is fresh, one older than the interval stale.
    #[tokio::test]
    async fn only_a_project_that_declares_a_read_only_function_passes() {
        let gate = Gate::default();
        let (yes, no, org) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        gate.set([yes], org, Instant::now());
        let db = DatabaseConnection::default();
        let flags = on_for(&[org]);
        assert!(gate.admits(&db, flags, yes).await);
        assert!(!gate.admits(&db, flags, no).await);
        assert!(!gate.stale(Instant::now()));
        assert!(gate.stale(Instant::now() + GATE_REFRESH_EVERY));
    }

    /// A project that declares a `readOnly` function sends nothing while its
    /// org's `fn_read_plane` is off, and does once it is on; another org's
    /// flag says nothing for it.
    #[tokio::test]
    async fn a_project_passes_only_while_its_orgs_flag_is_on() {
        let gate = Gate::default();
        let (project, org) = (Uuid::new_v4(), Uuid::new_v4());
        gate.set([project], org, Instant::now());
        let db = DatabaseConnection::default();
        assert!(!gate.admits(&db, on_for(&[]), project).await, "flag off");
        assert!(!gate.admits(&db, on_for(&[Uuid::new_v4()]), project).await);
        assert!(gate.admits(&db, on_for(&[org]), project).await, "flag on");
    }

    /// A refresh that fails keeps the last map, and waits out the interval
    /// before reading again.
    #[tokio::test]
    async fn a_failed_refresh_keeps_the_last_set() {
        let gate = Gate::default();
        let (yes, org) = (Uuid::new_v4(), Uuid::new_v4());
        gate.set([yes], org, Instant::now() - GATE_REFRESH_EVERY * 2);
        let db = DatabaseConnection::default();
        assert!(
            gate.admits(&db, on_for(&[org]), yes).await,
            "the read failed: the last map"
        );
        assert!(!gate.stale(Instant::now()), "stamped though it failed");
    }

    /// A caller that finds the map stale while another caller's read is in
    /// flight waits for that read, and never answers from the stale map.
    #[tokio::test]
    async fn a_stale_set_waits_for_the_read_in_flight() {
        let gate = Arc::new(Gate::default());
        let (project, org) = (Uuid::new_v4(), Uuid::new_v4());
        gate.set([], org, Instant::now() - GATE_REFRESH_EVERY * 2);
        let in_flight = gate.refresh.lock().await;
        let asking = tokio::spawn({
            let gate = Arc::clone(&gate);
            async move {
                gate.admits(&DatabaseConnection::default(), on_for(&[org]), project)
                    .await
            }
        });
        for _ in 0..8 {
            tokio::task::yield_now().await;
        }
        assert!(!asking.is_finished(), "answered from the stale map");
        // Stamped ahead, so no clock makes the waiter read again.
        gate.set([project], org, Instant::now() + GATE_REFRESH_EVERY * 60);
        drop(in_flight);
        assert!(asking.await.unwrap(), "the read it waited for admits it");
    }

    /// A gated project sends nothing, so never reaches the database: one with
    /// no `readOnly` function, and one whose org's flag is off.
    #[tokio::test]
    async fn a_gated_project_sends_nothing() {
        let (project, org) = (Uuid::new_v4(), Uuid::new_v4());
        let unflagged = PgNotifyInvalidator::new(DatabaseConnection::default(), on_for(&[]));
        unflagged.gate.set([project], org, Instant::now());
        let flagged = PgNotifyInvalidator::new(DatabaseConnection::default(), on_for(&[org]));
        flagged.gate.set([], org, Instant::now());
        for invalidator in [unflagged, flagged] {
            let sent = invalidator.send(&invalidation(project, 3)).await;
            assert!(!sent.expect("gated before any statement"));
        }
    }

    /// The payload is the invalidation itself, under the limit, or the same
    /// project widened when it would not fit.
    #[test]
    fn an_oversized_payload_is_the_project() {
        let project = Uuid::new_v4();
        let small = invalidation(project, 2);
        let read: Invalidation = serde_json::from_str(&small.notify_payload()).unwrap();
        assert_eq!(read, small);
        let big = invalidation(project, 500);
        let payload = big.notify_payload();
        assert!(payload.len() <= MAX_NOTIFY_BYTES);
        let read: Invalidation = serde_json::from_str(&payload).unwrap();
        assert_eq!(read.project_id, project);
        assert_eq!(read.scope, Scope::Project);
    }
}
