//! A rebuild's run-scoped staging Parquet, removed if the rebuild never
//! publishes it.
//!
//! A pull that runs past its time limit or whose cycle is cancelled is dropped
//! (see `bounded`), and it can be part-way through writing up to
//! `warehouse::PULL_ROLLUP_ROW_LIMIT` rows. The staging name is
//! unique per build, so nothing would ever overwrite or reuse the file:
//! without this guard every dropped pull would leave one more on disk.

use std::path::{Path, PathBuf};

/// Owns a staging file's path and removes the file on drop unless
/// [`StagingFile::disarm`] handed it off. Removal is best-effort: a file that
/// was never written is fine, and any other failure is logged.
pub(super) struct StagingFile {
    path: PathBuf,
    armed: bool,
}

impl StagingFile {
    pub(super) fn new(path: PathBuf) -> Self {
        Self { path, armed: true }
    }

    pub(super) fn path(&self) -> &Path {
        &self.path
    }

    /// The file has been moved into place (or is otherwise someone else's
    /// now): keep it.
    pub(super) fn disarm(mut self) {
        self.armed = false;
    }
}

impl Drop for StagingFile {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        match std::fs::remove_file(&self.path) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => tracing::warn!(
                path = %self.path.display(),
                error = %e,
                "preagg: could not remove an abandoned rebuild's staging file"
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::StagingFile;

    #[test]
    fn dropping_the_guard_removes_the_staging_file() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("orders__abc.parquet.1.1.tmp");
        std::fs::write(&path, b"partial pull").expect("write staging file");

        drop(StagingFile::new(path.clone()));

        assert!(
            !path.exists(),
            "the abandoned staging file was left on disk"
        );
    }

    #[test]
    fn a_disarmed_guard_keeps_the_file() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("orders__abc.parquet.1.2.tmp");
        std::fs::write(&path, b"complete pull").expect("write staging file");

        StagingFile::new(path.clone()).disarm();

        assert!(path.exists(), "a handed-off staging file was removed");
    }

    #[test]
    fn a_staging_file_that_was_never_written_is_not_an_error() {
        let dir = tempfile::tempdir().expect("tempdir");
        // Zero rows, or a pull dropped before it created the file.
        drop(StagingFile::new(dir.path().join("never-written.tmp")));
    }
}
