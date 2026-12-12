//! The read-only-to-working-copy escalation behind
//! `DiskProbe::working_copy` (domain S7-3a-2). Beside the manager rather than
//! in `manager.rs`, which is over its size budget.

use super::manager::{ConfigManager, DiskSlot, WorkingCopy};

impl<S: DiskSlot> ConfigManager<S> {
    /// The same manager with the working-copy requirement, when this node
    /// holds the files: the slot carries a working copy whose root is a
    /// directory here. The check `ResolveWorkspaceFile::workspace_file_resolver`
    /// makes for a read-only manager, for either capability. The caller adds
    /// the process-ownership gate (`DiskProbe::working_copy`).
    ///
    /// Copies the parsed config (the field is private to `manager.rs`); the
    /// escalation runs only on a process that owns its files, not per fleet
    /// request.
    pub fn escalate_to_working_copy(&self) -> Option<ConfigManager<WorkingCopy>> {
        self.working_copy()
            .filter(|wc| wc.root().is_dir())
            .map(|wc| ConfigManager::new(self.get_config().clone(), wc.clone(), self.origin()))
    }
}
