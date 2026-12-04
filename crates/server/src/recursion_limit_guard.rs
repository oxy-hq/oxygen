//! Every HTTP surface crate declares `#![recursion_limit = "256"]` at its root.
//!
//! A surface crate's handlers await `oxy-app`'s futures, and laying one of those
//! out can pass rustc's default query depth (128) in the optimized build only.
//! No PR job compiles with `--release`, so the first anyone hears of it is the
//! image build failing on main — which it did from 2026-10-02 to 2026-10-05,
//! after `oxy-api-source-upload` (now `oxy-api-airway`) was split out of
//! `oxy-app` and left `oxy-app`'s limit behind (#3476). The attribute is per crate and has no workspace-wide
//! spelling, so the next crate split out loses it the same way.
//!
//! The crates are read off the filesystem rather than listed, so a surface
//! added tomorrow is covered the day it lands. This reads source text and
//! links nothing new: it rides in the test binary `served_router_tests` already
//! builds, in the one crate that depends on every surface.

use std::path::{Path, PathBuf};

/// The least a surface crate may declare: rustc's own suggestion, and what
/// every crate in this workspace that sets one uses.
const FLOOR: u32 = 256;

/// `source` with its comments removed: `//` to the end of the line, and
/// `/* … */`, which nests in Rust.
///
/// String literals are not understood, so a `/*` inside one swallows what
/// follows. That can hide an attribute but never invent one — the guard errs
/// toward failing.
fn without_comments(source: &str) -> String {
    let mut code = String::with_capacity(source.len());
    let mut depth = 0usize;
    let mut in_line_comment = false;
    let mut chars = source.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\n' {
            in_line_comment = false;
            code.push(c);
            continue;
        }
        if in_line_comment {
            continue;
        }
        match (c, chars.peek().copied()) {
            ('/', Some('*')) => {
                chars.next();
                depth += 1;
            }
            ('*', Some('/')) if depth > 0 => {
                chars.next();
                depth -= 1;
            }
            ('/', Some('/')) if depth == 0 => in_line_comment = true,
            _ if depth == 0 => code.push(c),
            _ => {}
        }
    }
    code
}

/// The limit `source` declares as code: a line that begins
/// `#![recursion_limit = "N"]`. A `cfg_attr` does not count — the release
/// build is exactly the configuration that must not be left out.
fn declared_limit(source: &str) -> Option<u32> {
    without_comments(source).lines().find_map(|line| {
        let rest = line.trim_start().strip_prefix("#![recursion_limit")?;
        let rest = rest.trim_start().strip_prefix('=')?.trim_start();
        let (digits, rest) = rest.strip_prefix('"')?.split_once('"')?;
        rest.trim_start().strip_prefix(']')?;
        digits.parse().ok()
    })
}

/// What is wrong with a crate root, or `None` when it declares enough.
fn problem(source: Option<&str>) -> Option<String> {
    let Some(source) = source else {
        return Some("no crate root to read here".to_owned());
    };
    match declared_limit(source) {
        None => Some("declares none".to_owned()),
        Some(limit) if limit < FLOOR => Some(format!("declares {limit}")),
        Some(_) => None,
    }
}

/// The workspace root, from this crate's manifest at `crates/server`.
fn workspace() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("the workspace root is two levels above crates/server")
}

/// Every directory under `dir` (not `src`, `tests`, `target`, `node_modules`, or
/// hidden) whose `Cargo.toml` names an `oxy-api-*` package. Keyed on the package
/// name and walked recursively, so a surface moved under `crates/<domain>/` is
/// still found: keyed on a directory named `api-*` it would find fewer and pass.
fn surface_dirs(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if !path.is_dir()
            || name.starts_with('.')
            || matches!(name.as_str(), "src" | "tests" | "target" | "node_modules")
        {
            continue;
        }
        let manifest = std::fs::read_to_string(path.join("Cargo.toml")).unwrap_or_default();
        let mut in_package = false;
        let is_surface = manifest.lines().any(|line| {
            let code = line.split('#').next().unwrap_or_default().trim();
            if code.starts_with('[') {
                in_package = code == "[package]";
                return false;
            }
            in_package
                && code.split_once('=').is_some_and(|(key, value)| {
                    key.trim() == "name" && value.trim().trim_matches('"').starts_with("oxy-api-")
                })
        });
        if is_surface {
            out.push(path.clone());
        }
        surface_dirs(&path, out);
    }
}

/// How many `oxy-api-*` surface crates exist today. A floor, not a target.
const SURFACE_CRATE_FLOOR: usize = 29;

/// Every crate root that must declare it: each `oxy-api-*` surface library, this
/// crate's library, which composes them all, and the `oxy` binary, which is its
/// own crate root and lays out the library's futures.
fn surface_roots(workspace: &Path) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    surface_dirs(&workspace.join("crates"), &mut dirs);
    assert!(
        dirs.len() >= SURFACE_CRATE_FLOOR,
        "found {} oxy-api-* surface crates under crates/, expected at least \
         {SURFACE_CRATE_FLOOR}; this guard is matching too little",
        dirs.len()
    );
    let mut roots: Vec<PathBuf> = dirs.into_iter().map(|dir| dir.join("src/lib.rs")).collect();
    roots.push(workspace.join("crates/server/src/lib.rs"));
    roots.push(workspace.join("crates/server/src/main.rs"));
    roots.sort();
    roots
}

#[test]
fn every_surface_crate_root_declares_the_recursion_limit() {
    let workspace = workspace();
    let roots = surface_roots(&workspace);
    // The scan is only worth anything if it can see a surface crate at all.
    assert!(
        roots.len() > 1,
        "found no crates/api-* under {}; this guard is matching nothing",
        workspace.display()
    );

    let offenders: Vec<String> = roots
        .iter()
        .filter_map(|root| {
            let source = std::fs::read_to_string(root).ok();
            let shown = root.strip_prefix(&workspace).unwrap_or(root).display();
            problem(source.as_deref()).map(|why| format!("  {shown} — {why}"))
        })
        .collect();
    assert!(
        offenders.is_empty(),
        "these crate roots do not declare `#![recursion_limit = \"{FLOOR}\"]` or higher:\n\n{}\n\n\
         Add it to the crate root, as code — a comment does not count. A surface \
         crate's handlers await oxy-app's futures, and laying those out can pass \
         rustc's default query depth of 128 in the `--release` build only. No PR \
         job compiles in release, so the first sign is the image build failing on \
         main, where it stopped every deploy for three days: \
         https://github.com/oxy-hq/oxygen-internal/pull/3476",
        offenders.join("\n")
    );
}

#[test]
fn only_an_attribute_written_as_code_counts() {
    let declared = "//! Docs.\n\n// Why.\n#![recursion_limit = \"256\"]\n\npub mod a;\n";
    assert_eq!(declared_limit(declared), Some(256));
    assert_eq!(problem(Some(declared)), None);
    assert_eq!(problem(Some("#![recursion_limit = \"512\"]\n")), None);

    for (what, source) in [
        ("no attribute", "//! Docs.\npub mod a;\n"),
        (
            "commented out",
            "// #![recursion_limit = \"256\"]\npub mod a;\n",
        ),
        (
            "in a doc comment",
            "//! #![recursion_limit = \"256\"]\npub mod a;\n",
        ),
        (
            "in a block comment",
            "/*\n#![recursion_limit = \"256\"]\n*/\npub mod a;\n",
        ),
        (
            "in a nested block comment",
            "/* a /* b */\n#![recursion_limit = \"256\"]\n*/\npub mod a;\n",
        ),
        (
            "behind a cfg_attr",
            "#![cfg_attr(not(debug_assertions), recursion_limit = \"256\")]\n",
        ),
    ] {
        assert_eq!(
            problem(Some(source)).as_deref(),
            Some("declares none"),
            "{what}"
        );
    }

    assert_eq!(
        problem(Some("#![recursion_limit = \"128\"]\n")).as_deref(),
        Some("declares 128"),
        "the default, spelled out, is not a raise"
    );
    assert_eq!(
        problem(None).as_deref(),
        Some("no crate root to read here"),
        "an api-* directory with no src/lib.rs is reported, not skipped"
    );
}
