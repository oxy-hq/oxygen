//! [`RollupManifests`], the port the compile reads this node's rollup cache
//! through: `oxy_airlayer_compat::workspace_semantic`'s since domain R5,
//! re-exported here at its old path. The directory-backed fake the compile's
//! tests read through stays here.

pub use oxy_airlayer_compat::workspace_semantic::RollupManifests;

/// The in-crate tests' port: a directory per workspace under the system temp
/// dir, read the way `StateDirRollups` reads the state dir. The adapter itself
/// lives in a crate that depends on this one, so a test here cannot take it
/// (the trait would be another crate's copy); its own tests are beside it.
#[cfg(test)]
pub(crate) mod test_rollups {
    use std::path::PathBuf;

    use super::RollupManifests;

    /// Where the tests write one workspace's manifest and Parquet.
    pub(crate) fn cache_dir(workspace_id: uuid::Uuid) -> PathBuf {
        std::env::temp_dir()
            .join("agentic-semantic-rollup-tests")
            .join(workspace_id.to_string())
    }

    pub(crate) struct DirManifests;

    impl RollupManifests for DirManifests {
        fn manifest(
            &self,
            workspace_id: uuid::Uuid,
        ) -> Option<oxy_airlayer_compat::preagg::LocalManifest> {
            let content =
                std::fs::read_to_string(cache_dir(workspace_id).join("manifest.json")).ok()?;
            serde_json::from_str(&content).ok()
        }

        fn local_file(&self, workspace_id: uuid::Uuid, file_name: &str) -> Option<PathBuf> {
            let path = cache_dir(workspace_id).join(file_name);
            path.is_file().then_some(path)
        }
    }
}
