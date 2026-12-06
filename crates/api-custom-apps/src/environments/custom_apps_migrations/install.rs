//! A catalog install's OLTP store (`internal-docs/catalog-apps.md` §2.1).
//!
//! Every install of a catalog app keeps its records in its own org's OLTP,
//! under the writer named after the catalog app
//! (`oxy_oltp::catalog_writer::catalog_writer_name`). Installing applies the
//! catalog app's production migrations to it; every production release of the
//! catalog app applies them again, to each install.
//!
//! The store is a paid provider resource, provisioned per org by an operator
//! (`oxyc oltp provision`), never by this module: an install into an org
//! without one waits for it (`needs_store`), and a release skips it.
//!
//! The ledger is the store's, not the install row's: recorded under the
//! catalog app with target `install:<org id>`
//! ([`MigrationTarget::Install`]). The store outlives any one install row
//! (deleting an install keeps its data), so a reinstall, or a second install
//! of the app in the same org, finds what the store already holds rather than
//! applying `0001` again.
//!
//! The files are the catalog build's, read from its bundle once per release:
//! an install has none of its own.
//!
//! Each install's outcome is recorded (`oxy_custom_apps::catalog::install_state`,
//! §2.6): an install whose store did not take a release keeps serving the
//! build it had, and one whose org has no store yet waits for an operator.

use entity::{app_builds, apps};
use oxy_oltp::schema::WriterRef;
use sea_orm::{DatabaseConnection, DbErr, EntityTrait};
use tracing::{info, warn};
use uuid::Uuid;

use super::apply::{PromoteFiles, Store, apply_as, nothing_pending};
use super::types::{Applied, DeclaredMigration, MigrationError, MigrationTarget};
use oxy_custom_apps::declared_migrations::declared_in_build;

/// The release one or more installs are brought to: the catalog app, the
/// build its production serves, and the OLTP files that build declares.
struct Release {
    catalog_app_id: Uuid,
    build_pk: Uuid,
    declared: Vec<DeclaredMigration>,
}

impl Release {
    /// `build` of `catalog`, its files read from the build's bundle.
    async fn of(catalog: &apps::Model, build: &app_builds::Model) -> Result<Self, MigrationError> {
        Ok(Self {
            catalog_app_id: catalog.id,
            build_pk: build.id,
            declared: declared_in_build(build, &catalog.slug).await?.oltp,
        })
    }
}

/// Bring the store of `install` to `release`: nothing when its ledger holds
/// every file (no tenant connection), refused when the org has no store, else
/// what is pending, applied as the install's writer.
async fn migrate_install(
    db: &DatabaseConnection,
    install: &apps::Model,
    release: &Release,
) -> Result<Applied, MigrationError> {
    if release.declared.is_empty() {
        return Ok(Applied::default());
    }
    let target = MigrationTarget::Install(install.org_id);
    let declared = &release.declared;
    if let Some(done) = nothing_pending(db, release.catalog_app_id, declared, &target).await? {
        return Ok(done);
    }
    let writer = install_writer(release.catalog_app_id)?;
    require_provisioned(db, install, &writer).await?;
    let store = Store {
        app_id: release.catalog_app_id,
        org_id: install.org_id,
        writer: &writer,
        target,
    };
    let files = PromoteFiles {
        declared,
        captures_changes: false,
    };
    apply_as(db, store, release.build_pk, files).await
}

/// [`migrate_install`] for an install of a listed catalog app with a
/// production build, to that build's files: what installing, a refresh and the
/// sweep do. Production is the catalog app's own pointer, never the build a
/// failed install is pinned to. Nothing for any other row.
pub async fn migrate_new_install(
    db: &DatabaseConnection,
    install: &apps::Model,
) -> Result<Applied, MigrationError> {
    if !oxy_custom_apps::source::is_catalog_install(install) {
        return Ok(Applied::default());
    }
    // The catalog app's production itself, not what the install serves: a
    // failed install is pinned to its last good build, and bringing it up to
    // date means taking production's files.
    let Ok(oxy_custom_apps::source::AppSource::Catalog {
        catalog_app_id: catalog_id,
    }) = oxy_custom_apps::source::AppSource::from_model(install)
    else {
        return Ok(Applied::default());
    };
    if oxy_custom_apps::catalog::listing(db, catalog_id)
        .await
        .map_err(lookup_failed)?
        .is_none()
    {
        return Ok(Applied::default());
    }
    let Some(build_id) = oxy_custom_apps::environments::fixed_pointers(db, catalog_id)
        .await
        .map_err(lookup_failed)?
        .production
    else {
        return Ok(Applied::default());
    };
    let Some((catalog, build)) = catalog_and_build(db, catalog_id, build_id)
        .await
        .map_err(lookup_failed)?
    else {
        return Ok(Applied::default());
    };
    let release = Release::of(&catalog, &build).await?;
    migrate_install(db, install, &release).await
}

/// [`migrate_install`] for every install of `catalog_app_id`, as its
/// production pointer moves to `build_pk`; nothing for an app that is not
/// listed. Run where the catalog app's own migrations run, before the move,
/// so an install's tables are there when its build is. The files are read
/// once, and an install whose ledger already holds them costs one
/// control-plane read. One install's failure does not stop the others or the
/// release: it is logged and returned, and that install keeps the tables it
/// had until the next release applies again.
pub async fn migrate_installs(
    db: &DatabaseConnection,
    catalog_app_id: Uuid,
    build_pk: Uuid,
) -> Vec<(Uuid, MigrationError)> {
    let (release, installs) = match load(db, catalog_app_id, build_pk).await {
        Ok(Some(loaded)) => loaded,
        Ok(None) => return Vec::new(),
        Err(e) => {
            warn!(catalog_app_id = %catalog_app_id, error = %e, "could not load a catalog app's installs to migrate");
            return Vec::new();
        }
    };
    // What production serves before this release moves it: where an install
    // whose store does not take the release stays meanwhile (§2.6).
    let previous = previous_production(db, catalog_app_id, build_pk).await;
    let mut failed = Vec::new();
    for install in &installs {
        let outcome = migrate_install(db, install, &release).await;
        if let Err(e) = record_outcome(db, install, catalog_app_id, previous, &outcome).await {
            warn!(install_id = %install.id, error = %e, "could not record a catalog install's store state");
        }
        match outcome {
            Ok(applied) => info!(
                install_id = %install.id, catalog_app_id = %catalog_app_id, applied = applied.applied.len(),
                "migrated a catalog install's store"
            ),
            Err(e) => {
                warn!(install_id = %install.id, catalog_app_id = %catalog_app_id, error = %e, "a catalog install's store did not migrate");
                failed.push((install.id, e));
            }
        }
    }
    failed
}

/// The catalog app's production build before `build_pk` replaces it; `None`
/// on its first release, or when the pointer has already moved.
async fn previous_production(
    db: &DatabaseConnection,
    catalog_app_id: Uuid,
    build_pk: Uuid,
) -> Option<Uuid> {
    oxy_custom_apps::environments::fixed_pointers(db, catalog_app_id)
        .await
        .ok()
        .and_then(|pointers| pointers.production)
        .filter(|previous| *previous != build_pk)
}

/// Where `install` stands after a release: `Ready` and unpinned when its store
/// took the files; `NeedsStore` when the org has no store yet; else `Failed`,
/// serving the build it had (its pin, or production before this release).
async fn record_outcome(
    db: &DatabaseConnection,
    install: &apps::Model,
    catalog_app_id: Uuid,
    previous: Option<Uuid>,
    outcome: &Result<Applied, MigrationError>,
) -> Result<(), DbErr> {
    use oxy_custom_apps::catalog::install_state::{StoreState, record, state_of};
    let Err(e) = outcome else {
        return record(db, install, StoreState::Ready, None, None).await;
    };
    let pinned = state_of(db, install.id)
        .await?
        .and_then(|row| row.pinned_build_id);
    if has_store(db, install, catalog_app_id).await {
        let pin = pinned.or(previous);
        record(db, install, StoreState::Failed, pin, Some(e.to_string())).await
    } else {
        record(db, install, StoreState::NeedsStore, pinned, None).await
    }
}

/// Whether `install`'s org has the store its catalog app's writer names. A
/// read that fails counts as having one, so the failure is shown, not hidden
/// as a store still to provision. A private copy of the console's
/// (`catalog_installs::store`), so the migrations name no console code when
/// they go with the environments (custom-apps split C6-prep). Change both
/// together.
async fn has_store(db: &DatabaseConnection, install: &apps::Model, catalog_app_id: Uuid) -> bool {
    let Ok(writer) = oxy_shared::oltp_writer::WriterRef::app(
        oxy_shared::oltp_writer::catalog_writer_name(catalog_app_id),
    ) else {
        return true;
    };
    oxy_oltp::resolver::writer_is_provisioned(db, install.org_id, &writer)
        .await
        .unwrap_or(true)
}

/// The listed catalog app's release and its installs; `None` when the app is
/// not listed, has none, or its build declares no OLTP files.
async fn load(
    db: &DatabaseConnection,
    catalog_app_id: Uuid,
    build_pk: Uuid,
) -> Result<Option<(Release, Vec<apps::Model>)>, MigrationError> {
    let listed = oxy_custom_apps::catalog::listing(db, catalog_app_id)
        .await
        .map_err(lookup_failed)?;
    if listed.is_none() {
        return Ok(None);
    }
    let installs = oxy_custom_apps::catalog::installs_of(db, catalog_app_id)
        .await
        .map_err(lookup_failed)?;
    if installs.is_empty() {
        return Ok(None);
    }
    let Some((catalog, build)) = catalog_and_build(db, catalog_app_id, build_pk)
        .await
        .map_err(lookup_failed)?
    else {
        return Ok(None);
    };
    let release = Release::of(&catalog, &build).await?;
    Ok((!release.declared.is_empty()).then_some((release, installs)))
}

async fn catalog_and_build(
    db: &DatabaseConnection,
    catalog_app_id: Uuid,
    build_pk: Uuid,
) -> Result<Option<(apps::Model, app_builds::Model)>, DbErr> {
    let catalog = apps::Entity::find_by_id(catalog_app_id).one(db).await?;
    let build = app_builds::Entity::find_by_id(build_pk).one(db).await?;
    Ok(catalog.zip(build))
}

fn lookup_failed(e: DbErr) -> MigrationError {
    MigrationError::Infra {
        filename: String::new(),
        message: format!("could not read the catalog app's release: {e}"),
    }
}

fn install_writer(catalog_app_id: Uuid) -> Result<WriterRef, MigrationError> {
    WriterRef::app(oxy_oltp::catalog_writer::catalog_writer_name(
        catalog_app_id,
    ))
    .map_err(|e| MigrationError::NoSchema(e.to_string()))
}

/// The install's store exists in its org, or the refusal naming the command
/// that makes it: provisioning is an operator's step, never this module's.
async fn require_provisioned(
    db: &DatabaseConnection,
    install: &apps::Model,
    writer: &WriterRef,
) -> Result<(), MigrationError> {
    let provisioned = oxy_oltp::resolver::writer_is_provisioned(db, install.org_id, writer)
        .await
        .map_err(|e| MigrationError::Infra {
            filename: String::new(),
            message: format!("could not read the org's OLTP stores: {e}"),
        })?;
    if provisioned {
        return Ok(());
    }
    Err(MigrationError::Infra {
        filename: String::new(),
        message: format!(
            "the org has no OLTP store for this app yet; an operator provisions it with \
             `oxyc oltp provision --org {} --writer {writer}`",
            install.org_id
        ),
    })
}
