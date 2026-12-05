//! A build's declared migrations, read from its manifest and, for a build
//! already stored, from its bundle.
//!
//! `app_migrations` owns the plan and names no manifest or build store: the
//! functions here read the manifest block (`crate::manifest`) and the stored
//! files (`crate::build_store`) and hand `app_migrations::plan` the declared
//! directory. A publish declares from the bundle it holds; every other move of
//! production's pointer reads the files back out of the build store and
//! declares them by the very same functions: the same files, the same
//! checksums, the same rules. A build whose manifest declares no migrations
//! reads nothing from the store.

use std::collections::BTreeSet;

use entity::app_builds;

use crate::app_migrations::declared::StoredMigrations;
use crate::app_migrations::plan::{self, DeclaredDir};
use crate::app_migrations::types::{DeclaredMigration, MigrationError};
use crate::build_store as store;
use crate::manifest::{OxyAppMigrationsConfig, airhouse_migrations_config, migrations_config};

fn declared_dir(cfg: Result<Option<OxyAppMigrationsConfig>, String>) -> DeclaredDir {
    cfg.map(|c| c.map(|c| c.dir))
}

/// The bundle's `migrations` block resolved and its `*.sql` files pulled out
/// ([`plan::declare`]), read from `manifest_json`.
pub fn declare(
    manifest_json: Option<&serde_json::Value>,
    files: &[(String, Vec<u8>)],
) -> Result<Vec<DeclaredMigration>, MigrationError> {
    plan::declare(declared_dir(migrations_config(manifest_json)), files)
}

/// The bundle's `airhouseMigrations` ([`plan::declare_airhouse`]), read from
/// `manifest_json`.
pub fn declare_airhouse(
    manifest_json: Option<&serde_json::Value>,
    files: &[(String, Vec<u8>)],
    app_slug: &str,
) -> Result<Vec<DeclaredMigration>, MigrationError> {
    plan::declare_airhouse(
        declared_dir(airhouse_migrations_config(manifest_json)),
        files,
        app_slug,
    )
}

/// The migrations `build` declares, read from its stored bundle. An `Err` is
/// the manifest's or the store's: a malformed block, a directory with no
/// `.sql` file, an edited file's bytes failing the Airhouse rules, or a store
/// that cannot be read (`Infra`, retryable).
pub async fn declared_in_build(
    build: &app_builds::Model,
    app_slug: &str,
) -> Result<StoredMigrations, MigrationError> {
    let manifest = build.manifest_json.as_ref();
    let dirs: BTreeSet<String> = [
        migrations_config(manifest).ok().flatten().map(|c| c.dir),
        airhouse_migrations_config(manifest)
            .ok()
            .flatten()
            .map(|c| c.dir),
    ]
    .into_iter()
    .flatten()
    .collect();
    let mut files = Vec::new();
    for dir in &dirs {
        let listed = store::files_under(build.app_id, &build.build_id, dir, ".sql")
            .await
            .map_err(|e| MigrationError::Infra {
                filename: String::new(),
                message: format!("the build's migrations could not be read back ({e})"),
            })?;
        files.extend(listed);
    }
    Ok(StoredMigrations {
        oltp: plan::declare(declared_dir(migrations_config(manifest)), &files)?,
        airhouse: plan::declare_airhouse(
            declared_dir(airhouse_migrations_config(manifest)),
            &files,
            app_slug,
        )?,
    })
}

#[cfg(test)]
mod tests {
    use uuid::Uuid;

    use super::*;

    /// A build that declares nothing reads nothing: no manifest, no store.
    #[tokio::test]
    async fn a_build_with_no_migrations_block_reads_no_store() {
        // A build id the store refuses: had anything been read, this errs.
        let build: app_builds::Model = serde_json::from_value(serde_json::json!({
            "id": Uuid::nil(),
            "app_id": Uuid::nil(),
            "build_id": "../escape",
            "s3_prefix": "",
            "manifest_json": { "functions": {} },
            "created_at": chrono::Utc::now().fixed_offset(),
            "published_by": null,
            "published_via": null,
            "source_repo": null,
            "commit_sha": null,
            "source_branch": null,
            "validation_status": "passed",
            "validation_detail": null,
            "semantic_revision_id": null,
        }))
        .expect("an app_builds row");
        let declared = declared_in_build(&build, "store-ops")
            .await
            .expect("nothing to read");
        assert_eq!(declared, StoredMigrations::default());
    }
}

#[cfg(test)]
mod manifest_tests {
    use super::*;

    /// The common case: an app with no tables declares nothing and pays
    /// nothing. If this ever became an error, every existing app would stop
    /// publishing.
    #[test]
    fn a_manifest_with_no_block_declares_no_migrations() {
        let m = serde_json::json!({ "schemaVersion": 2, "slug": "demo" });
        assert!(migrations_config(Some(&m)).expect("parse").is_none());
        assert!(migrations_config(None).expect("parse").is_none());
    }

    #[test]
    fn a_declared_dir_is_read() {
        let m = serde_json::json!({
            "schemaVersion": 2,
            "slug": "demo",
            "migrations": { "dir": "migrations" }
        });
        let cfg = migrations_config(Some(&m))
            .expect("parse")
            .expect("present");
        assert_eq!(cfg.dir, "migrations");
    }

    /// A present-but-broken block must NOT read as "no migrations" — that
    /// ships code without its tables, which is the whole bug. Unlike the
    /// retention block, whose parse failure safely means "nothing expires".
    #[test]
    fn a_malformed_block_is_an_error_not_an_absence() {
        for bad in [
            serde_json::json!({ "migrations": {} }),
            serde_json::json!({ "migrations": "migrations" }),
            serde_json::json!({ "migrations": { "directory": "migrations" } }),
            serde_json::json!({ "migrations": [] }),
        ] {
            let e = migrations_config(Some(&bad)).expect_err(&format!("must refuse {bad}"));
            assert!(e.contains("dir"), "must say what it wanted: {e}");
        }
    }

    /// An explicit `null` is a generator emitting an unset optional, not a
    /// malformed block.
    #[test]
    fn an_explicit_null_block_declares_nothing() {
        let m = serde_json::json!({ "migrations": serde_json::Value::Null });
        assert!(migrations_config(Some(&m)).expect("parse").is_none());
    }
}
