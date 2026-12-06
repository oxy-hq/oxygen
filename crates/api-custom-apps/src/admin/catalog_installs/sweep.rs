//! The built-in apps' reconciler (`internal-docs/catalog-apps.md` §2.6): every
//! org with a workspace gets each *Default* app, and every install waiting on
//! its store, or failed, is brought to production once more.
//!
//! It reads the control plane, and opens an org's store only for an install
//! that is not `ready` and whose store exists. Nothing here provisions one.

use std::time::Duration;

use entity::{apps, catalog_apps, catalog_install_state, workspaces};
use oxy_custom_apps::catalog::install_state::StoreState;
use oxy_host_dispatch::fleet_claim::run_claimed;
use sea_orm::{ColumnTrait, DatabaseConnection, DbErr, EntityTrait, QueryFilter, QuerySelect};
use tokio_util::sync::CancellationToken;
use tracing::{info, warn};
use uuid::Uuid;

use super::{Ensured, ensure_install, refresh_store};

pub const SWEEP_JOB: &str = "catalog_installs_sweep";
pub const SWEEP_INTERVAL: Duration = Duration::from_secs(300);

/// What a pass did.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct SweepReport {
    /// New installs.
    pub installed: u32,
    /// Installs a refresh made `ready`.
    pub refreshed: u32,
    /// Orgs left without one (no workspace, both slugs taken, an error).
    pub skipped: u32,
}

impl std::ops::AddAssign for SweepReport {
    fn add_assign(&mut self, other: Self) {
        self.installed += other.installed;
        self.refreshed += other.refreshed;
        self.skipped += other.skipped;
    }
}

/// One pass: install every default app where it is missing, then refresh every
/// install that is not `ready`.
pub async fn sweep_once(db: &DatabaseConnection) -> Result<SweepReport, DbErr> {
    let mut report = SweepReport::default();
    let defaults = catalog_apps::Entity::find()
        .filter(catalog_apps::Column::IsDefault.eq(true))
        .all(db)
        .await?;
    for listing in defaults {
        let Some(app) = apps::Entity::find_by_id(listing.app_id).one(db).await? else {
            continue;
        };
        report += install_default_everywhere(db, &app).await?;
    }
    report.refreshed += refresh_waiting(db).await?;
    Ok(report)
}

/// Install `catalog` in every org that has a workspace and no install of it,
/// its publisher's own org aside (it holds the app itself).
pub async fn install_default_everywhere(
    db: &DatabaseConnection,
    catalog: &apps::Model,
) -> Result<SweepReport, DbErr> {
    let mut report = SweepReport::default();
    let installed: std::collections::HashSet<Uuid> =
        oxy_custom_apps::catalog::installs_of(db, catalog.id)
            .await?
            .into_iter()
            .map(|install| install.org_id)
            .collect();
    for org_id in orgs_with_a_workspace(db).await? {
        if org_id == catalog.org_id || installed.contains(&org_id) {
            continue;
        }
        match ensure_install(db, catalog, org_id).await {
            Ok(Ensured::Created(_)) => report.installed += 1,
            Ok(Ensured::Existing(_)) => {}
            Ok(Ensured::NoWorkspace | Ensured::SlugTaken) => report.skipped += 1,
            Err(e) => {
                warn!(%org_id, catalog_app_id = %catalog.id, error = %e, "could not install a default app");
                report.skipped += 1;
            }
        }
    }
    Ok(report)
}

/// Every org that has at least one workspace.
pub(crate) async fn orgs_with_a_workspace(db: &DatabaseConnection) -> Result<Vec<Uuid>, DbErr> {
    let orgs: Vec<Option<Uuid>> = workspaces::Entity::find()
        .select_only()
        .column(workspaces::Column::OrgId)
        .filter(workspaces::Column::OrgId.is_not_null())
        .distinct()
        .into_tuple()
        .all(db)
        .await?;
    Ok(orgs.into_iter().flatten().collect())
}

/// Refresh every install whose store is not `ready`; how many became so. One
/// still waiting for its store costs a control-plane read; only one whose store
/// now exists, or that failed, reads the release's files.
async fn refresh_waiting(db: &DatabaseConnection) -> Result<u32, DbErr> {
    let waiting = catalog_install_state::Entity::find()
        .filter(catalog_install_state::Column::Store.ne(StoreState::Ready.as_str()))
        .all(db)
        .await?;
    let mut refreshed = 0;
    for row in waiting {
        let Some(install) = apps::Entity::find_by_id(row.install_id).one(db).await? else {
            continue;
        };
        // Still no store: one control-plane read, not the bundle's files.
        if StoreState::parse(&row.store) == Some(StoreState::NeedsStore)
            && !crate::environments::catalog_store::has_store(db, &install, row.catalog_app_id)
                .await
        {
            continue;
        }
        match refresh_store(db, &install).await {
            Ok(StoreState::Ready) => refreshed += 1,
            Ok(_) => {}
            Err(e) => {
                warn!(install_id = %install.id, error = %e, "could not refresh a catalog install's store")
            }
        }
    }
    Ok(refreshed)
}

/// Run [`sweep_once`] once per [`SWEEP_INTERVAL`] across the fleet until
/// shutdown; the fleet claim lets one replica sweep per interval.
pub fn spawn_sweep(db: DatabaseConnection, shutdown: CancellationToken) {
    let pass_db = db.clone();
    tokio::spawn(run_claimed(
        db,
        SWEEP_JOB,
        SWEEP_INTERVAL,
        shutdown.cancelled_owned(),
        move || {
            let db = pass_db.clone();
            async move {
                match sweep_once(&db).await {
                    Ok(report) if report != SweepReport::default() => {
                        info!(?report, "catalog installs sweep");
                    }
                    Ok(_) => {}
                    Err(e) => warn!(error = %e, "catalog installs sweep failed"),
                }
            }
        },
    ));
}
