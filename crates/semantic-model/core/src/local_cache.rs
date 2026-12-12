//! The node-local rollup cache on disk: the manifest's atomic read and write,
//! and the hot swap that publishes a staged Parquet.
//!
//! Up from `agentic_semantic::preagg` in domain R6: this crate is the only
//! one that writes the cache, and the semantic compile keeps no file IO. Its
//! read of the manifest goes through `oxy_airlayer_compat::query::RollupManifests`,
//! whose adapter is `oxy_workspace_runtime::preagg_context::StateDirRollups`
//! (domain R6 part 2): that crate builds every `PreaggContext`, and it cannot
//! name this one (both are tier 2), so the reader and this writer agree on the
//! layout through `oxy_shared::state_dir`, not through shared code.

use std::path::Path;

use oxy_airlayer_compat::query::error::SemanticError;

/// Atomically rename `temp_path` → `final_path`.
///
/// On POSIX systems `rename(2)` is atomic: readers of the old file are unaffected;
/// new readers get the new file.
pub fn hot_swap_parquet(temp_path: &Path, final_path: &Path) -> Result<(), SemanticError> {
    if let Some(parent) = final_path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| SemanticError::Runtime(format!("create_dir_all failed: {e}")))?;
    }
    std::fs::rename(temp_path, final_path)
        .map_err(|e| SemanticError::Runtime(format!("hot-swap rename failed: {e}")))?;
    Ok(())
}

/// Load the local manifest from `<cache_dir>/manifest.json`.
///
/// Returns `None` if the file doesn't exist or can't be parsed.
pub fn load_local_manifest(cache_dir: &Path) -> Option<oxy_airlayer_compat::preagg::LocalManifest> {
    let path = cache_dir.join("manifest.json");
    let content = std::fs::read_to_string(&path).ok()?;
    serde_json::from_str(&content).ok()
}

/// Persist a local manifest to `<cache_dir>/manifest.json` atomically.
///
/// Writes to a `.tmp` file first, then renames it into place. On POSIX systems
/// `rename(2)` is atomic: readers of the old file are unaffected; new readers
/// get the new file. This prevents partial writes if the process is killed mid-write.
pub fn save_local_manifest(
    cache_dir: &Path,
    manifest: &oxy_airlayer_compat::preagg::LocalManifest,
) -> Result<(), SemanticError> {
    std::fs::create_dir_all(cache_dir)
        .map_err(|e| SemanticError::Runtime(format!("create cache dir failed: {e}")))?;

    // Pid-scoped, not a fixed `manifest.json.tmp`. The publish lock that
    // serializes writers is process-local, so two processes over one state dir
    // — an `oxy serve` box also running `oxy worker`, or two dev instances —
    // would otherwise share a staging file and rename each other's half-written
    // bytes into place, under a lock-free status poll that reads the result.
    let tmp_path = cache_dir.join(format!("manifest.json.{}.tmp", std::process::id()));
    let final_path = cache_dir.join("manifest.json");

    let json = serde_json::to_string_pretty(manifest)
        .map_err(|e| SemanticError::Runtime(format!("manifest serialize failed: {e}")))?;

    std::fs::write(&tmp_path, &json)
        .map_err(|e| SemanticError::Runtime(format!("manifest tmp write failed: {e}")))?;

    std::fs::rename(&tmp_path, &final_path)
        .map_err(|e| SemanticError::Runtime(format!("manifest rename failed: {e}")))?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn save_and_load_manifest_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let manifest = oxy_airlayer_compat::preagg::LocalManifest {
            pulled_at: "2026-01-01T00:00:00Z".into(),
            source_database: "my_db".into(),
            rollups: vec![],
        };
        save_local_manifest(dir.path(), &manifest).unwrap();

        let loaded = load_local_manifest(dir.path());
        assert!(loaded.is_some());
        assert_eq!(loaded.unwrap().source_database, "my_db");
    }

    #[test]
    fn save_manifest_no_tmp_remains() {
        let dir = tempfile::tempdir().unwrap();
        let manifest = oxy_airlayer_compat::preagg::LocalManifest {
            pulled_at: "2026-01-01T00:00:00Z".into(),
            source_database: "test".into(),
            rollups: vec![],
        };
        save_local_manifest(dir.path(), &manifest).unwrap();

        // No staging file should remain after a successful save — matched by
        // suffix, since the name is pid-scoped.
        let strays: Vec<String> = std::fs::read_dir(dir.path())
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.ends_with(".tmp"))
            .collect();
        assert!(strays.is_empty(), "staging file left behind: {strays:?}");
        assert!(dir.path().join("manifest.json").exists());
    }
}
