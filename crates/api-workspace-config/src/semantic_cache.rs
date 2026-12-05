//! What a database sync left in the working copy's `.databases/`: the cached
//! datasets the database listing shows. Out of `oxy_config_loader::semantic`
//! (`SemanticManager` and its file storage) in domain S7-3b(v), F8 iii: this
//! crate was its only reader, and it now reads over the working-copy port
//! (`DiskProbe::working_copy`) instead of oxy's `ConfigManager<WorkingCopy>`.
//! Rendering a sync is [`crate::render`]'s, and writing one is the caller's
//! (`oxyc sync`).

use std::collections::HashMap;
use std::path::PathBuf;

use oxy_config::constants::{DATABASE_SEMANTIC_PATH, SEMANTIC_MODEL_PATH};
use oxy_config::workspace_source::WorkingCopySource;
use oxy_shared::errors::OxyError;
use tokio::fs::{read_dir, read_to_string};

/// One synced dataset: its tables' semantic model files, by table name.
pub struct DatasetInfo {
    pub dataset: String,
    pub semantic_info: HashMap<String, String>,
}

/// One synced database's datasets.
pub struct DatabaseInfo {
    pub name: String,
    pub datasets: HashMap<String, DatasetInfo>,
}

/// The reader over one working copy's sync directory.
pub struct SemanticCache {
    source: std::sync::Arc<dyn WorkingCopySource>,
    base_path: PathBuf,
}

impl SemanticCache {
    pub fn new(source: std::sync::Arc<dyn WorkingCopySource>) -> Self {
        let base_path = source.workspace_path().join(DATABASE_SEMANTIC_PATH);
        SemanticCache { source, base_path }
    }

    /// The database's cached info, or `None` when it has not been synced.
    /// Does not trigger a sync.
    pub async fn try_load_cached_database_info(
        &self,
        database_ref: &str,
    ) -> Result<Option<DatabaseInfo>, OxyError> {
        // The same lookup the old `SemanticManager` made first: an unknown
        // database is an error, not "not synced".
        self.source
            .resolve_database(database_ref)
            .map_err(|e| OxyError::from_kind(e.kind(), e.to_string()))?;
        match self.load_datasets(database_ref).await {
            Ok(datasets) => Ok(Some(DatabaseInfo {
                name: database_ref.to_string(),
                datasets: datasets
                    .into_iter()
                    .map(|d| (d.dataset.clone(), d))
                    .collect(),
            })),
            // Not synced yet.
            Err(OxyError::IOError(_)) => Ok(None),
            Err(err) => Err(err),
        }
    }

    async fn load_datasets(&self, database_ref: &str) -> Result<Vec<DatasetInfo>, OxyError> {
        let db_dir = self.base_path.join(database_ref);
        if !db_dir.exists() {
            // Two answers, and the caller maps `IOError` to "not synced yet".
            // That is right on a node that owns the working copy: the sync
            // directory is simply not there because nobody has synced. On a
            // node that owns no working copy it would be a guess presented as
            // a fact, so it is an error the caller does not swallow. (A source
            // from `DiskProbe::working_copy` exists only on a process that owns
            // its files, so this branch is the belt to that gate's braces.)
            if !oxy_shared::workspace_fs_probe::process_owns_workspace_files() {
                return Err(OxyError::ConfigurationError(format!(
                    "semantic sync directory {} is not on this node, so whether \
                     {database_ref} is synced is unknown",
                    self.base_path.display()
                )));
            }
            return Err(OxyError::IOError(format!(
                "Failed to load file: {}",
                db_dir.display()
            )));
        }
        let mut entries = read_dir(db_dir)
            .await
            .map_err(|err| OxyError::IOError(format!("Failed to list database path: {err}")))?;
        let mut results = vec![];
        while let Some(entry) = entries
            .next_entry()
            .await
            .map_err(|err| OxyError::IOError(format!("Failed to read database directory: {err}")))?
        {
            let file_type = entry.file_type().await.map_err(|err| {
                OxyError::IOError(format!("Failed to read database file type: {err}"))
            })?;
            if file_type.is_dir() {
                let dataset = entry.file_name().to_string_lossy().to_string();
                let semantic_info = self.load_raw_models(database_ref, &dataset).await?;
                results.push(DatasetInfo {
                    dataset,
                    semantic_info,
                });
            }
        }
        Ok(results)
    }

    async fn load_raw_models(
        &self,
        database: &str,
        dataset: &str,
    ) -> Result<HashMap<String, String>, OxyError> {
        let semantic_path = self
            .base_path
            .join(database)
            .join(dataset)
            .join(SEMANTIC_MODEL_PATH);
        if !semantic_path.exists() {
            return Err(OxyError::IOError(format!(
                "Failed to load file: {}",
                semantic_path.display()
            )));
        }
        let mut entries = read_dir(semantic_path)
            .await
            .map_err(|err| OxyError::IOError(format!("Failed to list semantic path: {err}")))?;
        let mut results = HashMap::new();
        while let Some(entry) = entries
            .next_entry()
            .await
            .map_err(|err| OxyError::IOError(format!("Failed to read semantic directory: {err}")))?
        {
            let file_type = entry.file_type().await.map_err(|err| {
                OxyError::IOError(format!("Failed to read semantic file type: {err}"))
            })?;
            let name = entry.file_name().to_string_lossy().to_string();
            if file_type.is_file() && name.ends_with(".schema.yml") {
                let path = entry.path();
                let key = path
                    .file_stem()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .split('.')
                    .next()
                    .unwrap_or_default()
                    .to_string();
                let model = read_to_string(&path).await.map_err(|err| {
                    OxyError::IOError(format!("Failed to load semantic file: {err}"))
                })?;
                results.insert(key, model);
            }
        }
        Ok(results)
    }
}
