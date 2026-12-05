//! No production type implements `ProjectContext` directly (audit B16,
//! 2026-12-05).
//!
//! `agentic_runtime::platform::ProjectContext` keeps a default for most of its
//! methods so the test fakes that implement it stay short. Several of those
//! defaults fail open: `is_workspace_preview` answers `false`, `requester`
//! `None`, `workspace_id` the nil UUID, `resolve_agent` reads the disk. A
//! production host therefore comes through the four pieces instead
//! (`ProjectConnectors`, `ModelResolver`, `MetricWorkspace`, `ProjectHost`),
//! where those methods have no default and the compiler makes it state them,
//! and gets `ProjectContext` from the blanket impl that forwards to them.
//!
//! A type that implements `ProjectContext` directly skips that: it compiles
//! while silently inheriting every fail-open default. This scan fails the build
//! for any such impl outside test code. Test code is a `tests/` directory, a
//! `tests.rs` or `*_tests.rs` file, `crates/test-utils`, or a column-0
//! `#[cfg(test)] mod … {` block.

use std::path::{Path, PathBuf};

use regex::Regex;

/// `(file under crates/, the type implemented for, why)`.
const ALLOWED: &[(&str, &str, &str)] = &[(
    "agentic/runtime/src/platform/project_context.rs",
    "T",
    "the blanket impl that makes a host of the four pieces a ProjectContext; \
     it forwards every method, so a host's piece answers are never shadowed",
)];

/// How many non-test `.rs` files the walk must at least read. A floor, far
/// below today's count, so a broken walk cannot pass by reading nothing.
const SCANNED_FLOOR: usize = 1000;

fn crates_root() -> PathBuf {
    // CARGO_MANIFEST_DIR is crates/guards.
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates/")
        .to_path_buf()
}

/// Whether `rel` (a path under `crates/`, `/`-separated) is a test file.
fn is_test_path(rel: &str) -> bool {
    let file = rel.rsplit('/').next().unwrap_or(rel);
    rel.starts_with("test-utils/")
        || rel.split('/').any(|part| part == "tests")
        || file == "tests.rs"
        || file.ends_with("_tests.rs")
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if path.is_dir() {
            if !(name.starts_with('.') || name == "target" || name == "node_modules") {
                rust_files(&path, out);
            }
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

/// `src` without `//` comments and without column-0 `#[cfg(test)] mod … {`
/// blocks (skipped to the next column-0 `}`). An indented test module is not
/// skipped, so it fails closed: a false flag, never a silent pass.
fn production_text(src: &str) -> String {
    let mut out = String::new();
    let mut lines = src.lines().peekable();
    while let Some(line) = lines.next() {
        if line == "#[cfg(test)]"
            && lines
                .peek()
                .is_some_and(|next| next.starts_with("mod ") && next.ends_with('{'))
        {
            for inner in lines.by_ref() {
                if inner == "}" {
                    break;
                }
            }
            continue;
        }
        out.push_str(line.split("//").next().unwrap_or(line));
        out.push('\n');
    }
    out
}

/// The types `src` implements `ProjectContext` for, outside test blocks. The
/// match spans lines (rustfmt wraps a long header before `for`), stops at an
/// item body, and needs a non-identifier before the name, so
/// `FunctionProjectContext` is not it.
fn impl_targets(src: &str, pattern: &Regex) -> Vec<String> {
    pattern
        .captures_iter(&production_text(src))
        .map(|c| c[1].to_string())
        .collect()
}

fn impl_pattern() -> Regex {
    Regex::new(r"\bimpl\b[^{;]*?(?:^|[^A-Za-z0-9_])ProjectContext\s+for\s+([A-Za-z_][A-Za-z0-9_]*)")
        .expect("valid regex")
}

/// Every non-test `impl … ProjectContext for <Type>` under `crates/`, as
/// `(file under crates/, Type)`, and how many files were read.
fn production_impls() -> (Vec<(String, String)>, usize) {
    let root = crates_root();
    let mut files = Vec::new();
    rust_files(&root, &mut files);
    let pattern = impl_pattern();
    let mut found = Vec::new();
    let mut scanned = 0;
    for file in files {
        let rel = file
            .strip_prefix(&root)
            .expect("under crates/")
            .to_string_lossy()
            .replace('\\', "/");
        if is_test_path(&rel) {
            continue;
        }
        let Ok(body) = std::fs::read_to_string(&file) else {
            continue;
        };
        scanned += 1;
        for ty in impl_targets(&body, &pattern) {
            found.push((rel.clone(), ty));
        }
    }
    found.sort();
    (found, scanned)
}

fn is_allowed(file: &str, ty: &str) -> bool {
    ALLOWED.iter().any(|(f, t, _)| *f == file && *t == ty)
}

#[test]
fn only_the_blanket_impl_implements_project_context_outside_tests() {
    let (found, scanned) = production_impls();

    assert!(
        scanned >= SCANNED_FLOOR,
        "read {scanned} non-test .rs files under crates/, expected at least \
         {SCANNED_FLOOR}: the walk is broken, and a guard that reads nothing \
         passes for the wrong reason"
    );

    let unexpected: Vec<String> = found
        .iter()
        .filter(|(file, ty)| !is_allowed(file, ty))
        .map(|(file, ty)| format!("{file}: {ty}"))
        .collect();
    assert!(
        unexpected.is_empty(),
        "non-test code implements `ProjectContext` directly:\n  {}\n\n\
         Such a type inherits every fail-open default of the trait \
         (`is_workspace_preview` false, `requester` None, `workspace_id` nil, \
         `resolve_agent` reading the disk). Implement the four pieces \
         (`ProjectConnectors`, `ModelResolver`, `MetricWorkspace`, \
         `ProjectHost`) instead: they have no default for those methods, and \
         the blanket impl makes the type a `ProjectContext`. A test fake \
         belongs under `tests/`, in a `*_tests.rs` file, or in a \
         `#[cfg(test)] mod`.",
        unexpected.join("\n  ")
    );

    // Every allowed entry still exists, so the scan provably sees the blanket
    // impl, and the list cannot grow stale.
    for (file, ty, why) in ALLOWED {
        assert!(
            found.iter().any(|(f, t)| f == file && t == ty),
            "the scan no longer finds `impl … ProjectContext for {ty}` in {file} \
             ({why}); found: {found:?}. If it moved, update ALLOWED in the same \
             PR."
        );
    }
}

#[test]
fn the_scan_tells_production_impls_from_test_ones() {
    let source = [
        "impl ProjectContext for Bare {}",
        "impl crate::platform::ProjectContext for Qualified {}",
        "impl<T> ProjectContext for T",
        "where",
        "    T: Send,",
        "{}",
        "impl<W: Send> agentic_runtime::platform::ProjectContext",
        "    for Wrapped<W>",
        "{}",
        "impl FunctionProjectContext for NotIt {}",
        "// impl ProjectContext for InAComment {}",
        "fn f() {} // impl ProjectContext for TrailingComment {}",
        "#[cfg(test)]",
        "mod declared;",
        "impl ProjectContext for AfterADeclaredTestMod {}",
        "#[cfg(test)]",
        "mod tests {",
        "    impl ProjectContext for Fake {",
        "        fn workspace_id(&self) -> Uuid { Uuid::nil() }",
        "    }",
        "}",
        "impl ProjectContext for AfterTheTestMod {}",
    ]
    .join("\n");
    assert_eq!(
        impl_targets(&source, &impl_pattern()),
        [
            "Bare",
            "Qualified",
            "T",
            "Wrapped",
            "AfterADeclaredTestMod",
            "AfterTheTestMod"
        ]
    );
}

#[test]
fn test_files_are_recognised_by_path() {
    for test in [
        "agentic/pipeline/tests/integration/scheduler_test.rs",
        "agentic/pipeline/src/react_served_tests.rs",
        "workspace-runtime/src/preview_ctx/tests.rs",
        "test-utils/src/lib.rs",
    ] {
        assert!(is_test_path(test), "{test} is test code");
    }
    for production in [
        "agentic/runtime/src/platform/project_context.rs",
        "workspace-runtime/src/project_ctx/project_context.rs",
        "server/src/surface_contexts/testing_ground.rs",
    ] {
        assert!(!is_test_path(production), "{production} is production code");
    }
}
