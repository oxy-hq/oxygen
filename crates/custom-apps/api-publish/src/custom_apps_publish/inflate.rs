//! The inflate stage: decompress and check the bundle, and lift out of it
//! everything later stages need — the manifest, the functions, the declared
//! migrations, the entry bytes to warm the cache with — before `files` moves
//! into the store. Nothing is written.

use axum::body::Bytes;
use oxy_custom_apps::manifest::{OltpChangesConfig, oltp_changes_from_manifest};
use oxy_custom_apps::publisher::{ManifestChecks, Publisher as PublishSteps};
use sea_orm::DatabaseConnection;

use super::admit::Admitted;
use super::{
    PublishError, PublishInput, asset_manifest, check_decisions, check_declared_functions,
    check_events, check_notification_catalogue, check_table_watches, check_widgets, function_specs,
    parse_embedded_manifest, precompress, staging, unpack_tar_gz,
};
use oxy_custom_apps::app_migrations::types::{DeclaredMigration, MigrationError};
use oxy_custom_apps::declared_migrations::{declare, declare_airhouse};

/// The bundle, inflated and checked.
pub(super) struct Inflated {
    pub files: Vec<(String, Vec<u8>)>,
    pub index_bytes: Option<Bytes>,
    pub manifest_json: Option<serde_json::Value>,
    pub fn_specs: Vec<(String, serde_json::Value)>,
    pub declared_migrations: Vec<DeclaredMigration>,
    pub declared_airhouse: Vec<DeclaredMigration>,
    /// The `oltpChanges` block, read strictly: the tables a production promote
    /// installs change capture on. `None` when the manifest declares none.
    pub declared_oltp_changes: Option<OltpChangesConfig>,
    pub asset_manifest: asset_manifest::AssetManifest,
    pub seed_entries: Vec<(String, Bytes)>,
    /// The publish's own warnings, in the order they are answered.
    pub warnings: Vec<String>,
}

type Files = Vec<(String, Vec<u8>)>;

/// The bundle's own advisory warnings, never a gate: an oversized card image
/// only slows the home page, and a `mask`/`block` selector the build drops
/// hides nothing, which only the author can fix.
fn bundle_warnings(files: &Files, manifest_json: Option<&serde_json::Value>) -> Vec<String> {
    let art = oxy_custom_apps::bundle_validation::oversized_art_warning(files, manifest_json);
    let insights = manifest_json
        .map(oxy_custom_apps::insights::selector_warnings)
        .unwrap_or_default();
    art.into_iter().chain(insights).collect()
}

/// See the module docs. `input.tarball` is taken: it is not used afterwards.
pub(super) async fn inflate(
    (db, steps): (&DatabaseConnection, &PublishSteps),
    input: &mut PublishInput,
    admitted: &Admitted,
) -> Result<Inflated, PublishError> {
    let files = unpack_off_runtime(std::mem::take(&mut input.tarball)).await?;
    // Fast deploy validation (gate 1): the known blank-screen causes as an
    // actionable 422 BEFORE storing the build.
    oxy_custom_apps::bundle_validation::validate_bundle(
        &files,
        &admitted.org.slug,
        &input.app_slug,
    )
    .map_err(PublishError::Invalid)?;
    let index_bytes = files
        .iter()
        .find(|(p, _)| p == "index.html")
        .map(|(_, b)| Bytes::from(b.clone()));
    // The bundle's own oxy-app.json is captured into the build row so the
    // manifest resolver reads it from the DB; the multipart `manifest` field
    // is the fallback. A present-but-unparseable oxy-app.json is a hard error,
    // never a silent function-less publish.
    let manifest_json = parse_embedded_manifest(&files)?.or_else(|| input.manifest.clone());
    // Every declared function must be validly named and ship its bundled JS,
    // checked before the row or a single byte is written.
    let fn_specs = function_specs(manifest_json.as_ref());
    let catalogue_warnings = check_manifest(
        (db, &*steps.manifest_checks),
        (input, admitted),
        manifest_json.as_ref(),
        (&files, &fn_specs),
    )
    .await?;
    let bundle_warnings = bundle_warnings(&files, manifest_json.as_ref());
    let declared = read_declared(manifest_json.as_ref(), &files, &input.app_slug)?;
    // A pipeline owns its tables: no Airhouse migration may create, alter or
    // drop one (pipelines design §4.2).
    oxy_custom_apps::bundles::pipelines::check_migration_overlap(
        manifest_json.as_ref(),
        &declared.airhouse,
        &input.app_slug,
    )
    .map_err(PublishError::Invalid)?;
    // Where staging's warehouse writes land: an author error refuses the
    // publish, nothing staging does fails a promoting one.
    let mapping_warning = staging::mapping_warning(
        &*steps.workspace_config,
        input.project_id,
        manifest_json.as_ref(),
        input.promote,
    )
    .await
    .map_err(PublishError::DestinationMapping)?;
    let (files, asset_manifest, seed_entries) =
        with_platform_assets(files, &input.build_id, manifest_json.as_ref()).await?;
    let warnings = bundle_warnings
        .into_iter()
        .chain(mapping_warning)
        .chain(catalogue_warnings)
        .collect();
    Ok(Inflated {
        files,
        index_bytes,
        manifest_json,
        fn_specs,
        declared_migrations: declared.migrations,
        declared_airhouse: declared.airhouse,
        declared_oltp_changes: declared.oltp_changes,
        asset_manifest,
        seed_entries,
        warnings,
    })
}

/// Every check of the manifest against the bundle and the org, before the row or a single
/// byte is written; the notification catalogue's warnings when it passes.
async fn check_manifest(
    (db, checks): (&DatabaseConnection, &dyn ManifestChecks),
    (input, admitted): (&PublishInput, &Admitted),
    manifest: Option<&serde_json::Value>,
    (files, fn_specs): (&Files, &[(String, serde_json::Value)]),
) -> Result<Vec<String>, PublishError> {
    check_declared_functions(checks, files, fn_specs)?;
    let catalogue_warnings = check_notification_catalogue(checks, manifest)?;
    check_widgets(checks, manifest)?;
    check_decisions(db, input, admitted, manifest).await?;
    check_events(manifest)?;
    super::calls::check(manifest, fn_specs)?;
    check_table_watches(manifest)?;
    oxy_custom_apps::bundles::pipelines::check(manifest, fn_specs)
        .map_err(PublishError::Invalid)?;
    // A `shared` env key falls back to production's value outside production,
    // so it may not be one an environment must hold its own of.
    super::shared_env_gate::check_publish(
        db,
        admitted.existing_app.as_ref(),
        manifest,
        fn_specs,
        files,
    )
    .await?;
    Ok(catalogue_warnings)
}

/// What a promote applies or installs, as the manifest declares it.
struct Declared {
    migrations: Vec<DeclaredMigration>,
    airhouse: Vec<DeclaredMigration>,
    oltp_changes: Option<OltpChangesConfig>,
}

/// Read on a draft too, so the author learns a wrong directory or a bad block
/// on the publish that carries it, not on a promote weeks later. The
/// `oltpChanges` block is refused as a bad `migrations` block is: one that
/// failed to parse and meant "none" would ship an app whose declared tables
/// are silently not captured.
fn read_declared(
    manifest_json: Option<&serde_json::Value>,
    files: &Files,
    app_slug: &str,
) -> Result<Declared, PublishError> {
    let oltp_changes = manifest_json
        .map(oltp_changes_from_manifest)
        .transpose()
        .map_err(|e| MigrationError::BadManifest(e.to_string()))?
        .flatten();
    Ok(Declared {
        migrations: declare(manifest_json, files)?,
        airhouse: declare_airhouse(manifest_json, files, app_slug)?,
        oltp_changes,
    })
}

/// Inflate off the async runtime: even bounded, the unpack is CPU-bound and
/// would park a Tokio worker. The request's Sentry hub rides along so a
/// panic is captured on the request's scope, not the blocking pool's — and
/// that hub is deliberately NOT custom-app-tagged: a panic in Oxy's own
/// unpacker is a platform bug.
async fn unpack_off_runtime(tarball: Vec<u8>) -> Result<Files, PublishError> {
    let hub = sentry::Hub::current();
    tokio::task::spawn_blocking(move || sentry::Hub::run(hub, || unpack_tar_gz(&tarball)))
        .await
        .map_err(|e| PublishError::BadTarball(format!("bundle decompression task failed: {e}")))?
}

type Assets = (Files, asset_manifest::AssetManifest, Vec<(String, Bytes)>);

/// Reserve the bundle's `__oxy/` namespace with the platform's asset
/// manifest, keep the entry bytes aside to warm the cache with, and emit the
/// `.br` siblings (`custom_apps_precompress`) — on the blocking pool, like
/// the unpack. Peak resident bytes is the unpacked bundle plus its
/// compressible subset in brotli form (~1.3x `MAX_DECOMPRESSED_BYTES`): the
/// cap bounds what an uploader can make us hold, and these bytes are ours.
async fn with_platform_assets(
    mut files: Files,
    build_id: &str,
    manifest_json: Option<&serde_json::Value>,
) -> Result<Assets, PublishError> {
    let manifest = asset_manifest::install_into(&mut files, build_id, manifest_json);
    let seed_entries: Vec<(String, Bytes)> = manifest
        .entries
        .iter()
        .filter_map(|entry| {
            files
                .iter()
                .find(|(path, _)| path.trim_start_matches('/') == entry.path)
                .map(|(path, bytes)| (path.clone(), Bytes::from(bytes.clone())))
        })
        .collect();
    let hub = sentry::Hub::current();
    let files = tokio::task::spawn_blocking(move || {
        sentry::Hub::run(hub, || {
            let mut variants = precompress::precompressed_variants(&files);
            files.append(&mut variants);
            files
        })
    })
    .await
    .map_err(|e| PublishError::BadTarball(format!("bundle pre-compression task failed: {e}")))?;
    Ok((files, manifest, seed_entries))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A `mask` selector the build drops reaches the publish answer: the
    /// author is the only one who can fix it. A bundle with nothing to say
    /// says nothing.
    #[test]
    fn bundle_warnings_carry_dropped_insights_selectors() {
        let manifest = serde_json::json!({ "insights": { "replay": true, "mask": [".total;"] } });
        let warnings = bundle_warnings(&Vec::new(), Some(&manifest));
        assert_eq!(warnings.len(), 1, "{warnings:#?}");
        assert!(warnings[0].contains("insights.mask"), "{}", warnings[0]);
        assert!(warnings[0].contains(".total;"), "{}", warnings[0]);
        assert!(bundle_warnings(&Vec::new(), None).is_empty());
    }
}
