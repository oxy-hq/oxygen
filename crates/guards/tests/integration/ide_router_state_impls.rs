//! Who may implement `oxy_shared::fleet_role::IdeRouterState` (domain
//! S7-3a-2).
//!
//! The trait is the route-classification type gate: the working-copy
//! extractors (`WorkspaceManagerWorkingCopy`, in `oxy::adapters::workspace::
//! extract` and `oxy_workspace_request::workspace_manager`) resolve only for a
//! router state that implements it, so a handler that asks for the files
//! cannot be mounted on a fleet route. That holds only while the one
//! production implementation is oxy-server's IDE pod state. Any surface could
//! implement it on its own state, after which the extractor compiles on a
//! route whose declared pod is FleetOk, and nothing typed would object.
//!
//! Rust cannot seal a kernel trait to one named downstream crate (a sealing
//! token oxy-server can construct, every crate can construct), and moving the
//! implementation into the kernel needs the `IdeState<S>` wrapper the trait's
//! own docs reject (the orphan rule on oxy-server's `FromRef` impls). So the
//! seal is this scan: every `impl … IdeRouterState for` in `crates/` is listed
//! below, by file and type, and anything else fails the build.

use std::path::{Path, PathBuf};

/// `(file under crates/, the type implemented for, why)`.
const ALLOWED: &[(&str, &str, &str)] = &[
    (
        "server/src/router/pod_state.rs",
        "IdeState",
        "the IDE pod's router state: the one production implementation",
    ),
    (
        "workspace-runtime/src/request/workspace_context_tests.rs",
        "IdeOnlyRoute",
        "a test-only state for the extractor resolution tests",
    ),
    (
        "core/src/adapters/workspace/source.rs",
        "IdeOnlyRoute",
        "a test-only state, declared inside a #[cfg(test)] test function",
    ),
];

fn crates_root() -> PathBuf {
    // CARGO_MANIFEST_DIR is crates/guards.
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates/")
        .to_path_buf()
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if path
                .file_name()
                .is_some_and(|n| n == "target" || n == "node_modules")
            {
                continue;
            }
            rust_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

/// Every `impl … IdeRouterState for <Type>` in `crates/`, as
/// `(file under crates/, Type)`. Matched per line, after any `//` comment, so
/// prose that names the trait is not an impl.
fn impls() -> Vec<(String, String)> {
    let root = crates_root();
    let mut files = Vec::new();
    rust_files(&root, &mut files);
    let mut found = Vec::new();
    for file in files {
        let Ok(body) = std::fs::read_to_string(&file) else {
            continue;
        };
        let rel = file
            .strip_prefix(&root)
            .expect("under crates/")
            .to_string_lossy()
            .replace('\\', "/");
        for line in body.lines() {
            let code = line.split("//").next().unwrap_or(line);
            let Some(at) = code.find("IdeRouterState for ") else {
                continue;
            };
            if !code[..at].contains("impl") {
                continue;
            }
            let ty: String = code[at + "IdeRouterState for ".len()..]
                .trim_start()
                .chars()
                .take_while(|c| c.is_alphanumeric() || *c == '_')
                .collect();
            found.push((rel.clone(), ty));
        }
    }
    found.sort();
    found
}

#[test]
fn only_the_ide_pod_state_implements_ide_router_state() {
    let found = impls();

    // Non-vacuity: the scan must still see the production impl, or a moved
    // file or a reworded impl would let this pass reading nothing.
    assert!(
        found
            .iter()
            .any(|(file, ty)| file == "server/src/router/pod_state.rs" && ty == "IdeState"),
        "the scan no longer finds oxy-server's IdeState impl of the trait \
         (found: {found:?}). If it moved, update ALLOWED in the same PR; a guard \
         that reads nothing passes for the wrong reason."
    );

    let unexpected: Vec<_> = found
        .iter()
        .filter(|(file, ty)| {
            !ALLOWED
                .iter()
                .any(|(allowed_file, allowed_ty, _)| file == allowed_file && ty == allowed_ty)
        })
        .collect();
    assert!(
        unexpected.is_empty(),
        "`IdeRouterState` is the gate that keeps working-copy extractors off \
         fleet routes, and only the IDE pod's state may implement it. New \
         implementations:\n  {}\n\nA surface state that implements it can take \
         `WorkspaceManagerWorkingCopy` on a FleetOk route. Mount the handler on \
         the IDE pod instead; a new test-only state belongs in ALLOWED with its \
         reason.",
        unexpected
            .iter()
            .map(|(f, t)| format!("{f}: {t}"))
            .collect::<Vec<_>>()
            .join("\n  ")
    );

    // Every allowed entry still exists, so the list cannot grow stale and
    // quietly admit a future impl at a path that no longer holds one.
    for (file, ty, why) in ALLOWED {
        assert!(
            found.iter().any(|(f, t)| f == file && t == ty),
            "ALLOWED lists `{ty}` in {file} ({why}), but no such impl exists \
             any more. Delete the entry."
        );
    }
}
