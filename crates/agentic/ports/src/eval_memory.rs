//! Memory for the eval harness's react runs: notes read from one file and
//! written to another, so a BIRD pass can learn (cold: write only) and a later
//! pass can use what it learned (warm: read only) without the warm pass
//! learning from itself. A served run has no memory yet.

use std::path::PathBuf;
use std::sync::Arc;

use agentic_runtime::react::{FileMemoryStore, MemoryStore, RunMemory, latest};

/// Where an eval run's notes come from and go to. Both `None` is no memory.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EvalMemory {
    /// Notes the prompt lists, read once per run.
    pub read: Option<PathBuf>,
    /// Where `remember` and `forget` append. `None`: a read-only run, with no
    /// memory tools and no reflection turn.
    pub write: Option<PathBuf>,
}

impl EvalMemory {
    pub fn is_off(&self) -> bool {
        self.read.is_none() && self.write.is_none()
    }

    /// The run's notes and its write store. A read file that is missing or
    /// bad ends the run: a warm pass must not run cold by accident.
    /// For `agentic-pipeline`'s react run, which lists the notes and writes
    /// to the store.
    pub async fn load(&self) -> Result<RunMemory, String> {
        let notes = match &self.read {
            Some(path) => {
                if !tokio::fs::try_exists(path).await.unwrap_or(false) {
                    return Err(format!("memory notes {}: no such file", path.display()));
                }
                let facts = FileMemoryStore::new(path.clone()).facts().await;
                let facts = facts.map_err(|e| format!("memory notes {}: {e}", path.display()))?;
                latest(facts)
            }
            None => Vec::new(),
        };
        let writes =
            (self.write.clone()).map(|p| Arc::new(FileMemoryStore::new(p)) as Arc<dyn MemoryStore>);
        let quiet = false;
        Ok(RunMemory {
            notes,
            writes,
            quiet,
        })
    }
}
