//! An install's store, brought to its catalog app's production files.

use entity::apps;
use oxy_custom_apps::catalog::install_state::{self, StoreState};
use oxy_custom_apps::source::AppSource;
use sea_orm::{DatabaseConnection, DbErr};
use tracing::warn;
use uuid::Uuid;

/// Apply what `install`'s store lacks of its catalog app's production files,
/// and record where it stands:
///
/// - `Ready` when it holds them all (a release with no OLTP files needs no
///   store), unpinning it;
/// - `NeedsStore` when the org has no store for the app yet: an operator
///   provisions it (`oxyc oltp provision`, or the Catalog page);
/// - `Failed` with the error when an apply failed; it keeps any pin it had.
///
/// `Err` only when the control plane could not be read or written.
pub async fn refresh_store(
    db: &DatabaseConnection,
    install: &apps::Model,
) -> Result<StoreState, DbErr> {
    let Ok(AppSource::Catalog { catalog_app_id }) = AppSource::from_model(install) else {
        return Ok(StoreState::Ready);
    };
    let outcome = crate::custom_apps_migrations::migrate_new_install(db, install).await;
    let (state, pinned, error) = match outcome {
        Ok(_) => (StoreState::Ready, None, None),
        Err(e) => {
            let previous = install_state::state_of(db, install.id).await?;
            let pinned = previous.and_then(|row| row.pinned_build_id);
            if has_store(db, install, catalog_app_id).await {
                warn!(install_id = %install.id, error = %e, "a catalog install's store did not migrate");
                (StoreState::Failed, pinned, Some(e.to_string()))
            } else {
                (StoreState::NeedsStore, pinned, None)
            }
        }
    };
    install_state::record(db, install, state, pinned, error).await?;
    Ok(state)
}

/// Whether `install`'s org has the store its catalog app's writer names. A
/// read that fails counts as having one, so the failure is shown, not hidden
/// as a store still to provision.
pub(crate) async fn has_store(
    db: &DatabaseConnection,
    install: &apps::Model,
    catalog_app_id: Uuid,
) -> bool {
    let Ok(writer) = oxy_oltp::schema::WriterRef::app(
        oxy_oltp::catalog_writer::catalog_writer_name(catalog_app_id),
    ) else {
        return true;
    };
    oxy_oltp::resolver::writer_is_provisioned(db, install.org_id, &writer)
        .await
        .unwrap_or(true)
}
