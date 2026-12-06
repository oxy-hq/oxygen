//! What the promote checks read of the promote saga, and the two ports by
//! which they ask it (domain CA3): the saga is `oxy-api-custom-apps`'
//! `custom_apps_promote`, the checks are `oxy-api-custom-apps-build-checks`,
//! and neither names the other. `oxy-server` hands the checks the saga's
//! adapters.
//!
//! - **A build against what production serves** ([`ProductionDiff`], read
//!   through [`ProductionDiffs`]): the plan's own diff (functions, schedules,
//!   migrations), which the advisory summary of a build's checks is written
//!   from. The types are the plan's, re-exported at their old paths there.
//! - **A move the platform makes itself** ([`Unattended`], made through
//!   [`UnattendedRollback`]): the automatic rollback of production after a
//!   failed `production_smoke`.
//! - **What a caller says of a move** ([`AuditedBy`], [`OverrideRequest`]):
//!   who records its audit row, and a request's `override_checks`. The admin
//!   console's handlers and the saga both name them (custom-apps split B6b).

use entity::{app_builds, apps};
use sea_orm::DatabaseConnection;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

/// Who records the audit row of a move.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuditedBy {
    /// The move, in its own transaction.
    Move,
    /// The caller: it writes its own row, after the move (the single
    /// handlers), or a different one (the partner console's `partner.app.*`).
    Caller,
}

/// A request's `override_checks`.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct OverrideRequest {
    #[serde(default)]
    pub reason: String,
}

/// A build, by its row id and the id it was published as.
#[derive(Debug, Clone, Serialize)]
pub struct BuildRef {
    pub id: Uuid,
    pub build_id: String,
}

/// The migrations a move applies or queues.
#[derive(Debug, Clone, Serialize)]
pub struct MigrationPlan {
    /// `before_move` (production: applied, then the pointer moves) or
    /// `queued_after` (staging: queued once the pointer has moved).
    pub when: &'static str,
    pub oltp: Vec<String>,
    pub airhouse: Vec<String>,
}

/// Functions added, removed and changed between what an environment serves
/// and the build it would move to.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize)]
pub struct FunctionChanges {
    pub added: Vec<String>,
    pub removed: Vec<String>,
    pub changed: Vec<String>,
}

/// One function's cadence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Cadence {
    pub function: String,
    pub cron: String,
    pub timezone: String,
}

/// A cadence that changes: what is registered, and what the build declares.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CadenceChange {
    pub function: String,
    pub from: Cadence,
    pub to: Cadence,
}

/// A build's cadences against production's registered ones.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize)]
pub struct ScheduleChanges {
    pub added: Vec<Cadence>,
    /// Retired by the move: each needs confirming by name.
    pub removed: Vec<Cadence>,
    pub changed: Vec<CadenceChange>,
}

impl ScheduleChanges {
    pub fn removed_functions(&self) -> Vec<String> {
        self.removed.iter().map(|c| c.function.clone()).collect()
    }
}

/// A build against what production serves now.
#[derive(Debug, Clone)]
pub struct ProductionDiff {
    /// What production serves now; `None`: nothing.
    pub current: Option<BuildRef>,
    pub functions: Option<FunctionChanges>,
    pub schedules: Option<ScheduleChanges>,
    /// The files production's ledger has not recorded: a move applies them
    /// before the pointer moves.
    pub migrations: Option<MigrationPlan>,
    /// The parts that could not be read, by name.
    pub unread: Vec<&'static str>,
}

/// Reads [`ProductionDiff`]: `oxy-api-custom-apps`' `production_diff::read`.
#[async_trait::async_trait]
pub trait ProductionDiffs: Send + Sync {
    /// `build` against what production serves now. Never fails: a part that
    /// could not be read is named in `unread` and left `None`.
    async fn read(
        &self,
        db: &DatabaseConnection,
        app: &apps::Model,
        build: &app_builds::Model,
    ) -> ProductionDiff;
}

/// A move the platform makes itself, and why.
#[derive(Debug, Clone, PartialEq)]
pub struct Unattended {
    /// The audit row's action (`app.auto_rolled_back`).
    pub action: &'static str,
    /// What the row says beside `{from, build, previous}`: an object naming
    /// what the move answered (the failed check, its attempt).
    pub because: Value,
}

/// Makes the platform's own rollback of production: `oxy-api-custom-apps`'
/// `act::rollback_unattended`, the rollback `oxyc rollback production` makes.
#[async_trait::async_trait]
pub trait UnattendedRollback: Send + Sync {
    /// Roll production of `app_id` back from `serving` to the build it served
    /// before, for `why`. The build it moved to, or why it did not move,
    /// worded as the promote error words it.
    async fn roll_back(
        &self,
        db: &DatabaseConnection,
        app_id: Uuid,
        serving: Uuid,
        why: &Unattended,
    ) -> Result<BuildRef, String>;
}
