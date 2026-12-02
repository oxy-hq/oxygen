//! [`RollupManifests`]: the port the compile reads this node's rollup cache
//! through.
//!
//! The rollup short-circuit needs two facts from disk: the workspace's
//! manifest (which rollups exist, and what each covers) and whether this node
//! holds a rollup's Parquet. Both used to be `std::fs` calls against
//! `oxy_shared::state_dir` inside `try_resolve_preagg`; they moved behind this
//! port in domain R6 part 2, so the compile does no file IO and names no
//! workspace crate. The adapter is `oxy_workspace_runtime::preagg_context::
//! StateDirRollups`, which every host with a rollup tier wires.
//!
//! Synchronous on purpose: the compile path is synchronous and runs on every
//! semantic query, so the port is too.
//!
//! **Fail closed.** No manifest means no rollup: the query compiles to
//! warehouse SQL, which is always a correct answer, just a slower one.

use std::path::PathBuf;

/// Where this node's rollup cache is, as the compile reads it.
pub trait RollupManifests: Send + Sync {
    /// This workspace's manifest as this node holds it. `None` when it holds
    /// none, or holds one that does not parse; the query then takes the
    /// warehouse.
    fn manifest(
        &self,
        workspace_id: uuid::Uuid,
    ) -> Option<oxy_airlayer_compat::preagg::LocalManifest>;

    /// The Parquet behind a manifest row (`file_name` is its `file`), if this
    /// node holds it. `None` sends the read to the blob store when one is
    /// configured, and to the warehouse when not.
    fn local_file(&self, workspace_id: uuid::Uuid, file_name: &str) -> Option<PathBuf>;
}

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
