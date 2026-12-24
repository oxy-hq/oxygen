//! Scope fence for the admin Airhouse surface: the fleet, provisioning, and
//! the service-account rotation.
//!
//! A fenced shim: the handlers live in [`inner`] (they were the `airhouse`
//! crate's `api::admin`, which sat below `oxy-app` and could not read
//! `app_admins`), so the routes are declared here and each one is fenced
//! before delegating. Both were `oxy-api-tenancy`'s until crate-depth B2's
//! second PR moved them here.
//! `cap(..)` decides on `Resource::platform()` — a nil org — so on its own it
//! lets a `global_admin` bounded to two orgs act on every workspace on the
//! deployment.
//!
//! **`AdminScope::require_opt`, not `require`.** An Airhouse tenant is
//! keyed by workspace, and a workspace's `org_id` is nullable. `if let
//! Some(org) = ws.org_id { deny(..) }` is the obvious spelling and the wrong
//! one — the `None` arm is not a check that passes, it is no check at all. The
//! `_opt` helper refuses a null org for a bounded grant, which is the answer
//! this console gives everywhere else.

use axum::Router;
use axum::extract::{Json, Path, Query};
use axum::http::StatusCode;
use axum::routing::{get, post};
use oxy_authn::extractor::AuthenticatedUserExtractor;
use oxy_platform::db::establish_connection;
use oxy_surface_core::audit;
use uuid::Uuid;

/// The handlers this file fences: the fleet read, provisioning and the
/// service-account rotation. Out of the `airhouse` crate in crate-depth B2.
pub mod inner;

/// The audit row of a limits change, built apart from the handler so it is tested alone.
mod limits_audit;

/// The audit rows of pausing, resuming and moving up a tenant's maintenance.
mod maintenance_audit;

/// The audit rows of switching a tenant's diagnosis logs on and off.
mod diagnosis_audit;

use oxy_access::staff::admin_scope::AdminScope;

pub fn router<S>() -> Router<S>
where
    S: Clone + Send + Sync + 'static,
{
    // `admin::router()` supplies the `/admin` prefix at the mount.
    Router::new()
        .route("/airhouse", get(list_fleet))
        .route("/airhouse/stats", get(stats))
        .route("/airhouse/monitor", get(monitor_overview))
        .route("/airhouse/monitor/tenants", get(monitor_tenants))
        .route("/airhouse/monitor/tenants/{tenant_id}", get(monitor_tenant))
        .route("/airhouse/monitor/activity", get(monitor_activity))
        .route("/airhouse/monitor/pods", get(monitor_pods))
        .route("/airhouse/monitor/maintenance", get(monitor_maintenance))
        .route(
            "/airhouse/activity/{query_id}/cancel",
            post(cancel_statement),
        )
        .route(
            "/workspaces/{workspace_id}/airhouse/provision",
            post(provision),
        )
        .route(
            "/workspaces/{workspace_id}/airhouse/rotate-sa",
            post(rotate_sa),
        )
        .route(
            "/workspaces/{workspace_id}/airhouse/limits",
            get(get_limits).put(put_limits),
        )
        .route(
            "/workspaces/{workspace_id}/airhouse/maintenance",
            get(get_maintenance).put(put_maintenance),
        )
        .route(
            "/workspaces/{workspace_id}/airhouse/maintenance/run",
            post(run_maintenance),
        )
        .route(
            "/workspaces/{workspace_id}/airhouse/diagnostics",
            get(get_diagnosis)
                .post(start_diagnosis)
                .delete(stop_diagnosis),
        )
}

async fn conn() -> Result<sea_orm::DatabaseConnection, StatusCode> {
    establish_connection().await.map_err(|e| {
        tracing::error!("airhouse admin: connect: {e}");
        StatusCode::INTERNAL_SERVER_ERROR
    })
}

/// The workspace's org, for the fence. A workspace that does not exist is a
/// 404 here rather than inside the handler, so the fence never runs against a
/// `None` it cannot interpret.
async fn workspace_org(
    db: &sea_orm::DatabaseConnection,
    workspace_id: Uuid,
) -> Result<Option<Uuid>, StatusCode> {
    use sea_orm::EntityTrait;
    entity::prelude::Workspaces::find_by_id(workspace_id)
        .one(db)
        .await
        .map_err(|e| {
            tracing::error!("airhouse admin: load workspace: {e}");
            StatusCode::INTERNAL_SERVER_ERROR
        })?
        .map(|w| w.org_id)
        .ok_or(StatusCode::NOT_FOUND)
}

/// Filtered, not refused: a bounded operator sees their workspaces rather than
/// an error. The lenient read-path answer, matching `apps::handlers`.
///
/// The scope goes INTO the query rather than being applied to its result — a
/// bounded operator was paying for every workspace on the deployment and then
/// throwing most of them away.
pub async fn list_fleet(
    AuthenticatedUserExtractor(user): AuthenticatedUserExtractor,
    scope: AdminScope,
) -> Result<Json<inner::AirhouseFleet>, StatusCode> {
    let org_scope = scope.org_vec();
    inner::list_fleet(&user, org_scope.as_deref()).await
}

/// Filtered like [`list_fleet`]: a bounded operator gets their own orgs'
/// tenants, and totals over those. Read-only, so nothing is audited.
pub async fn stats(
    AuthenticatedUserExtractor(user): AuthenticatedUserExtractor,
    scope: AdminScope,
) -> Result<Json<inner::AirhouseStats>, StatusCode> {
    let org_scope = scope.org_vec();
    inner::stats(&user, org_scope.as_deref()).await
}

/// The monitor endpoints answer from Airhouse's `/api/v1`, filtered like
/// [`stats`]: each takes the `AdminScope` the staff gate resolved, so a grant
/// that could not be read is refused rather than read as unbounded.
pub async fn monitor_overview(
    scope: AdminScope,
    Query(query): Query<OverviewQuery>,
) -> Result<Json<inner::OverviewPage>, StatusCode> {
    inner::monitor_overview(scope.org_vec().as_deref(), query.part).await
}

/// `?part=pods` asks for the quick part of the overview; see
/// [`inner::OverviewPart`]. An unknown part is a 400.
#[derive(Debug, Default, serde::Deserialize)]
pub struct OverviewQuery {
    #[serde(default)]
    part: inner::OverviewPart,
}

pub async fn monitor_tenants(scope: AdminScope) -> Result<Json<inner::TenantsPage>, StatusCode> {
    inner::monitor_tenants(scope.org_vec().as_deref()).await
}

pub async fn monitor_tenant(
    scope: AdminScope,
    Path(tenant_id): Path<String>,
) -> Result<Json<inner::TenantPage>, StatusCode> {
    inner::monitor_tenant(&tenant_id, scope.org_vec().as_deref()).await
}

pub async fn monitor_activity(scope: AdminScope) -> Result<Json<inner::ActivityPage>, StatusCode> {
    inner::monitor_activity(scope.org_vec().as_deref()).await
}

/// Pod counters belong to no tenant, so the scope filters nothing here. It is
/// still taken, so an unreadable grant is refused on this route as on the others.
pub async fn monitor_pods(_scope: AdminScope) -> Result<Json<inner::PodsPage>, StatusCode> {
    inner::monitor_pods().await
}

pub async fn monitor_maintenance(
    scope: AdminScope,
) -> Result<Json<inner::MaintenancePage>, StatusCode> {
    inner::monitor_maintenance(scope.org_vec().as_deref()).await
}

/// Audited, like every other staff mutation on this console.
///
/// This was the one that was not. Provisioning a warehouse
/// for a tenant you are acting on behalf of consumes a global tenant name
/// permanently and creates an external resource, from one unconfirmed click.
/// `/admin/audit` is where an operator goes to find out who did it.
pub async fn provision(
    user: oxy_surface_core::audit::RequestActor,
    scope: AdminScope,
    Path(workspace_id): Path<Uuid>,
) -> Result<Json<inner::AirhouseFleetRow>, (StatusCode, String)> {
    let db = conn().await.map_err(msg)?;
    let org_id = workspace_org(&db, workspace_id).await.map_err(msg)?;
    scope.require_opt(org_id).map_err(msg)?;

    let out = inner::provision(
        AuthenticatedUserExtractor(user.user.clone()),
        Path(workspace_id),
    )
    .await;
    // Best-effort: an audit write must never turn a successful provision into a
    // 500, and a failure is already logged at `error` by `record_best_effort`.
    let entry = audit::AuditEntry::for_request(&user, "airhouse.provisioned")
        .workspace(workspace_id)
        .target(
            "airhouse_tenant",
            workspace_id.to_string(),
            out.as_ref()
                .map(|Json(r)| r.tenant_id.clone())
                .unwrap_or_default(),
        )
        // The name this call ASKED for, recorded always — on the failure path
        // the target label is empty, and a `TenantNameTaken` is precisely when
        // an operator needs to know which name was attempted.
        //
        // Named `requested_`, not `tenant_name`: provisioning is idempotent, so
        // a workspace that already had a tenant comes back with whatever name
        // it was created under, which need not be the derived one. The name
        // that ended up in force is the target label above.
        .metadata(serde_json::json!({
            "requested_tenant_name": inner::tenant_name_for_workspace(workspace_id),
        }));
    let entry = match org_id {
        Some(org) => entry.org(org),
        None => entry,
    };
    // The reason the provision failed, not the fact that it did. "handler
    // returned an error" is the same string for a name collision, a 503 from an
    // unconfigured deployment, and a warehouse-side outage — three things an
    // operator reading `/admin/audit` needs to tell apart, and the audit row is
    // where they look precisely because the response is long gone.
    let entry = match out.as_ref() {
        Ok(_) => entry,
        Err((status, why)) => entry.failure(format!("{status}: {why}")),
    };
    audit::record_best_effort(&db, entry).await;

    out
}

/// The bearer-leak response: revoke the workspace's Airhouse service account and
/// mint a fresh one. This was `oxy admin airhouse rotate-sa`, which ran on an
/// operator's laptop with the deployment's database URL and Airhouse admin
/// token, and left no audit row.
///
/// Fenced and audited exactly as [`provision`] is. The audit names the old and
/// new account ids (never a bearer), and on failure the reason: a 502 after the
/// revoke means the old account is already dead, which is what the next
/// operator to read `/admin/audit` needs to know.
pub async fn rotate_sa(
    user: oxy_surface_core::audit::RequestActor,
    scope: AdminScope,
    Path(workspace_id): Path<Uuid>,
) -> Result<Json<inner::RotatedSa>, (StatusCode, String)> {
    let db = conn().await.map_err(msg)?;
    let org_id = workspace_org(&db, workspace_id).await.map_err(msg)?;
    scope.require_opt(org_id).map_err(msg)?;

    let out = inner::rotate_service_account(
        AuthenticatedUserExtractor(user.user.clone()),
        Path(workspace_id),
    )
    .await;
    let entry = audit::AuditEntry::for_request(&user, "airhouse.sa_rotated")
        .workspace(workspace_id)
        .target(
            "airhouse_service_account",
            workspace_id.to_string(),
            out.as_ref()
                .map(|Json(r)| r.new_sa_id.clone())
                .unwrap_or_default(),
        );
    let entry = match out.as_ref() {
        Ok(Json(r)) => entry.metadata(serde_json::json!({
            "old_sa_id": r.old_sa_id,
            "new_sa_id": r.new_sa_id,
        })),
        Err((status, why)) => entry.failure(format!("{status}: {why}")),
    };
    let entry = match org_id {
        Some(org) => entry.org(org),
        None => entry,
    };
    audit::record_best_effort(&db, entry).await;

    out
}

/// The workspace's tenant limits. Fenced exactly as [`rotate_sa`] is, on the
/// workspace's org, so a bounded operator cannot read another org's. Read-only,
/// so nothing is audited.
pub async fn get_limits(
    _user: oxy_surface_core::audit::RequestActor,
    scope: AdminScope,
    Path(workspace_id): Path<Uuid>,
) -> Result<Json<::airhouse::admin::limits::TenantLimits>, (StatusCode, String)> {
    let db = conn().await.map_err(msg)?;
    let org_id = workspace_org(&db, workspace_id).await.map_err(msg)?;
    scope.require_opt(org_id).map_err(msg)?;
    inner::get_limits(workspace_id).await.map(Json)
}

/// Replace the workspace's tenant limits: a limit left out or `null` returns to
/// the server default. Fenced and audited as [`rotate_sa`] is.
///
/// The audit row carries what was asked for always, and the override it
/// replaced and the one now in force when the engine took it; on failure, the
/// reason. A change that did not land is the row an operator reads next, to
/// learn whether the old limits still hold.
pub async fn put_limits(
    user: oxy_surface_core::audit::RequestActor,
    scope: AdminScope,
    Path(workspace_id): Path<Uuid>,
    Json(body): Json<inner::LimitsBody>,
) -> Result<Json<::airhouse::admin::limits::TenantLimits>, (StatusCode, String)> {
    let db = conn().await.map_err(msg)?;
    let org_id = workspace_org(&db, workspace_id).await.map_err(msg)?;
    scope.require_opt(org_id).map_err(msg)?;

    let requested: ::airhouse::admin::limits::LimitOverrides = body.into();
    let out = inner::put_limits(workspace_id, requested).await;
    let entry = limits_audit::limits_entry(&user, workspace_id, org_id, &requested, &out);
    audit::record_best_effort(&db, entry).await;

    out.map(|change| Json(change.now))
}

/// Whether the workspace's tenant maintenance is paused. Fenced as [`get_limits`]
/// is; read-only, so nothing is audited.
pub async fn get_maintenance(
    _user: oxy_surface_core::audit::RequestActor,
    scope: AdminScope,
    Path(workspace_id): Path<Uuid>,
) -> Result<Json<::airhouse::admin::maintenance::TenantMaintenance>, (StatusCode, String)> {
    let db = conn().await.map_err(msg)?;
    let org_id = workspace_org(&db, workspace_id).await.map_err(msg)?;
    scope.require_opt(org_id).map_err(msg)?;
    inner::get_maintenance(workspace_id).await.map(Json)
}

/// Pause the workspace's tenant maintenance, or resume it. Fenced and audited as
/// [`put_limits`] is. The engine records the staff member as who paused it.
pub async fn put_maintenance(
    user: oxy_surface_core::audit::RequestActor,
    scope: AdminScope,
    Path(workspace_id): Path<Uuid>,
    Json(body): Json<inner::MaintenanceBody>,
) -> Result<Json<::airhouse::admin::maintenance::TenantMaintenance>, (StatusCode, String)> {
    let db = conn().await.map_err(msg)?;
    let org_id = workspace_org(&db, workspace_id).await.map_err(msg)?;
    scope.require_opt(org_id).map_err(msg)?;

    let intent = maintenance_audit::Intent::of(&body);
    let out = inner::put_maintenance(workspace_id, body, user.user.label()).await;
    let entry = maintenance_audit::maintenance_entry(&user, workspace_id, org_id, &intent, &out);
    audit::record_best_effort(&db, entry).await;
    out.map(Json)
}

/// Move the workspace's tenant to the front of the next maintenance cycle (202;
/// nothing runs in the request). Fenced and audited as [`put_maintenance`] is.
pub async fn run_maintenance(
    user: oxy_surface_core::audit::RequestActor,
    scope: AdminScope,
    Path(workspace_id): Path<Uuid>,
) -> Result<
    (
        StatusCode,
        Json<::airhouse::admin::maintenance::TenantMaintenance>,
    ),
    (StatusCode, String),
> {
    let db = conn().await.map_err(msg)?;
    let org_id = workspace_org(&db, workspace_id).await.map_err(msg)?;
    scope.require_opt(org_id).map_err(msg)?;

    let out = inner::run_maintenance(workspace_id).await;
    let entry = maintenance_audit::maintenance_entry(
        &user,
        workspace_id,
        org_id,
        &maintenance_audit::Intent::Run,
        &out,
    );
    audit::record_best_effort(&db, entry).await;
    out.map(|state| (StatusCode::ACCEPTED, Json(state)))
}

/// Whether the workspace's tenant has structured engine logs on, on each pod.
/// Fenced as [`get_limits`] is; read-only, so nothing is audited.
pub async fn get_diagnosis(
    _user: oxy_surface_core::audit::RequestActor,
    scope: AdminScope,
    Path(workspace_id): Path<Uuid>,
) -> Result<Json<inner::Diagnosis>, (StatusCode, String)> {
    let db = conn().await.map_err(msg)?;
    let org_id = workspace_org(&db, workspace_id).await.map_err(msg)?;
    scope.require_opt(org_id).map_err(msg)?;
    inner::get_diagnosis(workspace_id).await.map(Json)
}

/// Turn the tenant's diagnosis logs on for `minutes` (5 by default, 30 at most), on
/// every pod that holds an instance of it. A second call restarts the clock. Fenced
/// and audited as [`put_limits`] is: the row records what each pod answered, and it
/// is a failure when no pod took it.
pub async fn start_diagnosis(
    user: oxy_surface_core::audit::RequestActor,
    scope: AdminScope,
    Path(workspace_id): Path<Uuid>,
    body: Option<Json<inner::DiagnosisRequest>>,
) -> Result<Json<inner::Diagnosis>, (StatusCode, String)> {
    let db = conn().await.map_err(msg)?;
    let org_id = workspace_org(&db, workspace_id).await.map_err(msg)?;
    scope.require_opt(org_id).map_err(msg)?;

    let minutes = body.and_then(|Json(b)| b.minutes);
    let out = inner::start_diagnosis(workspace_id, minutes).await;
    let entry = diagnosis_audit::diagnosis_entry(
        &user,
        workspace_id,
        org_id,
        diagnosis_audit::Intent::On { minutes },
        &out,
    );
    audit::record_best_effort(&db, entry).await;
    out.map(Json)
}

/// Turn the tenant's diagnosis logs off, on every pod. Idempotent. Fenced and audited
/// as [`start_diagnosis`] is.
pub async fn stop_diagnosis(
    user: oxy_surface_core::audit::RequestActor,
    scope: AdminScope,
    Path(workspace_id): Path<Uuid>,
) -> Result<Json<inner::Diagnosis>, (StatusCode, String)> {
    let db = conn().await.map_err(msg)?;
    let org_id = workspace_org(&db, workspace_id).await.map_err(msg)?;
    scope.require_opt(org_id).map_err(msg)?;

    let out = inner::stop_diagnosis(workspace_id).await;
    let entry = diagnosis_audit::diagnosis_entry(
        &user,
        workspace_id,
        org_id,
        diagnosis_audit::Intent::Off,
        &out,
    );
    audit::record_best_effort(&db, entry).await;
    out.map(Json)
}

/// Cancel one running statement, on the pod that runs it.
///
/// Fenced on the tenant's org, as [`rotate_sa`] is on the workspace's: a tenant
/// Oxy has no row for is reached only by an unbounded grant, and an operator
/// with no reach gets the same 404 an unknown statement would. Audited either
/// way. A cancel that failed is the row an operator needs, because the next
/// question is whether the statement is still running.
pub async fn cancel_statement(
    user: oxy_surface_core::audit::RequestActor,
    scope: AdminScope,
    Path(query_id): Path<String>,
    Json(req): Json<inner::CancelRequest>,
) -> Result<Json<inner::Cancelled>, (StatusCode, String)> {
    let owner = inner::tenant_owner(&req.tenant).await?;
    scope
        .require_opt(owner.and_then(|o| o.org_id))
        .map_err(msg)?;

    let out = inner::cancel_statement(&query_id, &req).await;
    let entry = audit::AuditEntry::for_request(&user, "airhouse.statement_cancelled")
        .target("airhouse_statement", query_id.clone(), req.tenant.clone())
        .metadata(serde_json::json!({ "tenant": req.tenant, "pod": req.pod }));
    let entry = match out.as_ref() {
        Ok(done) => entry.metadata(serde_json::json!({
            "tenant": done.tenant,
            "pod": done.pod,
            "state": done.state,
        })),
        Err((status, why)) => entry.failure(format!("{status}: {why}")),
    };
    let entry = match owner {
        Some(o) => {
            let entry = entry.workspace(o.workspace_id);
            match o.org_id {
                Some(org) => entry.org(org),
                None => entry,
            }
        }
        None => entry,
    };
    // Best-effort, as for provision: an audit write never turns a delivered
    // cancel into a 500.
    match conn().await {
        Ok(db) => audit::record_best_effort(&db, entry).await,
        Err(_) => tracing::error!("airhouse cancel: no database to audit on"),
    }
    out.map(Json)
}

/// 404 is the fence's deliberate answer — an operator with no reach must not
/// learn the workspace exists — so the message must not contradict the status.
///
/// Paired per status rather than a blanket "not found": a `DbErr` inside
/// `workspace_org` is a 500, and calling that "not found" turns an outage into
/// a missing workspace.
fn msg(s: StatusCode) -> (StatusCode, String) {
    let body = match s {
        StatusCode::NOT_FOUND => "not found",
        StatusCode::INTERNAL_SERVER_ERROR => "internal error",
        _ => "request rejected",
    };
    (s, body.to_string())
}
