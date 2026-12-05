//! A compiled semantic file and the order the reader parses them in: one
//! definition shared by the workspace scan (`oxy_config_loader::config::scan`) and the
//! compile-time semantic gate (`oxy_compile_runtime::semantic_check`), so the
//! two build the same model. Moved here from `oxy_config_loader::config::scan` in depth G3
//! (wave G).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// One compiled `.view.yml` or `.topic.yml`: the row's workspace-relative path,
/// and the YAML text the airlayer loader would have read from that file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SemanticFile {
    pub file_path: String,
    pub yaml: String,
}

/// Files keyed by their path below the kind, in the order the parser is handed
/// them: later entries win a shared path, and the map yields them sorted. One
/// definition for the scan and for the compile-time check
/// (`oxy_compile_runtime::semantic_check`), so the two parse the same model.
pub fn reader_order(files: Vec<(PathBuf, SemanticFile)>) -> Vec<SemanticFile> {
    let files: BTreeMap<PathBuf, SemanticFile> = files.into_iter().collect();
    files.into_values().collect()
}

/// A compiled row's path below its kind: the workspace-relative path with a
/// leading `semantics/views/` or `semantics/topics/` removed. Falls back to the
/// row name plus `fallback_suffix` when nothing is left (a trailing slash).
///
/// `None` for an unsafe path (absolute, or leaving the scan through `..`)
/// rather than a clamped one: the scan's two writers already skip-and-warn
/// (`write_context_artifacts`, `write_verified_queries`), and a silently
/// rewritten destination is worse than a dropped row — the operator sees
/// neither. Nothing is written for these rows any more, but the compiler reads
/// the path out of a workspace YAML, and a row the directory loader would not
/// have read must not become part of the model here either.
pub fn relative_scan_path(
    file_path: &str,
    row_name: &str,
    fallback_suffix: &str,
) -> Option<PathBuf> {
    let trimmed = file_path
        .strip_prefix("semantics/views/")
        .or_else(|| file_path.strip_prefix("semantics/topics/"))
        .unwrap_or(file_path);
    if trimmed.is_empty() {
        return Some(PathBuf::from(format!("{row_name}.{fallback_suffix}")));
    }
    let rel = Path::new(trimmed);
    if rel.is_absolute()
        || rel
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        tracing::warn!(
            file_path,
            "semantic scan: skipping a row whose file_path leaves the scan"
        );
        return None;
    }
    Some(rel.to_path_buf())
}
