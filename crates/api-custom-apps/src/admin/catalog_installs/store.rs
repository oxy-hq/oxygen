//! Whether a catalog app's install has the OLTP store its writer names: a read
//! of the store's role registry (`oxy_oltp::resolver`). The refresh and the
//! sweep ask it. A private copy: the migrations, which go with the
//! environments when they are cut out, keep their own
//! (`custom_apps_migrations::install`), so neither crate names the other
//! (custom-apps split C6-prep). Change both together.

use entity::apps;
use sea_orm::DatabaseConnection;
use uuid::Uuid;

/// Whether `install`'s org has the store its catalog app's writer names. A
/// read that fails counts as having one, so the failure is shown, not hidden
/// as a store still to provision.
pub(crate) async fn has_store(
    db: &DatabaseConnection,
    install: &apps::Model,
    catalog_app_id: Uuid,
) -> bool {
    let Ok(writer) = oxy_shared::oltp_writer::WriterRef::app(
        oxy_shared::oltp_writer::catalog_writer_name(catalog_app_id),
    ) else {
        return true;
    };
    oxy_oltp::resolver::writer_is_provisioned(db, install.org_id, &writer)
        .await
        .unwrap_or(true)
}
