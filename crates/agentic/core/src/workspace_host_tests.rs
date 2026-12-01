//! A context root is never the empty path, so it never reads relative to the
//! process's current directory.
//!
//! The empty path is not "no directory": `Path::new("").join(pattern)` is
//! `pattern`, so a glob or an agent ref joined onto it resolves against the
//! cwd. These tests pin that the default `context_root` and the constructors
//! cannot produce such a root.

// `Path` and `PathBuf` come from the parent's imports.
use super::*;

/// A file that is in the cwd while these tests run: nextest runs a crate's
/// unit tests from its manifest directory. Checked first in every test that
/// relies on it, so the "not readable through the root" half cannot pass
/// because the file was never there.
const IN_CWD: &str = "Cargo.toml";

fn assert_cwd_holds_probe() {
    assert!(
        Path::new(IN_CWD).exists(),
        "the probe {IN_CWD} must be in the cwd, or the cwd assertions below prove nothing"
    );
}

/// The checks that make a root inert with respect to the cwd.
fn assert_never_reads_the_cwd(root: &ContextRoot) {
    let path = root.path();
    assert!(!path.as_os_str().is_empty(), "the root is the empty path");
    assert!(
        path.is_absolute(),
        "{path:?} is relative, so it reads the cwd"
    );
    assert!(
        !path.join(IN_CWD).exists(),
        "{IN_CWD} in the cwd is readable through the root {path:?}"
    );
}

struct Host(Option<PathBuf>);

#[async_trait::async_trait]
impl WorkspaceHost for Host {
    fn workspace_path(&self) -> Option<&Path> {
        self.0.as_deref()
    }

    async fn get_integration(&self, name: &str) -> Result<IntegrationConfig, String> {
        Err(format!("no integration {name}"))
    }

    async fn list_automation_files(&self) -> Result<Vec<PathBuf>, String> {
        Ok(vec![])
    }

    async fn resolve_automation_yaml(
        &self,
        automation_ref: &str,
    ) -> Result<String, WorkspaceReadError> {
        Err(WorkspaceReadError::Missing(automation_ref.to_string()))
    }
}

#[test]
fn fs_refuses_the_empty_path() {
    assert_eq!(
        ContextRoot::fs(PathBuf::new()).err(),
        Some(EmptyContextRoot)
    );
    assert_eq!(
        ContextRoot::fs(PathBuf::from("")).err(),
        Some(EmptyContextRoot)
    );
}

#[test]
fn fs_keeps_a_real_path() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let root = ContextRoot::fs(dir.clone()).expect("a non-empty path is accepted");
    assert_eq!(root.path(), dir);
    assert_eq!(root.revision(), None);
}

#[test]
fn absent_never_reads_the_cwd() {
    assert_cwd_holds_probe();
    let root = ContextRoot::absent();
    assert_eq!(root.path(), Path::new(ABSENT_CONTEXT_ROOT));
    assert!(!root.path().exists());
    assert_eq!(root.revision(), None);
    assert_never_reads_the_cwd(&root);
}

#[tokio::test]
async fn default_context_root_with_no_workspace_never_reads_the_cwd() {
    assert_cwd_holds_probe();
    assert_never_reads_the_cwd(&Host(None).context_root().await);
    assert_never_reads_the_cwd(&Host(None).working_root().await);
}

#[tokio::test]
async fn default_context_root_with_an_empty_workspace_path_never_reads_the_cwd() {
    assert_cwd_holds_probe();
    let host = Host(Some(PathBuf::new()));
    assert_never_reads_the_cwd(&host.context_root().await);
}

#[tokio::test]
async fn default_context_root_with_a_declared_but_missing_copy_never_reads_the_cwd() {
    assert_cwd_holds_probe();
    let host = Host(Some(PathBuf::from("/nonexistent/declared-working-copy")));
    let root = host.context_root().await;
    assert_eq!(root.path(), Path::new(ABSENT_CONTEXT_ROOT));
    assert_never_reads_the_cwd(&root);
}

#[tokio::test]
async fn default_context_root_keeps_a_working_copy_that_is_here() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let root = Host(Some(dir.clone())).context_root().await;
    assert_eq!(root.path(), dir);
}
