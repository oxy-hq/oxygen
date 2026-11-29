//! `context:` globs reach only files under `base_dir`, on the FSM as on
//! react. React's loader (`WorkspaceFiles::load`) is the oracle: for every
//! pattern here the FSM keeps exactly the files react keeps.

use std::fs;
use std::path::Path;

use super::*;
use crate::react::{FileKind, WorkspaceFiles};

/// `<root>/ws` is the workspace; `<root>/outside` sits beside it.
struct Layout {
    root: tempfile::TempDir,
}

impl Layout {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let ws = root.path().join("ws");
        let outside = root.path().join("outside");
        fs::create_dir_all(ws.join("sub")).unwrap();
        fs::create_dir_all(&outside).unwrap();
        fs::write(ws.join("ok.md"), "inside doc").unwrap();
        fs::write(ws.join("sub").join("nested.md"), "nested doc").unwrap();
        fs::write(outside.join("secret.md"), "outside doc").unwrap();
        fs::write(outside.join("secret.sql"), "select 'outside'").unwrap();
        fs::write(
            outside.join("x.automation.yml"),
            "name: p\ntasks:\n  - name: q\n    type: execute_sql\n    database: outside_db\n    sql_query: SELECT 1\n",
        )
        .unwrap();
        Self { root }
    }

    fn ws(&self) -> std::path::PathBuf {
        self.root.path().join("ws")
    }

    fn outside(&self) -> std::path::PathBuf {
        self.root.path().join("outside")
    }
}

fn resolve(base: &Path, patterns: &[String]) -> ResolvedContext {
    let mut config = AgentConfig::from_yaml("{}").unwrap();
    config.context = patterns.to_vec();
    config.resolve_context(base).unwrap()
}

fn sorted(mut v: Vec<String>) -> Vec<String> {
    v.sort();
    v
}

/// The FSM's markdown and react's markdown for the same patterns, by content.
fn fsm_and_react_docs(base: &Path, patterns: &[String]) -> (Vec<String>, Vec<String>) {
    let fsm = resolve(base, patterns).domain_docs;
    let react = WorkspaceFiles::load(base, patterns, None)
        .unwrap()
        .entries()
        .filter(|e| e.kind == FileKind::Doc)
        .map(|e| e.content.clone())
        .collect();
    (sorted(fsm), sorted(react))
}

#[test]
fn an_absolute_pattern_outside_the_workspace_reads_nothing() {
    let l = Layout::new();
    let patterns = vec![
        format!("{}/*", l.outside().display()),
        format!("{}/**/*", l.outside().display()),
    ];
    let ctx = resolve(&l.ws(), &patterns);
    assert!(ctx.domain_docs.is_empty(), "{:?}", ctx.domain_docs);
    assert!(ctx.sql_examples.is_empty(), "{:?}", ctx.sql_examples);
    assert!(ctx.automation_files.is_empty());
    assert!(ctx.referenced_databases.is_empty());
    let (fsm, react) = fsm_and_react_docs(&l.ws(), &patterns);
    assert_eq!(fsm, react);
}

#[test]
fn a_parent_dir_pattern_reads_nothing() {
    let l = Layout::new();
    for pattern in [
        "../outside/*",
        "../**/*",
        "sub/../../outside/*.md",
        "sub/../*.md",
        ".*/outside/*",
        ".?/outside/*",
    ] {
        let patterns = vec![pattern.to_string()];
        let ctx = resolve(&l.ws(), &patterns);
        assert!(
            ctx.domain_docs.is_empty(),
            "{pattern}: {:?}",
            ctx.domain_docs
        );
        assert!(ctx.sql_examples.is_empty(), "{pattern}");
        assert!(ctx.automation_files.is_empty(), "{pattern}");
        let (fsm, react) = fsm_and_react_docs(&l.ws(), &patterns);
        assert_eq!(fsm, react, "{pattern}");
    }
}

#[test]
fn automation_yamls_outside_the_workspace_are_not_listed() {
    let l = Layout::new();
    let mut config = AgentConfig::from_yaml("{}").unwrap();
    config.context = vec![
        "../outside/*.automation.yml".into(),
        format!("{}/*.automation.yml", l.outside().display()),
    ];
    assert!(config.context_automation_yamls(&l.ws()).unwrap().is_empty());
}

#[cfg(unix)]
#[test]
fn a_symlink_out_of_the_workspace_is_excluded() {
    let l = Layout::new();
    std::os::unix::fs::symlink(l.outside().join("secret.md"), l.ws().join("link.md")).unwrap();
    std::os::unix::fs::symlink(l.outside(), l.ws().join("linkdir")).unwrap();
    std::os::unix::fs::symlink(l.ws().join("missing.md"), l.ws().join("dangling.md")).unwrap();
    for pattern in ["*.md", "**/*.md", "linkdir/*", "link.md"] {
        let patterns = vec![pattern.to_string()];
        let ctx = resolve(&l.ws(), &patterns);
        assert!(
            !ctx.domain_docs.iter().any(|d| d == "outside doc"),
            "{pattern}: {:?}",
            ctx.domain_docs
        );
        assert!(ctx.sql_examples.is_empty(), "{pattern}");
        assert!(ctx.automation_files.is_empty(), "{pattern}");
        let (fsm, react) = fsm_and_react_docs(&l.ws(), &patterns);
        assert_eq!(fsm, react, "{pattern}");
    }
}

#[cfg(unix)]
#[test]
fn a_symlink_that_stays_inside_the_workspace_is_kept() {
    let l = Layout::new();
    std::os::unix::fs::symlink(l.ws().join("ok.md"), l.ws().join("alias.md")).unwrap();
    let patterns = vec!["alias.md".to_string()];
    assert_eq!(resolve(&l.ws(), &patterns).domain_docs, vec!["inside doc"]);
    let (fsm, react) = fsm_and_react_docs(&l.ws(), &patterns);
    assert_eq!(fsm, react);
}

#[test]
fn relative_globs_resolve_as_before() {
    let l = Layout::new();
    for (pattern, want) in [
        ("*.md", vec!["inside doc"]),
        ("**/*.md", vec!["inside doc", "nested doc"]),
        ("./sub/*.md", vec!["nested doc"]),
        ("sub/nested.md", vec!["nested doc"]),
    ] {
        let patterns = vec![pattern.to_string()];
        let (fsm, react) = fsm_and_react_docs(&l.ws(), &patterns);
        assert_eq!(fsm, want, "{pattern}");
        assert_eq!(fsm, react, "{pattern}");
    }
}

/// React always admitted an absolute pattern that names files under
/// `base_dir`, so the FSM does too.
#[test]
fn an_absolute_pattern_inside_the_workspace_is_kept() {
    let l = Layout::new();
    let patterns = vec![format!("{}/**/*.md", l.ws().display())];
    let (fsm, react) = fsm_and_react_docs(&l.ws(), &patterns);
    assert_eq!(fsm, vec!["inside doc", "nested doc"]);
    assert_eq!(fsm, react);
}

#[test]
fn a_malformed_pattern_is_still_an_error_wherever_it_points() {
    let l = Layout::new();
    for pattern in ["../[", "/etc/[", "["] {
        assert!(
            resolve_context_pattern(&l.ws(), pattern).is_err(),
            "{pattern}"
        );
    }
}

/// A `base_dir` written with `..` (as the examples test passes it) still
/// resolves: only a `..` below it counts as climbing.
#[test]
fn a_base_dir_written_with_parent_dirs_still_resolves() {
    let l = Layout::new();
    let base = l.ws().join("sub").join("..");
    let patterns = vec!["*.md".to_string()];
    let (fsm, react) = fsm_and_react_docs(&base, &patterns);
    assert_eq!(fsm, vec!["inside doc"]);
    assert_eq!(fsm, react);
}
