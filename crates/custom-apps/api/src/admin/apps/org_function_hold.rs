//! The org's functions kill switch (`pause_app_functions`) as the queue holds
//! it: one row of `agentic_queue_pauses` per app of a stopped org (scope
//! `org_functions_paused`, target `<app_id>`,
//! `agentic_runtime::function_hold::{org_hold, org_release}`), so the run
//! selections pass over the org's queued runs instead of claiming them for
//! admission to refuse and fail.
//!
//! **The reconcile is the writer.** The switch is a feature flag, written by
//! the generic flags API, with no write of the app's to ride on. So every serve
//! process runs [`reconcile_orgs`] once at boot and then every [`INTERVAL`]
//! (`oxy-server`'s `drivers::function_hold_reconcile`, beside the function and
//! app pause reconcile).
//!
//! - **The flag is read from its row, not the process's cache**
//!   ([`OrgSwitch::read`]): the row's rules through the same compile and
//!   evaluation the cache serves admission (`cache::state_of`,
//!   `evaluate::evaluate`), so the flag's own switch, "on for everyone" and an
//!   unreadable rule (served off) all count as admission counts them, and every
//!   replica decides the same. A failed read skips the pass: it never reads as
//!   "every org runs".
//! - **A hold starts at once; a lift waits for every pod.** A pod's cache sees a
//!   change within the flag refresh (`cache::refresh_every`). A row lifted
//!   while some pod still serves "stopped" would let that pod claim a released
//!   run and fail it at admission, losing the backlog the hold kept. So a row
//!   of an org the switch no longer stops is removed only once the flag's row
//!   is older than [`LIFT_AFTER_REFRESHES`] refreshes. A hold that starts late
//!   costs nothing new: admission refuses those runs as before.
//! - **An app that is gone** loses its row at once.
//!
//! Idempotent; an app in agreement is not written, so its row keeps its id.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use agentic_runtime::function_hold::{org_hold, org_mirrored, org_release};
use chrono::{DateTime, Utc};
use oxy_feature_flags::evaluate::{FlagContext, FlagState, evaluate};
use oxy_feature_flags::registry::FlagDef;
use oxy_feature_flags::{PAUSE_APP_FUNCTIONS, cache, registry, store};
use sea_orm::{DatabaseBackend, DatabaseConnection, DbErr, FromQueryResult, Statement};
use uuid::Uuid;

/// How often every serve process brings the org rows to the flag: the most a
/// hold starts after the switch is turned on. Shorter than the function pause
/// reconcile's minute, since this is the only writer and an incident is when it
/// is turned on. Two reads when nothing is stopped.
pub const INTERVAL: Duration = Duration::from_secs(10);

/// How many flag refreshes a lift waits after the flag's last write (see the
/// module docs): two, so a pod whose refresh was just missed has had another.
pub const LIFT_AFTER_REFRESHES: u32 = 2;

/// The reason the queue's row gives.
pub const REASON: &str = "the org's functions are paused (pause_app_functions)";

/// Who the queue's row says holds it.
pub const HELD_BY: &str = "flag:pause_app_functions";

/// `pause_app_functions` as its row stands now.
pub struct OrgSwitch {
    def: &'static FlagDef,
    state: FlagState,
    /// When the row was last written; `None` when there is no row.
    written: Option<DateTime<Utc>>,
}

impl OrgSwitch {
    /// Read the flag's row and compile it as the cache does.
    pub async fn read(db: &DatabaseConnection) -> Result<Self, DbErr> {
        let row = store::fetch(db, PAUSE_APP_FUNCTIONS).await?;
        Self::of_row(row.as_ref())
            .ok_or_else(|| DbErr::Custom("pause_app_functions is not in the registry".into()))
    }

    /// The switch a flag row (or none) serves, compiled as the cache compiles
    /// it. `None` only for a build whose registry lacks the flag.
    pub fn of_row(row: Option<&entity::feature_flag::Model>) -> Option<Self> {
        let def = registry::get(PAUSE_APP_FUNCTIONS)?;
        let state = match row {
            Some(row) => cache::state_of(def, &store::decode(row)),
            None => FlagState::global(def.default_enabled),
        };
        Some(Self {
            def,
            state,
            written: row.map(|r| r.updated_at.with_timezone(&Utc)),
        })
    }

    /// Whether the switch stops `org`, as admission reads it.
    pub fn stops(&self, org: Uuid) -> bool {
        evaluate(self.def, &self.state, &FlagContext::org(org)).variant != self.def.off()
    }

    /// Whether every pod has had time to see the row as it is.
    pub fn settled(&self, now: DateTime<Utc>) -> bool {
        let wait = cache::refresh_every() * LIFT_AFTER_REFRESHES;
        self.written
            .is_none_or(|at| (now - at).to_std().is_ok_and(|elapsed| elapsed >= wait))
    }
}

/// What one pass did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct OrgPass {
    /// Apps newly held.
    pub held: usize,
    /// Rows removed: an org no longer stopped, or an app that is gone.
    pub released: usize,
    /// Rows of an org no longer stopped, kept until every pod sees it.
    pub waiting: usize,
}

/// Every app and its org.
async fn apps_by_org(db: &DatabaseConnection) -> Result<BTreeMap<String, Uuid>, DbErr> {
    #[derive(FromQueryResult)]
    struct Row {
        id: String,
        org_id: Uuid,
    }
    Ok(Row::find_by_statement(Statement::from_string(
        DatabaseBackend::Postgres,
        "SELECT id::text AS id, org_id FROM apps",
    ))
    .all(db)
    .await?
    .into_iter()
    .map(|r| (r.id, r.org_id))
    .collect())
}

/// One pass: bring the org rows to the flag (see the module docs).
pub async fn reconcile_orgs(db: &DatabaseConnection) -> Result<OrgPass, DbErr> {
    let switch = OrgSwitch::read(db).await?;
    let mirrored: BTreeSet<String> = org_mirrored(db).await?.into_iter().collect();
    // Nothing stopped and nothing held: the pass needs no app list.
    if !switch.state.enabled && mirrored.is_empty() {
        return Ok(OrgPass::default());
    }
    reconcile_with(db, &switch, &apps_by_org(db).await?, &mirrored, Utc::now()).await
}

/// [`reconcile_orgs`] over a given switch, app list and mirror.
pub async fn reconcile_with(
    db: &DatabaseConnection,
    switch: &OrgSwitch,
    apps: &BTreeMap<String, Uuid>,
    mirrored: &BTreeSet<String>,
    now: DateTime<Utc>,
) -> Result<OrgPass, DbErr> {
    let mut pass = OrgPass::default();
    let mut stopped: BTreeMap<Uuid, bool> = BTreeMap::new();
    for (app, org) in apps {
        let stops = *stopped.entry(*org).or_insert_with(|| switch.stops(*org));
        if stops && !mirrored.contains(app) && org_hold(db, app, REASON, HELD_BY).await? {
            pass.held += 1;
        }
    }
    let settled = switch.settled(now);
    for app in mirrored {
        let held = match apps.get(app) {
            None => false,
            Some(org) => *stopped.entry(*org).or_insert_with(|| switch.stops(*org)),
        };
        if held {
            continue;
        }
        if apps.contains_key(app) && !settled {
            pass.waiting += 1;
            continue;
        }
        if org_release(db, app).await? {
            pass.released += 1;
        }
    }
    Ok(pass)
}
