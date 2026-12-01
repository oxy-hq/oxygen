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
//! without one is refused, naming the command, and a release skips it.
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

use entity::{app_builds, apps};
use oxy_oltp::schema::WriterRef;
use sea_orm::{DatabaseConnection, DbErr, EntityTrait};
use tracing::{info, warn};
use uuid::Uuid;

use super::apply::{PromoteFiles, Store, apply_as, nothing_pending};
use super::{Applied, DeclaredMigration, MigrationError, MigrationTarget, declared_in_build};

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

/// [`migrate_install`] for a row just created, when it is an install of a
/// catalog app with a production build: what installing does before the org
/// can use it. Nothing for any other row.
pub(crate) async fn migrate_new_install(
    db: &DatabaseConnection,
    install: &apps::Model,
) -> Result<Applied, MigrationError> {
    if !oxy_custom_apps::source::is_catalog_install(install) {
        return Ok(Applied::default());
    }
    let (catalog_id, resolved) = oxy_custom_apps::catalog::resolve_serving_environment(
        db,
        install,
        &oxy_shared::custom_app_environment::AppEnvironment::Production,
    )
    .await
    .map_err(lookup_failed)?;
    let Some(build_id) = resolved.build_id else {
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
pub(crate) async fn migrate_installs(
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
    let mut failed = Vec::new();
    for install in &installs {
        match migrate_install(db, install, &release).await {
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
