//! Expanding an agent's `context:` globs, confined to the workspace.
//!
//! Both runtimes resolve `context:` through [`resolve_context_pattern`]: the
//! FSM's [`AgentConfig::resolve_context`](super::AgentConfig::resolve_context)
//! (and the name-only
//! [`context_automation_yamls`](super::AgentConfig::context_automation_yamls))
//! and react's `WorkspaceFiles::load`. A pattern can therefore reach only
//! files whose real location is under `base_dir`, on either runtime.

use std::path::{Component, Path, PathBuf};

use super::error::ConfigError;

/// Expand one `context:` glob pattern to the paths it matches under
/// `base_dir`.
///
/// A relative pattern resolves against `base_dir`. Nothing outside
/// `base_dir` is ever returned:
///
/// - a pattern with a `..` component, or an absolute pattern not under
///   `base_dir`, matches nothing (a warning names the pattern, never
///   a file's contents);
/// - a matched path that climbs with `..` below `base_dir`, or whose real
///   location (symlinks followed) is not under the real `base_dir`, is
///   dropped, and so is one whose real location cannot be stated (a
///   dangling symlink).
///
/// An absolute pattern under `base_dir` resolves as written, as react's
/// loader always admitted it. Paths are returned as matched (not
/// canonicalized), so callers that strip `base_dir` keep working.
pub(crate) fn resolve_context_pattern(
    base_dir: &Path,
    pattern: &str,
) -> Result<Vec<PathBuf>, ConfigError> {
    // A malformed pattern is still reported as one, wherever it points.
    glob::Pattern::new(pattern)?;
    if !pattern_stays_inside(base_dir, pattern) {
        tracing::warn!(
            pattern,
            "context pattern leaves the workspace; it reaches no file"
        );
        return Ok(Vec::new());
    }
    let abs_pattern = if Path::new(pattern).is_absolute() {
        pattern.to_owned()
    } else {
        base_dir.join(pattern).to_string_lossy().into_owned()
    };
    // A base that does not resolve holds no file a pattern could reach.
    let Ok(canon_base) = base_dir.canonicalize() else {
        return Ok(Vec::new());
    };
    let mut paths = Vec::new();
    for entry in glob::glob(&abs_pattern)? {
        let path = entry.map_err(|e| ConfigError::Io(e.into()))?;
        if climbs_out_of(base_dir, &path) || !resolves_under(&path, &canon_base) {
            tracing::warn!(
                pattern,
                path = %path.display(),
                "context match resolves outside the workspace; skipped"
            );
        } else {
            paths.push(path);
        }
    }
    Ok(paths)
}

/// Whether `path`, below `base_dir` (which may itself hold `..`), climbs
/// with a `..` of its own. React's `relative_path` drops such a match even
/// when it lands back inside; doing the same keeps the runtimes in step.
fn climbs_out_of(base_dir: &Path, path: &Path) -> bool {
    match path.strip_prefix(base_dir) {
        Ok(rel) => rel.components().any(|c| c == Component::ParentDir),
        Err(_) => true,
    }
}

/// Whether `pattern`, read as a path, can only name things under
/// `base_dir`: no `..` component, and, when absolute, lexically under
/// `base_dir`.
fn pattern_stays_inside(base_dir: &Path, pattern: &str) -> bool {
    let path = Path::new(pattern);
    if path.components().any(|c| c == Component::ParentDir) {
        return false;
    }
    !path.is_absolute() || path.starts_with(base_dir)
}

/// Whether `path`, symlinks followed, is under `canon_base` (already
/// canonical). A path that cannot be canonicalized counts as outside.
fn resolves_under(path: &Path, canon_base: &Path) -> bool {
    path.canonicalize()
        .is_ok_and(|real| real.starts_with(canon_base))
}
