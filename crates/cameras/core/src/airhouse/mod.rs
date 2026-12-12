//! Airhouse-side writer + schema management for the camera fleet.
//!
//! Three concerns live here:
//!
//! 1. **Schema DDL** (`schema`) — `CREATE TABLE IF NOT EXISTS` for the
//!    per-tenant tables (`oxy_cam_events`, `oxy_cam_camera_health`,
//!    `oxy_cam_box_health`, `oxy_cam_compliance_reports`, `oxy_cam_device_logs`).
//! 2. **Sessions** — through the domain's port
//!    ([`crate::ports::airhouse::CameraAirhouse`]), whose adapter
//!    (`oxy_api_cameras::airhouse`) keeps the **persistent, per-tenant**
//!    pgwire clients of `airhouse::tenant`: one long-lived connection per
//!    `(workspace_id, role, purpose)`, reused across writes. That reuse is the
//!    fix for the edge-ingest session churn that OOM'd Airhouse: a fresh
//!    connection per write spawned a fresh server-side DuckDB session each time.
//! 3. **Ensure cache** — a lazy "we've already created the tables in this
//!    tenant" set so the DDL only runs on the first ingest per
//!    (workspace_id, process lifetime).
//!
//! Service-layer entry points (`service::ingest`, `service::compliance`)
//! call `connect_and_ensure(airhouse, workspace_id)` to get a ready-to-use,
//! reused session, then build a multi-row INSERT via simple-query (DuckLake
//! doesn't speak prepared statements / `$N` placeholders).

pub mod schema;

use std::collections::HashSet;
use std::sync::{Arc, OnceLock};

use tokio::sync::RwLock;
use uuid::Uuid;

pub use crate::ports::airhouse::{AirhouseError, QueryError};
use crate::ports::airhouse::{AirhouseSession, CameraAirhouse, SessionKind};

/// SQL-literal formatting for the statements built here (the kernel's
/// DuckLake helpers).
pub use oxy_shared::ducklake_sql as escape;
pub use oxy_shared::ducklake_sql::is_missing_table;

/// A session as the services hold it.
pub type Session = Arc<dyn AirhouseSession>;

/// In-process record of which workspace tenants have had the
/// camera-fleet DDL applied this process lifetime. Keyed by
/// `workspace_id`. Eviction happens only on process restart; that's
/// fine because the DDL is idempotent (`IF NOT EXISTS`).
fn ensured() -> &'static RwLock<HashSet<Uuid>> {
    static C: OnceLock<RwLock<HashSet<Uuid>>> = OnceLock::new();
    C.get_or_init(|| RwLock::new(HashSet::new()))
}

/// Ensure the camera-fleet DDL has been applied to this workspace's tenant at
/// least once this process, then return the **reused** ingest session.
///
/// The DDL normally runs earlier, on camera intent (UniFi import, edge-box
/// registration, bootstrap; see `ensure_schema`'s callers). This function's
/// `ensured()` short-circuit + idempotent `CREATE TABLE IF NOT EXISTS` then
/// makes the ingest path's contribution effectively zero on the hot path, and
/// covers a tenant whose eager ensure failed (logged, non-fatal).
///
/// **Role split**: DDL runs with **Admin** (Writer cannot `CREATE TABLE` in
/// DuckLake — fails with `42501 Permission denied`). INSERTs run with
/// **Writer** (least privilege for ingest). The two are separate sessions
/// ([`SessionKind::Schema`] and [`SessionKind::Ingest`]), so the Writer reuse
/// doesn't churn the Admin path.
pub async fn connect_and_ensure(
    airhouse: &dyn CameraAirhouse,
    workspace_id: Uuid,
) -> Result<Session, AirhouseError> {
    // Fast path: schema already ensured for this workspace this process.
    let already_ensured = ensured().read().await.contains(&workspace_id);
    if !already_ensured {
        ensure_schema(airhouse, workspace_id).await?;
        ensured().write().await.insert(workspace_id);
    }
    airhouse.open(workspace_id, SessionKind::Ingest).await
}

/// Read-side companion to [`connect_and_ensure`]. Used by service-layer
/// SELECTs (the Compliance tab, health summary, cost, logs, rollup).
///
/// Differences from the write path ([`SessionKind::Reads`]): Reader
/// credentials, audited as compliance-report reads, a shorter TTL, and the
/// **analytics** DP pool when one is configured, so a write-path fault (a
/// tripped serving-DP breaker, as on 2026-07-15) costs writes only. Does NOT
/// run schema DDL: a table no edge box ever wrote to reads as empty or
/// `undefined_table`, both accurate.
pub async fn connect_for_reads(
    airhouse: &dyn CameraAirhouse,
    workspace_id: Uuid,
) -> Result<Session, AirhouseError> {
    airhouse.open(workspace_id, SessionKind::Reads).await
}

/// One-shot session for the log-retention sweep ([`SessionKind::Retention`]).
///
/// Deliberately **not** the persistent ingest session: the server-side DuckDB
/// session executes serially, so a slow retention `DELETE` sharing it could
/// head-of-line-block live edge ingest for the tenant. No DDL — a missing
/// table is handled by the caller as "nothing to retain".
pub async fn connect_for_retention(
    airhouse: &dyn CameraAirhouse,
    workspace_id: Uuid,
) -> Result<Session, AirhouseError> {
    airhouse.open(workspace_id, SessionKind::Retention).await
}

/// One-shot Admin DDL run ([`SessionKind::Schema`]): the session is opened,
/// used for the `CREATE TABLE IF NOT EXISTS` statements, and dropped — no
/// long-lived Admin handle in process memory.
pub async fn ensure_schema(
    airhouse: &dyn CameraAirhouse,
    workspace_id: Uuid,
) -> Result<(), AirhouseError> {
    let admin = airhouse.open(workspace_id, SessionKind::Schema).await?;
    schema::ensure(admin.as_ref()).await?;
    drop(admin);
    Ok(())
}

#[cfg(test)]
#[path = "mod_tests.rs"]
mod tests;
